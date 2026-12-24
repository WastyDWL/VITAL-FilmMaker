use crate::{
    asset::GameRoot,
    audio::{self, AudioTrack},
    project::Project,
    renderer::{Camera, Renderer},
};
use std::{
    io::{self, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
        Arc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}
pub const PRESETS: [Preset; 4] = [
    Preset {
        width: 1280,
        height: 720,
        fps: 30,
    },
    Preset {
        width: 1920,
        height: 1080,
        fps: 24,
    },
    Preset {
        width: 1920,
        height: 1080,
        fps: 30,
    },
    Preset {
        width: 1920,
        height: 1080,
        fps: 60,
    },
];
impl Preset {
    pub fn frames(self, seconds: f32) -> u32 {
        ((seconds.max(0.) as f64 * self.fps as f64).round() as u32).max(1)
    }
}
pub fn find_ffmpeg() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ffmpeg.exe"));
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&paths).map(|p| p.join("ffmpeg.exe")));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        if let Ok(dirs) = std::fs::read_dir(PathBuf::from(appdata).join("Python")) {
            for dir in dirs.flatten() {
                if let Ok(bins) =
                    std::fs::read_dir(dir.path().join("site-packages/imageio_ffmpeg/binaries"))
                {
                    candidates.extend(bins.flatten().map(|f| f.path()).filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("ffmpeg") && n.ends_with(".exe"))
                    }));
                }
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
}
pub fn timeline_audio(p: &Project) -> Vec<AudioTrack> {
    p.tracks
        .iter()
        .filter_map(|t| {
            t.audio.as_ref().map(|a| AudioTrack {
                clip: a.clone(),
                start: t.start,
                end: t.end,
            })
        })
        .collect()
}
/// Evaluate authored transforms and camera at a deterministic movie sample.
pub unsafe fn sample_pose(
    r: &mut Renderer,
    p: &Project,
    time: f32,
    fallback: &Camera,
) -> io::Result<()> {
    if let Some(k) = p.sample(time) {
        r.camera.apply(&k);
    } else {
        r.camera = fallback.clone();
    }
    for (i, t) in p.tracks.iter().enumerate() {
        if let Some(pos) = t.sample_actor(time) {
            r.transform_actor(i, pos);
        }
    }
    r.set_time(time)
}
#[derive(Debug)]
pub enum Event {
    Ready,
    Finished(Result<PathBuf, String>),
    Cancelled,
}
pub struct Worker {
    pub frames: SyncSender<Vec<u8>>,
    pub events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
}
impl Worker {
    pub fn start(
        ffmpeg: PathBuf,
        game: GameRoot,
        clips: Vec<AudioTrack>,
        preset: Preset,
        count: u32,
        output: PathBuf,
    ) -> io::Result<Self> {
        if preset.width < 2
            || preset.height < 2
            || preset.width % 2 != 0
            || preset.height % 2 != 0
            || preset.fps == 0
            || count == 0
        {
            return Err(io::Error::other("Invalid movie dimensions or fps"));
        }
        let (tx, rx) = mpsc::sync_channel(2);
        let (events, events_rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let replacing = output.exists();
        thread::Builder::new()
            .name("Vital MP4 encoder".into())
            .spawn(move || {
                let result = encode(
                    &ffmpeg, &game, &clips, preset, count, &output, replacing, &flag, rx, &events,
                );
                let event = match result {
                    Ok(()) => Event::Finished(Ok(output)),
                    Err(_) if flag.load(Ordering::Relaxed) => Event::Cancelled,
                    Err(e) => Event::Finished(Err(e.to_string())),
                };
                let _ = events.send(event);
            })?;
        Ok(Self {
            frames: tx,
            events: events_rx,
            cancel,
        })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn try_frame(&self, frame: Vec<u8>) -> Result<(), TrySendError<Vec<u8>>> {
        self.frames.try_send(frame)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
    }
}
struct Files {
    wav: PathBuf,
    mp4: PathBuf,
    log: PathBuf,
}
impl Drop for Files {
    fn drop(&mut self) {
        for p in [&self.wav, &self.mp4, &self.log] {
            let _ = std::fs::remove_file(p);
        }
    }
}
struct Encoder(Child);
impl Drop for Encoder {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}
fn encode(
    ffmpeg: &Path,
    game: &GameRoot,
    clips: &[AudioTrack],
    preset: Preset,
    count: u32,
    output: &Path,
    replacing: bool,
    cancel: &AtomicBool,
    frames: Receiver<Vec<u8>>,
    events: &Sender<Event>,
) -> io::Result<()> {
    let parent = output
        .parent()
        .filter(|p| p.is_dir())
        .ok_or_else(|| io::Error::other("Destination folder missing"))?;
    let token = format!(
        ".vital-render-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let files = Files {
        wav: parent.join(format!("{token}.wav")),
        mp4: parent.join(format!("{token}.mp4")),
        log: parent.join(format!("{token}.log")),
    };
    let secs = count as f64 / preset.fps as f64;
    let has_audio = clips
        .iter()
        .any(|t| (t.start as f64) < secs && t.end > 0. && t.clip.gain > 0.);
    if has_audio {
        audio::write_movie_wav(game, clips, secs, &files.wav, cancel)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
    }
    let log = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&files.log)?;
    let mut cmd = Command::new(ffmpeg);
    cmd.creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log))
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-n",
            "-f",
            "rawvideo",
            "-pixel_format",
            "bgra",
            "-video_size",
        ])
        .arg(format!("{}x{}", preset.width, preset.height))
        .arg("-framerate")
        .arg(preset.fps.to_string())
        .args(["-i", "pipe:0"]);
    if has_audio {
        cmd.arg("-i").arg(&files.wav).args([
            "-map", "0:v:0", "-map", "1:a:0", "-c:a", "aac", "-b:a", "192k",
        ]);
    } else {
        cmd.args(["-map", "0:v:0", "-an"]);
    }
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-threads",
        "2",
        "-crf",
        "18",
        "-pix_fmt",
        "yuv420p",
        "-frames:v",
    ])
    .arg(count.to_string())
    .args(["-movflags", "+faststart", "-f", "mp4"])
    .arg(&files.mp4);
    let mut child = Encoder(cmd.spawn()?);
    let mut pipe = child
        .0
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("FFmpeg input missing"))?;
    events.send(Event::Ready).map_err(io::Error::other)?;
    for _ in 0..count {
        let data = loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
            }
            match frames.recv_timeout(Duration::from_millis(100)) {
                Ok(data) => break data,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(e) => return Err(io::Error::other(e)),
            }
        };
        if data.len() != preset.width as usize * preset.height as usize * 4 {
            return Err(io::Error::other("Wrong GPU frame size"));
        }
        if let Err(e) = pipe.write_all(&data) {
            let stderr = std::fs::read_to_string(&files.log).unwrap_or_default();
            return Err(io::Error::other(format!("FFmpeg: {e} {stderr}")));
        }
    }
    drop(pipe);
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        if let Some(s) = child.0.try_wait()? {
            break s;
        }
        thread::sleep(Duration::from_millis(40));
    };
    if !status.success() {
        let log = std::fs::read_to_string(&files.log).unwrap_or_default();
        return Err(io::Error::other(format!("FFmpeg: {status} {log}")));
    }
    if std::fs::metadata(&files.mp4)?.len() < 128 {
        return Err(io::Error::other("Empty MP4"));
    }
    if !replacing && output.exists() {
        return Err(io::Error::other(
            "Destination appeared during export; choose another file",
        ));
    }
    std::fs::rename(&files.mp4, output)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_frames() {
        assert_eq!(PRESETS[0].frames(15.), 450);
        assert_eq!(PRESETS[2].frames(30.), 900);
        assert_eq!(PRESETS[3].frames(1.5), 90);
    }
}

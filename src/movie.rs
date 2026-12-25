use crate::{
    asset::GameRoot,
    audio::{self, AudioTrack},
    project::Project,
    renderer::{Camera, Renderer},
};
use std::{
    io::{self, Write},
    os::windows::{ffi::OsStrExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}
pub const PRESETS: [Preset; 8] = [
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
    Preset {
        width: 854,
        height: 480,
        fps: 30,
    },
    Preset {
        width: 1280,
        height: 720,
        fps: 60,
    },
    Preset {
        width: 2560,
        height: 1440,
        fps: 30,
    },
    Preset {
        width: 3840,
        height: 2160,
        fps: 30,
    },
];
pub const AVI_PRESETS: [Preset; 2] = [
    Preset {
        width: 800,
        height: 600,
        fps: 25,
    },
    Preset {
        width: 640,
        height: 480,
        fps: 25,
    },
];
impl Preset {
    /// Limit custom targets to sane GPU/encoder sizes and even dimensions for YUV420.
    pub fn valid(self) -> bool {
        self.width >= 2
            && self.height >= 2
            && self.width % 2 == 0
            && self.height % 2 == 0
            && self.width <= 3840
            && self.height <= 2160
            && (1..=120).contains(&self.fps)
    }
    pub fn frames(self, seconds: f32) -> u32 {
        ((seconds.max(0.) as f64 * self.fps as f64).round() as u32).max(1)
    }
}
/// Encoder trade-off is independent of viewport quality: movie_frame always uses the
/// supported full game effects. RGB lossless preserves RGB (not alpha), but playback
/// compatibility is lower than YUV420 H.264. Standard preserves the existing export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    Draft,
    #[default]
    Standard,
    High,
    Lossless,
}
impl Quality {
    pub const ALL: [Self; 4] = [Self::Draft, Self::Standard, Self::High, Self::Lossless];
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "Черновик (быстро)",
            Self::Standard => "Стандарт (совместимый MP4)",
            Self::High => "Высокое качество",
            Self::Lossless => "Без потерь RGB (не все плееры)",
        }
    }
    fn settings(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Draft => ("libx264", "ultrafast", "26", "yuv420p"),
            Self::Standard => ("libx264", "veryfast", "18", "yuv420p"),
            Self::High => ("libx264", "medium", "14", "yuv420p"),
            Self::Lossless => ("libx264rgb", "veryfast", "0", "rgb24"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ExportPhase {
    PreparingAudio,
    Rendering,
    Finalizing,
    Finished,
    Failed,
    Cancelled,
}
#[derive(Clone, Copy, Debug)]
pub struct ExportProgress {
    /// Frames accepted by the encoder pipe, not merely queued from the GPU.
    pub written: u32,
    pub total: u32,
    pub elapsed: Duration,
    pub phase: ExportPhase,
}
impl ExportProgress {
    pub fn fraction(self) -> f32 {
        self.written as f32 / self.total.max(1) as f32
    }
    pub fn eta(self) -> Option<Duration> {
        if self.phase != ExportPhase::Rendering || self.written == 0 {
            return None;
        }
        Duration::try_from_secs_f64(
            self.elapsed.as_secs_f64() * self.total.saturating_sub(self.written) as f64
                / self.written as f64,
        )
        .ok()
    }
}
struct ProgressState {
    written: AtomicU32,
    total: u32,
    phase: AtomicU8,
    started: Instant,
}
impl ProgressState {
    fn new(total: u32) -> Self {
        Self {
            written: AtomicU32::new(0),
            total,
            phase: AtomicU8::new(ExportPhase::PreparingAudio as u8),
            started: Instant::now(),
        }
    }
    fn phase(&self, phase: ExportPhase) {
        self.phase.store(phase as u8, Ordering::Release);
    }
    fn read(&self) -> ExportProgress {
        let phase = match self.phase.load(Ordering::Acquire) {
            1 => ExportPhase::Rendering,
            2 => ExportPhase::Finalizing,
            3 => ExportPhase::Finished,
            4 => ExportPhase::Failed,
            5 => ExportPhase::Cancelled,
            _ => ExportPhase::PreparingAudio,
        };
        ExportProgress {
            written: self.written.load(Ordering::Relaxed),
            total: self.total,
            elapsed: self.started.elapsed(),
            phase,
        }
    }
}
// Use the exact Windows file handle for identity rather than a filename or merely
// path existence. This catches replacement, deletion and ordinary in-place edits
// to a destination while a queued job waits or while a movie is being rendered.
#[repr(C)]
#[derive(Default)]
struct FileInfo {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    modified: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut FileInfo) -> i32;
    fn MoveFileExW(existing: *const u16, destination: *const u16, flags: u32) -> i32;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OutputFingerprint {
    volume: u32,
    index: u64,
    len: u64,
    creation: u64,
    modified: u64,
}
impl OutputFingerprint {
    fn capture(path: &Path) -> io::Result<Option<Self>> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            return Err(io::Error::other("Destination is not a regular file"));
        }
        let f = std::fs::File::open(path)?;
        let mut info = FileInfo::default();
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let words = |v: [u32; 2]| (v[1] as u64) << 32 | v[0] as u64;
        Ok(Some(Self {
            volume: info.volume,
            index: words([info.index_low, info.index_high]),
            len: words([info.size_low, info.size_high]),
            creation: words(info.creation),
            modified: words(info.modified),
        }))
    }
}
fn verify_output(path: &Path, original: Option<OutputFingerprint>) -> io::Result<()> {
    if OutputFingerprint::capture(path)? != original {
        return Err(io::Error::other(
            "Destination changed since it was selected; choose another file",
        ));
    }
    Ok(())
}
fn publish_output(
    temp: &Path,
    output: &Path,
    original: Option<OutputFingerprint>,
) -> io::Result<()> {
    // Canonicalize only the parents: preserve the selected filenames, even if the
    // destination is absent. Windows canonical paths support long paths directly.
    let full = |p: &Path| -> io::Result<Vec<u16>> {
        let parent = p
            .parent()
            .ok_or_else(|| io::Error::other("Destination folder missing"))?
            .canonicalize()?;
        let name = p
            .file_name()
            .ok_or_else(|| io::Error::other("Destination filename missing"))?;
        Ok(parent
            .join(name)
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect())
    };
    let source = full(temp)?;
    let destination = full(output)?;
    verify_output(output, original)?;
    // No-replace is atomic on the same volume. A target that appears after the
    // verification still cannot be overwritten by this Win32 operation.
    // For an author-approved existing file revalidate its original identity and
    // timestamps immediately before atomically replacing the path.
    let flags = if original.is_some() { 1 } else { 0 }; // MOVEFILE_REPLACE_EXISTING
    if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), flags) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
/// An immutable project snapshot for each queued movie. The UI can keep its current
/// scene open and display jobs independently; only one GPU render is active at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderJobState {
    Queued,
    Rendering,
    Finished,
    Failed(String),
    Cancelled,
}
#[derive(Clone, Debug)]
pub struct RenderJob {
    pub id: u64,
    pub project: Project,
    pub preset: Preset,
    pub quality: Quality,
    pub output: PathBuf,
    pub state: RenderJobState,
    /// Remember the destination's identity at the author's Save dialog.
    original_output: Option<OutputFingerprint>,
}
#[derive(Default, Debug)]
pub struct RenderQueue {
    jobs: Vec<RenderJob>,
    next_id: u64,
    active: Option<u64>,
}
impl RenderQueue {
    pub fn jobs(&self) -> &[RenderJob] {
        &self.jobs
    }
    pub fn active_id(&self) -> Option<u64> {
        self.active
    }
    pub fn enqueue(
        &mut self,
        project: Project,
        preset: Preset,
        quality: Quality,
        output: PathBuf,
    ) -> io::Result<u64> {
        if !preset.valid()
            || !project.duration.is_finite()
            || project.duration <= 0.0
            || project.duration > 36000.0
        {
            return Err(io::Error::other(
                "Invalid render duration, dimensions or FPS",
            ));
        }
        let Some(parent) = output.parent().filter(|p| p.is_dir()) else {
            return Err(io::Error::other("Destination folder missing"));
        };
        if !output.is_absolute()
            || !output
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("mp4"))
            || output.is_dir()
        {
            return Err(io::Error::other("Choose an absolute MP4 output path"));
        }
        if self
            .jobs
            .iter()
            .filter(|j| matches!(j.state, RenderJobState::Queued | RenderJobState::Rendering))
            .count()
            >= 64
        {
            return Err(io::Error::other("Render queue is full"));
        }
        let identity = |p: &Path| -> String {
            let base = p
                .parent()
                .and_then(|d| d.canonicalize().ok())
                .unwrap_or_else(|| p.parent().unwrap_or(Path::new("")).to_owned());
            base.join(p.file_name().unwrap_or_default())
                .to_string_lossy()
                .to_ascii_lowercase()
        };
        let target = identity(&output);
        if self.jobs.iter().any(|j| {
            matches!(j.state, RenderJobState::Queued | RenderJobState::Rendering)
                && identity(&j.output) == target
        }) {
            return Err(io::Error::other("This destination is already queued"));
        }
        let _ = parent; // Validate without creating or replacing any file.
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Queue ID exhausted"))?;
        let id = self.next_id;
        let original_output = OutputFingerprint::capture(&output)?;
        self.jobs.push(RenderJob {
            id,
            project,
            preset,
            quality,
            output,
            state: RenderJobState::Queued,
            original_output,
        });
        Ok(id)
    }
    pub fn take_next(&mut self) -> Option<RenderJob> {
        if self.active.is_some() {
            return None;
        }
        let job = self
            .jobs
            .iter_mut()
            .find(|j| j.state == RenderJobState::Queued)?;
        job.state = RenderJobState::Rendering;
        self.active = Some(job.id);
        Some(job.clone())
    }
    pub fn finish(&mut self, id: u64, result: Result<(), String>) -> bool {
        if self.active != Some(id) {
            return false;
        }
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return false;
        };
        job.state = match result {
            Ok(()) => RenderJobState::Finished,
            Err(e) => RenderJobState::Failed(e),
        };
        self.active = None;
        true
    }
    pub fn cancel_pending(&mut self, id: u64) -> bool {
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.state == RenderJobState::Queued)
        else {
            return false;
        };
        job.state = RenderJobState::Cancelled;
        true
    }
    /// Call after the active worker has actually acknowledged cancellation.
    pub fn mark_cancelled(&mut self, id: u64) -> bool {
        if self.active != Some(id) {
            return false;
        }
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return false;
        };
        job.state = RenderJobState::Cancelled;
        self.active = None;
        true
    }
    pub fn clear_finished(&mut self) {
        self.jobs
            .retain(|j| matches!(j.state, RenderJobState::Queued | RenderJobState::Rendering));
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
    timeline_audio_with_fallback(p, None)
}
pub fn timeline_audio_with_fallback(
    p: &Project,
    fallback: Option<&crate::project::CameraKey>,
) -> Vec<AudioTrack> {
    p.tracks
        .iter()
        .filter_map(|t| {
            t.audio
                .as_ref()
                .and_then(|a| p.mixer.apply(a))
                .map(|mut clip| {
                    let _ = clip.prepare_spatial_with_fallback(p, t.start, t.end, fallback);
                    AudioTrack {
                        clip,
                        start: t.start,
                        end: t.end,
                    }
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
    if let Some(sample) = p.directed_sample(time) {
        r.camera.apply(&sample.pose);
        r.set_camera_lens(sample.lens);
    } else {
        r.camera = fallback.clone();
        r.set_camera_lens(p.director.lens(0).unwrap_or_default());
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
    progress: Arc<ProgressState>,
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
        Self::start_with_quality(
            ffmpeg,
            game,
            clips,
            preset,
            Quality::Standard,
            count,
            output,
        )
    }
    pub fn start_with_quality(
        ffmpeg: PathBuf,
        game: GameRoot,
        clips: Vec<AudioTrack>,
        preset: Preset,
        quality: Quality,
        count: u32,
        output: PathBuf,
    ) -> io::Result<Self> {
        let original_output = OutputFingerprint::capture(&output)?;
        Self::start_inner(
            ffmpeg,
            game,
            clips,
            preset,
            quality,
            count,
            output,
            original_output,
        )
    }
    /// Start a queued snapshot without approving an output file which appeared after
    /// the author's selection. Use the job's project for GPU frame sampling as well.
    pub fn start_queued(ffmpeg: PathBuf, game: GameRoot, job: &RenderJob) -> io::Result<Self> {
        Self::start_inner(
            ffmpeg,
            game,
            timeline_audio(&job.project),
            job.preset,
            job.quality,
            job.preset.frames(job.project.duration),
            job.output.clone(),
            job.original_output,
        )
    }
    fn start_inner(
        ffmpeg: PathBuf,
        game: GameRoot,
        clips: Vec<AudioTrack>,
        preset: Preset,
        quality: Quality,
        count: u32,
        output: PathBuf,
        original_output: Option<OutputFingerprint>,
    ) -> io::Result<Self> {
        if !preset.valid() || count == 0 {
            return Err(io::Error::other("Invalid movie dimensions or fps"));
        }
        verify_output(&output, original_output)?;
        let (tx, rx) = mpsc::sync_channel(2);
        let (events, events_rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let progress = Arc::new(ProgressState::new(count));
        let state = progress.clone();
        thread::Builder::new()
            .name("Vital MP4 encoder".into())
            .spawn(move || {
                let result = encode(
                    &ffmpeg,
                    &game,
                    &clips,
                    preset,
                    quality,
                    count,
                    &output,
                    original_output,
                    &flag,
                    rx,
                    &events,
                    &state,
                );
                let event = match result {
                    Ok(()) => {
                        state.phase(ExportPhase::Finished);
                        Event::Finished(Ok(output))
                    }
                    Err(_) if flag.load(Ordering::Relaxed) => {
                        state.phase(ExportPhase::Cancelled);
                        Event::Cancelled
                    }
                    Err(e) => {
                        state.phase(ExportPhase::Failed);
                        Event::Finished(Err(e.to_string()))
                    }
                };
                let _ = events.send(event);
            })?;
        Ok(Self {
            frames: tx,
            events: events_rx,
            cancel,
            progress,
        })
    }
    pub fn progress(&self) -> ExportProgress {
        self.progress.read()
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
    wmv: PathBuf,
    avi: PathBuf,
    log: PathBuf,
}
impl Drop for Files {
    fn drop(&mut self) {
        for p in [&self.wav, &self.mp4, &self.wmv, &self.avi, &self.log] {
            let _ = std::fs::remove_file(p);
        }
    }
}
/// Keep the owned Child handle shared with an interrupt thread. A synchronous
/// stdin.write_all on a full pipe cannot observe AtomicBool; killing only this
/// exact child closes the pipe and lets the export unwind without a PID race.
struct Encoder {
    child: Arc<Mutex<Child>>,
    done: Arc<AtomicBool>,
    watcher: Option<thread::JoinHandle<()>>,
}
impl Encoder {
    fn spawn(cmd: &mut Command, cancel: Arc<AtomicBool>) -> io::Result<(Self, ChildStdin)> {
        let child = cmd.spawn()?;
        let mut guard = Self {
            child: Arc::new(Mutex::new(child)),
            done: Arc::new(AtomicBool::new(false)),
            watcher: None,
        };
        let pipe = guard
            .child
            .lock()
            .map_err(|_| io::Error::other("Encoder handle lock"))?
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("FFmpeg input missing"))?;
        let owned = guard.child.clone();
        let done = guard.done.clone();
        guard.watcher = Some(
            thread::Builder::new()
                .name("Vital encoder cancellation".into())
                .spawn(move || loop {
                    if done.load(Ordering::Acquire) {
                        return;
                    }
                    if cancel.load(Ordering::Acquire) {
                        if let Ok(mut child) = owned.lock() {
                            if child.try_wait().ok().flatten().is_none() {
                                let _ = child.kill();
                            }
                        }
                        return;
                    }
                    thread::park_timeout(Duration::from_millis(20));
                })?,
        );
        Ok((guard, pipe))
    }
    fn try_wait(&self) -> io::Result<Option<ExitStatus>> {
        self.child
            .lock()
            .map_err(|_| io::Error::other("Encoder handle lock"))?
            .try_wait()
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        if let Some(w) = self.watcher.take() {
            w.thread().unpark();
            let _ = w.join();
        }
        if let Ok(mut child) = self.child.lock() {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}
fn encode(
    ffmpeg: &Path,
    game: &GameRoot,
    clips: &[AudioTrack],
    preset: Preset,
    quality: Quality,
    count: u32,
    output: &Path,
    original_output: Option<OutputFingerprint>,
    cancel: &Arc<AtomicBool>,
    frames: Receiver<Vec<u8>>,
    events: &Sender<Event>,
    progress: &ProgressState,
) -> io::Result<()> {
    verify_output(output, original_output)?;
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
        wmv: parent.join(format!("{token}.wmv")),
        avi: parent.join(format!("{token}.avi")),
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
    if output
        .extension()
        .and_then(|v| v.to_str())
        .is_some_and(|v| v.eq_ignore_ascii_case("avi"))
    {
        if !AVI_PRESETS.contains(&preset) {
            return Err(io::Error::other(
                "Xenus AVI requires 800×600 or 640×480 at 25 FPS",
            ));
        }
        return encode_avi(
            ffmpeg,
            preset,
            count,
            output,
            original_output,
            cancel,
            frames,
            events,
            progress,
            &files,
            has_audio,
        );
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
    let (codec, speed, crf, pixels) = quality.settings();
    cmd.args([
        "-c:v",
        codec,
        "-preset",
        speed,
        "-threads",
        "2",
        "-crf",
        crf,
        "-pix_fmt",
        pixels,
        "-frames:v",
    ])
    .arg(count.to_string())
    .args(["-movflags", "+faststart", "-f", "mp4"])
    .arg(&files.mp4);
    let (child, mut pipe) = Encoder::spawn(&mut cmd, cancel.clone())?;
    progress.phase(ExportPhase::Rendering);
    events.send(Event::Ready).map_err(io::Error::other)?;
    for index in 0..count {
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
        progress.written.store(index + 1, Ordering::Relaxed);
    }
    progress.phase(ExportPhase::Finalizing);
    drop(pipe);
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        if let Some(s) = child.try_wait()? {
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
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
    }
    publish_output(&files.mp4, output, original_output)?;
    Ok(())
}
fn encode_avi(
    ffmpeg: &Path,
    preset: Preset,
    count: u32,
    output: &Path,
    original_output: Option<OutputFingerprint>,
    cancel: &Arc<AtomicBool>,
    frames: Receiver<Vec<u8>>,
    events: &Sender<Event>,
    progress: &ProgressState,
    files: &Files,
    has_audio: bool,
) -> io::Result<()> {
    let bitrate = if preset.width == 800 {
        2_000_000
    } else {
        1_400_000
    };
    let mut enc = crate::wmv3::Wmv3Encoder::new(
        &files.wmv,
        preset.width,
        preset.height,
        preset.fps,
        bitrate,
    )?;
    progress.phase(ExportPhase::Rendering);
    events.send(Event::Ready).map_err(io::Error::other)?;
    for index in 0..count {
        let data = loop {
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
            }
            match frames.recv_timeout(Duration::from_millis(100)) {
                Ok(data) => break data,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(e) => return Err(io::Error::other(e)),
            }
        };
        enc.write_bgra(&data)?;
        progress.written.store(index + 1, Ordering::Relaxed);
    }
    progress.phase(ExportPhase::Finalizing);
    enc.finish()?;
    if cancel.load(Ordering::Acquire) {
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
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n", "-i"])
        .arg(&files.wmv);
    if has_audio {
        cmd.arg("-i").arg(&files.wav).args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "44100",
            "-ac",
            "2",
        ]);
    } else {
        cmd.args(["-map", "0:v:0", "-an"]);
    }
    // ASF uses millisecond timestamps. Explicit -r on stream copy sets the
    // AVI time base to 1/25 instead of the misleading 1000-fps header.
    cmd.args(["-c:v", "copy", "-tag:v", "WMV3", "-r"])
        .arg(preset.fps.to_string())
        .args(["-f", "avi"])
        .arg(&files.avi);
    let (child, pipe) = Encoder::spawn(&mut cmd, cancel.clone())?;
    drop(pipe);
    let status = loop {
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        if let Some(s) = child.try_wait()? {
            break s;
        }
        thread::sleep(Duration::from_millis(30));
    };
    if !status.success() {
        return Err(io::Error::other(format!(
            "AVI remux: {status} {}",
            std::fs::read_to_string(&files.log).unwrap_or_default()
        )));
    }
    crate::wmv3::verify_avi(
        &files.avi,
        preset.width,
        preset.height,
        preset.fps,
        count,
        has_audio,
    )?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
    }
    publish_output(&files.avi, output, original_output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quality_settings_and_progress_are_distinct() {
        assert_eq!(
            Quality::Standard.settings(),
            ("libx264", "veryfast", "18", "yuv420p")
        );
        assert_eq!(
            Quality::Lossless.settings(),
            ("libx264rgb", "veryfast", "0", "rgb24")
        );
        assert!(PRESETS.iter().all(|p| p.valid()));
        assert!(!Preset {
            width: 1919,
            height: 1080,
            fps: 30
        }
        .valid());
        let p = ProgressState::new(100);
        assert_eq!(p.read().phase, ExportPhase::PreparingAudio);
        p.phase(ExportPhase::Rendering);
        p.written.store(25, Ordering::Relaxed);
        assert_eq!(p.read().fraction(), 0.25);
        assert!(p.read().eta().is_some());
        p.phase(ExportPhase::Finalizing);
        assert!(p.read().eta().is_none());
    }
    #[test]
    fn render_queue_snapshots_tracks_and_runs_fifo_without_duplicate_target() {
        let mut q = RenderQueue::default();
        let mut p = Project::default();
        let dst = std::env::temp_dir().join("vital-queue-test-a.mp4");
        let id = q
            .enqueue(p.clone(), PRESETS[0], Quality::Draft, dst.clone())
            .unwrap();
        assert!(q
            .enqueue(p.clone(), PRESETS[1], Quality::High, dst)
            .is_err());
        p.duration = 9.0;
        let next = q
            .enqueue(
                p.clone(),
                PRESETS[1],
                Quality::High,
                std::env::temp_dir().join("vital-queue-test-b.mp4"),
            )
            .unwrap();
        let job = q.take_next().unwrap();
        assert_eq!(job.id, id);
        assert_eq!(job.project.duration, Project::default().duration);
        assert!(q.take_next().is_none());
        assert!(!q.finish(next, Ok(())));
        assert!(q.finish(id, Ok(())));
        let job = q.take_next().unwrap();
        assert_eq!(job.id, next);
        assert_eq!(job.project.duration, 9.0);
        assert!(q.mark_cancelled(next));
        q.clear_finished();
        assert!(q.jobs().is_empty());
    }
    #[test]
    fn output_guard_refuses_late_file_and_replaced_queued_target() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("vital-output-guard-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                for name in ["render.tmp", "output.mp4", "changed.tmp"] {
                    let _ = std::fs::remove_file(self.0.join(name));
                }
                let _ = std::fs::remove_dir(&self.0);
            }
        }
        let _dir = Temp(dir.clone());
        let src = dir.join("render.tmp");
        let output = dir.join("output.mp4");
        std::fs::write(&src, b"encoded-result").unwrap();
        let absent = OutputFingerprint::capture(&output).unwrap();
        assert!(absent.is_none());
        std::fs::write(&output, b"appeared-after-dialog").unwrap();
        assert!(publish_output(&src, &output, absent).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"appeared-after-dialog");
        assert!(src.exists());
        let original = OutputFingerprint::capture(&output).unwrap();
        let changed = dir.join("changed.tmp");
        std::fs::write(&changed, b"replacement-external").unwrap();
        std::fs::rename(&changed, &output).unwrap();
        assert!(publish_output(&src, &output, original).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"replacement-external");
        assert!(src.exists());
        let now = OutputFingerprint::capture(&output).unwrap();
        publish_output(&src, &output, now).unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), b"encoded-result");
        assert!(!src.exists());
        // A newly selected absent destination also commits successfully.
        std::fs::remove_file(&output).unwrap();
        std::fs::write(&src, b"new").unwrap();
        publish_output(&src, &output, None).unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), b"new");
    }
    #[test]
    fn blocked_pipe_child() {
        // Invoked as an exact hidden child fixture by the cancellation test only.
        if std::env::var_os("VITAL_TEST_STALL_ENCODER").is_some() {
            thread::sleep(Duration::from_secs(8));
        }
    }
    #[test]
    fn cancellation_interrupts_a_blocked_owned_child_pipe() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.creation_flags(0x08000000)
            .args(["--exact", "movie::tests::blocked_pipe_child", "--nocapture"])
            .env("VITAL_TEST_STALL_ENCODER", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (_encoder, mut pipe) = Encoder::spawn(&mut cmd, cancel.clone()).unwrap();
        let flag = cancel.clone();
        let start = Instant::now();
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            flag.store(true, Ordering::Release);
        });
        let result = pipe.write_all(&vec![0u8; 2 * 1024 * 1024]);
        trigger.join().unwrap();
        assert!(result.is_err());
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "blocked pipe was not interrupted"
        );
    }
    #[test]
    fn exact_frames() {
        assert_eq!(PRESETS[0].frames(15.), 450);
        assert_eq!(PRESETS[2].frames(30.), 900);
        assert_eq!(PRESETS[3].frames(1.5), 90);
    }
}

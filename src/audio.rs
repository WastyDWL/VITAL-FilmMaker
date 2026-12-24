use crate::asset::{safe_relative, GameRoot};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf, Prefix},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::DecoderOptions,
    errors::Error as DecodeError,
    formats::{FormatOptions, FormatReader},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
};
use windows_sys::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
    waveOutWrite, CALLBACK_NULL, HWAVEOUT, WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER,
    WHDR_DONE,
};

const OUTPUT_RATE: u32 = 48_000;
const BLOCK_FRAMES: usize = 960; // 20 ms, at most 60 ms already queued to the device.
const SOURCE_LIMIT: usize = 128 * 1024 * 1024;
const CACHE_LIMIT: usize = 256 * 1024 * 1024;
const SEEK_TOLERANCE: f32 = 0.12;

fn data_error(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}
fn decoder_error(e: DecodeError) -> io::Error {
    data_error(e.to_string())
}
fn accepted_extension(p: &Path) -> bool {
    p.extension()
        .and_then(|v| v.to_str())
        .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "wav" | "ogg" | "mp3"))
}
fn is_local_drive_path(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(ref p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    ) && path.is_absolute()
}

/// Game resources must remain inside the installed game's sounds directory. Imported
/// paths are selected explicitly in the UI and remain local paths, not network URLs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "path", rename_all = "snake_case")]
pub enum AudioPath {
    Game(String),
    Imported(PathBuf),
}
impl AudioPath {
    pub fn resolve(&self, game: &GameRoot) -> io::Result<PathBuf> {
        let path = match self {
            Self::Game(rel) => {
                if !safe_relative(rel)
                    || !rel
                        .split(['/', '\\'])
                        .next()
                        .is_some_and(|s| s.eq_ignore_ascii_case("sounds"))
                {
                    return Err(data_error("Audio path outside game sounds"));
                }
                let base = fs::canonicalize(game.0.join("sounds"))?;
                let child = fs::canonicalize(game.0.join(rel))?;
                if !child.starts_with(&base) {
                    return Err(data_error("Audio path outside game sounds"));
                }
                child
            }
            Self::Imported(p) => {
                if !is_local_drive_path(p) {
                    return Err(data_error("Select a local audio file"));
                }
                let p = fs::canonicalize(p)?;
                if !is_local_drive_path(&p) {
                    return Err(data_error("Audio file is not on a local drive"));
                }
                p
            }
        };
        if !path.is_file() || !accepted_extension(&path) {
            return Err(data_error("WAV, OGG or MP3 required"));
        }
        Ok(path)
    }
}
fn gain_default() -> f32 {
    1.0
}
/// Source duration is independent of timeline in/out. source_in is an offset in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub path: AudioPath,
    pub duration: f32,
    #[serde(default)]
    pub source_in: f32,
    #[serde(default = "gain_default")]
    pub gain: f32,
    /// User-authored fade lengths in seconds. Zero leaves the source untouched.
    #[serde(default)]
    pub fade_in: f32,
    #[serde(default)]
    pub fade_out: f32,
}
impl AudioClip {
    /// Update manual envelope lengths without modifying the source audio. The requested
    /// values are retained across timeline trims; the mixer fits them to the audible span.
    pub fn set_fades(&mut self, fade_in: f32, fade_out: f32) {
        let clean = |v: f32| {
            if v.is_finite() {
                v.max(0.0).min(self.duration.max(0.0))
            } else {
                0.0
            }
        };
        self.fade_in = clean(fade_in);
        self.fade_out = clean(fade_out);
    }
    pub fn game(game: &GameRoot, relative: &str) -> io::Result<Self> {
        let path = AudioPath::Game(relative.to_owned());
        let duration = probe_duration(&path.resolve(game)?)?;
        Ok(Self {
            path,
            duration,
            source_in: 0.0,
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
        })
    }
    pub fn import(path: &Path) -> io::Result<Self> {
        if !is_local_drive_path(path) || !accepted_extension(path) {
            return Err(data_error("Select a local WAV, OGG or MP3 file"));
        }
        let path = fs::canonicalize(path)?;
        if !is_local_drive_path(&path) || !path.is_file() {
            return Err(data_error("Select a local WAV, OGG or MP3 file"));
        }
        let duration = probe_duration(&path)?;
        Ok(Self {
            path: AudioPath::Imported(path),
            duration,
            source_in: 0.0,
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    pub clip: AudioClip,
    pub start: f32,
    pub end: f32,
}
impl AudioTrack {
    pub fn new(clip: AudioClip, start: f32) -> Self {
        let end = start + (clip.duration - clip.source_in).max(0.0);
        Self { clip, start, end }
    }
    pub fn valid(&self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && self.start >= 0.0
            && self.end > self.start
            && self.clip.duration.is_finite()
            && self.clip.duration > 0.0
            && self.clip.source_in.is_finite()
            && self.clip.source_in >= 0.0
            && self.clip.gain.is_finite()
            && self.clip.fade_in.is_finite()
            && self.clip.fade_in >= 0.0
            && self.clip.fade_out.is_finite()
            && self.clip.fade_out >= 0.0
    }
}
// Vital stores most OGG assets inside a dummy PCM/WAVE RIFF header. Its length
// describes decoded PCM, not the compressed bytes following the data chunk.
// Expose the intact Ogg stream as a virtual seekable subrange, never as fake WAV.
struct OffsetFile {
    file: File,
    start: u64,
    len: u64,
    pos: u64,
}
impl Read for OffsetFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(self.len.saturating_sub(self.pos) as usize);
        let got = self.file.read(&mut buf[..n])?;
        self.pos += got as u64;
        Ok(got)
    }
}
impl Seek for OffsetFile {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let p = match from {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::End(p) => self.len as i128 + p as i128,
            SeekFrom::Current(p) => self.pos as i128 + p as i128,
        };
        if p < 0 || p > u64::MAX as i128 - self.start as i128 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Audio seek out of range",
            ));
        }
        let p = p as u64;
        self.file.seek(SeekFrom::Start(self.start + p))?;
        self.pos = p;
        Ok(p)
    }
}
impl MediaSource for OffsetFile {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}
fn embedded_ogg(file: &mut File, len: u64) -> io::Result<Option<u64>> {
    let mut riff = [0u8; 12];
    if len < 12 {
        return Ok(None);
    }
    file.read_exact(&mut riff)?;
    if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
        return Ok(None);
    }
    let mut p = 12u64;
    // Read only RIFF chunk headers; never load a wrapped source into memory.
    while p.saturating_add(12) <= len && p < 1024 * 1024 {
        file.seek(SeekFrom::Start(p))?;
        let mut h = [0u8; 8];
        file.read_exact(&mut h)?;
        if &h[..4] == b"data" {
            let mut magic = [0u8; 4];
            file.read_exact(&mut magic)?;
            return Ok((&magic == b"OggS").then_some(p + 8));
        }
        let size = u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64;
        p = p.saturating_add(8 + size + (size & 1));
    }
    Ok(None)
}
fn reader(path: &Path) -> io::Result<Box<dyn FormatReader>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let offset = embedded_ogg(&mut file, len)?;
    let mut hint = Hint::new();
    let source: Box<dyn MediaSource> = if let Some(start) = offset {
        file.seek(SeekFrom::Start(start))?;
        hint.with_extension("ogg");
        Box::new(OffsetFile {
            file,
            start,
            len: len - start,
            pos: 0,
        })
    } else {
        file.seek(SeekFrom::Start(0))?;
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        Box::new(file)
    };
    let source = MediaSourceStream::new(source, Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(decoder_error)?;
    Ok(probed.format)
}
pub fn probe_duration(path: &Path) -> io::Result<f32> {
    let format = reader(path)?;
    let params = &format
        .default_track()
        .ok_or_else(|| data_error("Audio stream missing"))?
        .codec_params;
    if let (Some(n), Some(rate)) = (params.n_frames, params.sample_rate) {
        let duration = n as f64 / rate.max(1) as f64;
        if duration.is_finite() && duration > 0.0 {
            return Ok(duration as f32);
        }
    }
    // Some original OGG files have no duration in their metadata.
    let decoded = decode_reader(format)?;
    Ok(decoded.frames() as f32 / decoded.rate as f32)
}
#[derive(Debug)]
struct Decoded {
    rate: u32,
    channels: usize,
    samples: Vec<i16>,
}
impl Decoded {
    fn frames(&self) -> usize {
        self.samples.len() / self.channels
    }
    fn bytes(&self) -> usize {
        self.samples.len() * 2
    }
    fn sample_at(&self, t: f64, ch: usize) -> f32 {
        if t < 0.0 || !t.is_finite() {
            return 0.0;
        }
        let frame = t * self.rate as f64;
        let i = frame as usize;
        if i >= self.frames() {
            return 0.0;
        }
        let ch = ch.min(self.channels - 1);
        let y0 = self.samples[i * self.channels + ch] as f32;
        let y1 = self.samples[(i + 1).min(self.frames() - 1) * self.channels + ch] as f32;
        let f = (frame - i as f64) as f32;
        y0 + (y1 - y0) * f
    }
}
fn decode_reader(mut format: Box<dyn FormatReader>) -> io::Result<Decoded> {
    let track = format
        .default_track()
        .ok_or_else(|| data_error("Audio stream missing"))?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(decoder_error)?;
    let mut rate = 0;
    let mut channels = 0;
    let mut samples = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(DecodeError::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(decoder_error(e)),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(DecodeError::DecodeError(_)) => continue,
            Err(e) => return Err(decoder_error(e)),
        };
        let spec = *buf.spec();
        let in_channels = spec.channels.count();
        if in_channels == 0 || spec.rate == 0 {
            return Err(data_error("Empty audio layout"));
        }
        let out_channels = in_channels.min(2);
        if rate == 0 {
            rate = spec.rate;
            channels = out_channels;
        } else if rate != spec.rate || channels != out_channels {
            return Err(data_error("Audio layout changed during decoding"));
        }
        let mut interleaved = SampleBuffer::<i16>::new(buf.capacity() as u64, spec);
        interleaved.copy_interleaved_ref(buf);
        let decoded = interleaved.samples();
        let added = decoded.len() / in_channels * out_channels;
        if samples.len().saturating_add(added) > SOURCE_LIMIT / 2 {
            return Err(data_error("Audio source exceeds the 128 MiB decoded limit"));
        }
        if in_channels <= 2 {
            samples.extend_from_slice(decoded);
        } else {
            // Game voices are mono/stereo. Preserve a deterministic stereo downmix of
            // optional multichannel user recordings without changing the source file.
            for f in decoded.chunks_exact(in_channels) {
                let extras =
                    f[2..].iter().map(|x| *x as f32).sum::<f32>() / (in_channels - 2) as f32 * 0.5;
                for ch in 0..2 {
                    samples.push((f[ch] as f32 * 0.75 + extras).clamp(-32768.0, 32767.0) as i16);
                }
            }
        }
    }
    if samples.is_empty() || rate == 0 || channels == 0 {
        return Err(data_error("No audio samples decoded"));
    }
    Ok(Decoded {
        rate,
        channels,
        samples,
    })
}
fn decode(path: &Path) -> io::Result<Decoded> {
    decode_reader(reader(path)?)
}
struct Cached {
    data: Decoded,
    used: u64,
}
#[derive(Default)]
struct AudioCache {
    entries: HashMap<PathBuf, Cached>,
    failed: HashSet<PathBuf>,
    tick: u64,
}
impl AudioCache {
    fn ensure(&mut self, path: &Path) -> io::Result<()> {
        self.tick += 1;
        if let Some(cached) = self.entries.get_mut(path) {
            cached.used = self.tick;
            return Ok(());
        }
        if self.failed.contains(path) {
            return Err(data_error("Audio source previously failed"));
        }
        let data = match decode(path) {
            Ok(data) => data,
            Err(e) => {
                self.failed.insert(path.to_owned());
                return Err(e);
            }
        };
        let mut bytes = self.entries.values().map(|c| c.data.bytes()).sum::<usize>();
        while bytes.saturating_add(data.bytes()) > CACHE_LIMIT {
            let Some(victim) = self
                .entries
                .iter()
                .min_by_key(|(_, c)| c.used)
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            if let Some(victim) = self.entries.remove(&victim) {
                bytes -= victim.data.bytes();
            }
        }
        self.entries.insert(
            path.to_owned(),
            Cached {
                data,
                used: self.tick,
            },
        );
        Ok(())
    }
}
#[derive(Clone)]
struct ResolvedTrack {
    track: AudioTrack,
    path: PathBuf,
}
// Compute the same continuous sample envelope in realtime and offline export. Fades
// belong to the audible clip interval, not the source file's original start/end.
// This also protects a user-trimmed clip and a source that runs out before its track.
#[derive(Clone, Copy, Debug)]
struct ClipEnvelope {
    start: f64,
    end: f64,
    fade_in: f64,
    fade_out: f64,
}
impl ClipEnvelope {
    fn new(track: &AudioTrack, decoded: &Decoded) -> Self {
        let start = track.start as f64;
        let source_length = decoded.frames() as f64 / decoded.rate.max(1) as f64;
        let end =
            (track.end as f64).min(start + (source_length - track.clip.source_in as f64).max(0.0));
        let span = (end - start).max(0.0);
        let clean = |v: f32| {
            if v.is_finite() {
                (v as f64).max(0.0)
            } else {
                0.0
            }
        };
        let mut fade_in = clean(track.clip.fade_in);
        let mut fade_out = clean(track.clip.fade_out);
        // Fit overlapping fades proportionately to the available span so a short clip
        // does not acquire an unintended plateau/dip or exceed the requested extent.
        if fade_in + fade_out > span && fade_in + fade_out > 0.0 {
            let ratio = span / (fade_in + fade_out);
            fade_in *= ratio;
            fade_out *= ratio;
        }
        Self {
            start,
            end,
            fade_in,
            fade_out,
        }
    }
    fn gain_at(&self, time: f64) -> f32 {
        // Exact backward compatibility: bypass all maths when manual fades are off.
        if self.fade_in == 0.0 && self.fade_out == 0.0 {
            return 1.0;
        }
        if time < self.start || time >= self.end {
            return 0.0;
        }
        let period = 1.0 / OUTPUT_RATE as f64;
        let ramp = |dist: f64, duration: f64| {
            if duration <= 0.0 {
                return 1.0;
            }
            // The first/last active output sample is silent even when the editor's
            // floating-point clip boundary falls between two output sample timestamps.
            // Very short fades still protect the boundary sample.
            if dist <= period + 1e-12 {
                return 0.0;
            }
            if dist >= duration || duration <= period {
                return 1.0;
            }
            let x = ((dist - period) / (duration - period)).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x) // eased slope limits abrupt edge changes
        };
        ramp(time - self.start, self.fade_in).min(ramp(self.end - time, self.fade_out)) as f32
    }
}
fn mix_block(out: &mut [i16], time: f64, tracks: &[ResolvedTrack], cache: &mut AudioCache) {
    out.fill(0);
    // Keep an accumulator until all overlaps are summed so the result is independent of
    // track ordering. Saturate only once at the output.
    let mut sum = vec![0.0f32; out.len()];
    let block_end = time + (out.len() / 2) as f64 / OUTPUT_RATE as f64;
    for r in tracks {
        let t = &r.track;
        if block_end <= t.start as f64 || time >= t.end as f64 {
            continue;
        }
        cache.tick += 1;
        let Some(cached) = cache.entries.get_mut(&r.path) else {
            continue;
        };
        cached.used = cache.tick;
        let gain = t.clip.gain.clamp(0.0, 4.0);
        let envelope = ClipEnvelope::new(t, &cached.data);
        for (frame, sample) in sum.chunks_exact_mut(2).enumerate() {
            let t_global = time + frame as f64 / OUTPUT_RATE as f64;
            if t_global < t.start as f64 || t_global >= t.end as f64 {
                continue;
            }
            let t_source = t_global - t.start as f64 + t.clip.source_in as f64;
            let gain = gain * envelope.gain_at(t_global);
            for ch in 0..2 {
                sample[ch] += cached.data.sample_at(t_source, ch) * gain;
            }
        }
    }
    for (dst, f) in out.iter_mut().zip(sum) {
        *dst = f.round().clamp(-32768.0, 32767.0) as i16;
    }
}

/// Export the already-authored timeline, using the same sample rate, source offsets
/// and gain as the live mixer. No generated audio and no missing source substitution.
pub fn write_movie_wav(
    game: &GameRoot,
    clips: &[AudioTrack],
    seconds: f64,
    destination: &Path,
    cancelled: &std::sync::atomic::AtomicBool,
) -> io::Result<()> {
    use std::{
        io::{BufWriter, Write},
        sync::atomic::Ordering,
    };
    let frames = (seconds * OUTPUT_RATE as f64).round() as u64;
    let bytes = frames
        .checked_mul(4)
        .filter(|n| *n <= u32::MAX as u64 - 36)
        .ok_or_else(|| data_error("Audio track too long for WAV"))? as u32;
    let mut tracks = Vec::new();
    for t in clips {
        if t.start as f64 >= seconds || t.end <= 0. || t.clip.gain <= 0. {
            continue;
        }
        if !t.valid() {
            return Err(data_error("Invalid timeline audio clip"));
        }
        tracks.push(ResolvedTrack {
            track: t.clone(),
            path: t.clip.path.resolve(game)?,
        });
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let mut out = BufWriter::new(file);
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + bytes).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?;
    out.write_all(&2u16.to_le_bytes())?;
    out.write_all(&OUTPUT_RATE.to_le_bytes())?;
    out.write_all(&(OUTPUT_RATE * 4).to_le_bytes())?;
    out.write_all(&4u16.to_le_bytes())?;
    out.write_all(&16u16.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&bytes.to_le_bytes())?;
    let mut cache = AudioCache::default();
    let mut pos = 0u64;
    let mut pcm = Vec::with_capacity(BLOCK_FRAMES * 4);
    while pos < frames {
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Export cancelled",
            ));
        }
        let n = (frames - pos).min(BLOCK_FRAMES as u64) as usize;
        let time = pos as f64 / OUTPUT_RATE as f64;
        let end = (pos + n as u64) as f64 / OUTPUT_RATE as f64;
        let mut sum = vec![0f32; n * 2];
        for r in tracks
            .iter()
            .filter(|r| (r.track.start as f64) < end && (r.track.end as f64) > time)
        {
            cache.ensure(&r.path)?;
            let d = &cache.entries[&r.path].data;
            let t = &r.track;
            let envelope = ClipEnvelope::new(t, d);
            let gain = t.clip.gain.clamp(0., 4.);
            for (f, s) in sum.chunks_exact_mut(2).enumerate() {
                let at = (pos + f as u64) as f64 / OUTPUT_RATE as f64;
                if at < t.start as f64 || at >= t.end as f64 {
                    continue;
                }
                let src = at - t.start as f64 + t.clip.source_in as f64;
                let gain = gain * envelope.gain_at(at);
                for ch in 0..2 {
                    s[ch] += d.sample_at(src, ch) * gain;
                }
            }
        }
        pcm.clear();
        for v in sum {
            pcm.extend_from_slice(&(v.round().clamp(-32768., 32767.) as i16).to_le_bytes());
        }
        out.write_all(&pcm)?;
        pos += n as u64;
    }
    out.flush()
}
#[repr(C, align(8))]
struct Slot {
    hdr: WAVEHDR,
    data: Vec<i16>,
    submitted: bool,
}
impl Slot {
    fn new() -> Box<Self> {
        let mut data = vec![0i16; BLOCK_FRAMES * 2];
        let mut hdr = WAVEHDR::default();
        hdr.lpData = data.as_mut_ptr().cast();
        hdr.dwBufferLength = (data.len() * 2) as u32;
        Box::new(Self {
            hdr,
            data,
            submitted: false,
        })
    }
    fn ready(&self) -> bool {
        !self.submitted
            || unsafe {
                std::ptr::read_volatile(std::ptr::addr_of!(self.hdr.dwFlags)) & WHDR_DONE != 0
            }
    }
}
struct Wave {
    handle: HWAVEOUT,
    slots: Vec<Box<Slot>>,
}
fn mm_ok(code: u32, op: &str) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("{op}: WinMM {code}")))
    }
}
impl Wave {
    fn open() -> io::Result<Self> {
        let mut handle = std::ptr::null_mut();
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: OUTPUT_RATE,
            nAvgBytesPerSec: OUTPUT_RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        unsafe {
            mm_ok(
                waveOutOpen(&mut handle, WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL),
                "waveOutOpen",
            )?;
        }
        let mut wave = Self {
            handle,
            slots: Vec::new(),
        };
        for _ in 0..3 {
            let mut slot = Slot::new();
            unsafe {
                mm_ok(
                    waveOutPrepareHeader(
                        handle,
                        &mut slot.hdr,
                        std::mem::size_of::<WAVEHDR>() as u32,
                    ),
                    "waveOutPrepareHeader",
                )?;
            }
            wave.slots.push(slot);
        }
        Ok(wave)
    }
    fn reset(&mut self) {
        unsafe {
            waveOutReset(self.handle);
        }
        for slot in &mut self.slots {
            slot.submitted = false;
        }
    }
    fn enqueue(
        &mut self,
        time: f64,
        tracks: &[ResolvedTrack],
        cache: &mut AudioCache,
    ) -> io::Result<bool> {
        let Some(slot) = self.slots.iter_mut().find(|s| s.ready()) else {
            return Ok(false);
        };
        mix_block(&mut slot.data, time, tracks, cache);
        unsafe {
            mm_ok(
                waveOutWrite(
                    self.handle,
                    &mut slot.hdr,
                    std::mem::size_of::<WAVEHDR>() as u32,
                ),
                "waveOutWrite",
            )?;
        }
        slot.submitted = true;
        Ok(true)
    }
}
impl Drop for Wave {
    fn drop(&mut self) {
        self.reset();
        for slot in &mut self.slots {
            unsafe {
                waveOutUnprepareHeader(
                    self.handle,
                    &mut slot.hdr,
                    std::mem::size_of::<WAVEHDR>() as u32,
                );
            }
        }
        unsafe {
            waveOutClose(self.handle);
        }
    }
}
#[derive(Clone)]
struct Transport {
    root: GameRoot,
    time: f32,
    playing: bool,
    at: Instant,
    tracks: Vec<AudioTrack>,
}
enum Command {
    Sync(Transport),
    Stop,
    Shutdown,
}
fn report(tx: &Sender<String>, e: impl std::fmt::Display) {
    let _ = tx.send(e.to_string());
}
fn nearby(
    tracks: &[ResolvedTrack],
    t: f64,
    lookahead: f64,
    cache: &mut AudioCache,
    errors: &Sender<String>,
) {
    for r in tracks {
        if r.track.end as f64 <= t
            || r.track.start as f64 > t + lookahead
            || cache.failed.contains(&r.path)
        {
            continue;
        }
        if let Err(e) = cache.ensure(&r.path) {
            report(errors, format!("{}: {e}", r.path.display()));
        }
    }
}
fn worker(rx: Receiver<Command>, errors: Sender<String>) {
    let mut cache = AudioCache::default();
    let mut wave: Option<Wave> = None;
    let mut resolved = Vec::<ResolvedTrack>::new();
    let mut timeline: Option<Transport> = None;
    let mut next = 0.0f64;
    loop {
        // Process only the newest queued transport command. Seeking while decoding can
        // produce many UI notifications, so stale positions never get played.
        let mut cmd = match rx.recv_timeout(Duration::from_millis(
            if timeline.as_ref().is_some_and(|s| s.playing) {
                3
            } else {
                40
            },
        )) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => None,
        };
        while let Ok(c) = rx.try_recv() {
            if matches!(c, Command::Shutdown) {
                return;
            }
            cmd = Some(c);
        }
        if let Some(cmd) = cmd {
            match cmd {
                Command::Shutdown => return,
                Command::Stop => {
                    timeline = None;
                    if let Some(w) = &mut wave {
                        w.reset();
                    }
                    resolved.clear();
                }
                Command::Sync(t) => {
                    if let Some(w) = &mut wave {
                        w.reset();
                    }
                    let playlist_changed = timeline
                        .as_ref()
                        .is_none_or(|old| old.root.0 != t.root.0 || old.tracks != t.tracks);
                    if playlist_changed {
                        cache.failed.clear();
                        resolved.clear();
                        for track in t.tracks.iter().filter(|x| x.valid()) {
                            match track.clip.path.resolve(&t.root) {
                                Ok(path) => resolved.push(ResolvedTrack {
                                    track: track.clone(),
                                    path,
                                }),
                                Err(e) => report(&errors, e),
                            }
                        }
                    }
                    next = t.time as f64;
                    // Pre-cache selected audio even while stopped (e.g. after adding a clip).
                    nearby(
                        &resolved,
                        next,
                        if t.playing { 0.25 } else { 2.0 },
                        &mut cache,
                        &errors,
                    );
                    if t.playing {
                        next += t.at.elapsed().as_secs_f64();
                        if wave.is_none() {
                            match Wave::open() {
                                Ok(w) => wave = Some(w),
                                Err(e) => {
                                    report(&errors, e);
                                    timeline = None;
                                    continue;
                                }
                            }
                        }
                    }
                    timeline = Some(t);
                }
            }
        }
        let Some(t) = timeline.as_ref().filter(|t| t.playing) else {
            continue;
        };
        let now = t.time as f64 + t.at.elapsed().as_secs_f64();
        // Catch up after a long decode or OS stall instead of replaying obsolete audio.
        if next + 0.1 < now {
            next = now;
        }
        nearby(&resolved, next, 0.15, &mut cache, &errors);
        let now = t.time as f64 + t.at.elapsed().as_secs_f64();
        if next + 0.1 < now {
            next = now;
        }
        if let Some(w) = &mut wave {
            while next <= now + 0.06 {
                match w.enqueue(next, &resolved, &mut cache) {
                    Ok(true) => next += BLOCK_FRAMES as f64 / OUTPUT_RATE as f64,
                    Ok(false) => break,
                    Err(e) => {
                        report(&errors, e);
                        w.reset();
                        timeline = None;
                        break;
                    }
                }
            }
        }
    }
}

/// UI-side transport. It never writes application files, alters system volume, or
/// opens an audio device until explicitly asked to play a project containing audio.
pub struct AudioEngine {
    commands: Option<Sender<Command>>,
    errors: Option<Receiver<String>>,
    last: Option<Transport>,
}
impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}
impl AudioEngine {
    pub fn new() -> Self {
        Self {
            commands: None,
            errors: None,
            last: None,
        }
    }
    fn ensure_worker(&mut self) {
        if self.commands.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (etx, erx) = mpsc::channel();
        if thread::Builder::new()
            .name("Vital audio mixer".into())
            .spawn(move || worker(rx, etx))
            .is_ok()
        {
            self.commands = Some(tx);
            self.errors = Some(erx);
        }
    }
    /// Call on the same timeline tick as the visual playback. Commands only cross
    /// into the worker for real seek/pause/playlist changes, not for each video frame.
    pub fn sync(&mut self, game: &GameRoot, time: f32, playing: bool, clips: &[AudioTrack]) {
        if !time.is_finite() || clips.is_empty() {
            self.stop();
            return;
        }
        let now = Instant::now();
        let changed = self.last.as_ref().is_none_or(|old| {
            let expected = old.time
                + if old.playing {
                    old.at.elapsed().as_secs_f32()
                } else {
                    0.0
                };
            old.playing != playing
                || old.root.0 != game.0
                || old.tracks != clips
                || (expected - time).abs() > if playing { SEEK_TOLERANCE } else { 0.04 }
        });
        if !changed {
            return;
        }
        self.ensure_worker();
        let state = Transport {
            root: game.clone(),
            time: time.max(0.0),
            playing,
            at: now,
            tracks: clips.to_vec(),
        };
        if let Some(tx) = &self.commands {
            if tx.send(Command::Sync(state.clone())).is_ok() {
                self.last = Some(state);
            }
        }
    }
    pub fn stop(&mut self) {
        if self.last.take().is_some() {
            if let Some(tx) = &self.commands {
                let _ = tx.send(Command::Stop);
            }
        }
    }
    /// Force the next sync to reschedule even after a small one-frame seek.
    pub fn seek(&mut self, _time: f32) {
        self.stop();
    }
    pub fn take_error(&mut self) -> Option<String> {
        self.errors.as_ref()?.try_recv().ok()
    }
}
impl Drop for AudioEngine {
    fn drop(&mut self) {
        if let Some(tx) = self.commands.take() {
            let _ = tx.send(Command::Shutdown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_game_ogg_and_wav_decode_and_mix() {
        let Ok(game) = GameRoot::detect() else {
            return;
        };
        fn find(root: &Path, extension: &str) -> Option<PathBuf> {
            for e in fs::read_dir(root).ok()?.flatten() {
                let p = e.path();
                if e.file_type().ok()?.is_dir() {
                    if e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("music")
                    {
                        continue;
                    }
                    if let Some(found) = find(&p, extension) {
                        return Some(found);
                    }
                } else if p
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
                {
                    return Some(p);
                }
            }
            None
        }
        for ext in ["wav", "ogg"] {
            let found = find(&game.0.join("sounds"), ext).expect("original sound");
            let rel = found
                .strip_prefix(&game.0)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let clip = AudioClip::game(&game, &rel).unwrap();
            let path = clip.path.resolve(&game).unwrap();
            let pcm = decode(&path).unwrap();
            let secs = pcm.frames() as f32 / pcm.rate as f32;
            assert!(
                secs > 0.0 && (clip.duration - secs).abs() < 0.25,
                "{ext}: metadata {}, decoded {secs}",
                clip.duration
            );
            let mut cache = AudioCache::default();
            cache.ensure(&path).unwrap();
            let tr = ResolvedTrack {
                track: AudioTrack::new(clip.clone(), 1.0),
                path,
            };
            let mut silent = vec![1i16; BLOCK_FRAMES * 2];
            mix_block(&mut silent, 0.0, &[tr.clone()], &mut cache);
            assert!(silent.iter().all(|v| *v == 0));
            let mut a = vec![0i16; BLOCK_FRAMES * 2];
            let mut b = a.clone();
            mix_block(&mut a, 1.0, &[tr.clone()], &mut cache);
            mix_block(&mut b, 1.0, &[tr.clone(), tr.clone()], &mut cache);
            for (a, b) in a.iter().zip(b.iter()) {
                assert!((*b as i32 - (*a as i32 * 2).clamp(-32768, 32767)).abs() <= 1);
            }
            let mut seek = a.clone();
            let mut offset = tr.clone();
            offset.track.clip.source_in = 0.01;
            mix_block(&mut seek, 1.0, &[offset], &mut cache);
            let mut same = a.clone();
            mix_block(&mut same, 1.01, &[tr], &mut cache);
            // The f32 time offset can differ by one source interpolation LSB.
            for (a, b) in seek.iter().zip(same.iter()) {
                assert!((*a as i32 - *b as i32).abs() <= 3);
            }
            println!(
                "{ext}: {rel}, {:.3}s, {} Hz, {} ch, seek and overlap verified",
                secs, pcm.rate, pcm.channels
            );
        }
    }
    fn numeric_clip() -> AudioClip {
        AudioClip {
            path: AudioPath::Game("sounds/numeric-fixture.wav".into()),
            duration: 1.0,
            source_in: 0.0,
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
        }
    }

    #[test]
    fn manual_fades_are_opt_in_and_legacy_serde_is_exactly_zero() {
        let old = r#"{"path":{"kind":"game","path":"sounds/test.wav"},"duration":2.0,"source_in":0.0,"gain":1.0}"#;
        let mut clip: AudioClip = serde_json::from_str(old).unwrap();
        assert_eq!((clip.fade_in, clip.fade_out), (0.0, 0.0));
        clip.set_fades(0.125, 0.25);
        assert_eq!((clip.fade_in, clip.fade_out), (0.125, 0.25));
        let rt: AudioClip = serde_json::from_str(&serde_json::to_string(&clip).unwrap()).unwrap();
        assert_eq!(rt, clip);
        clip.set_fades(f32::NAN, -1.0);
        assert_eq!((clip.fade_in, clip.fade_out), (0.0, 0.0));

        // Numeric samples only, no generated audio file or device playback.
        let path = PathBuf::from("numeric-fixture");
        let track = ResolvedTrack {
            track: AudioTrack::new(numeric_clip(), 0.0),
            path: path.clone(),
        };
        let pcm = Decoded {
            rate: OUTPUT_RATE,
            channels: 1,
            samples: vec![12345; 100],
        };
        let mut cache = AudioCache::default();
        cache.entries.insert(path, Cached { data: pcm, used: 0 });
        let mut out = vec![0i16; 105 * 2];
        mix_block(&mut out, 0.0, &[track], &mut cache);
        assert!(out[..200].iter().all(|v| *v == 12345));
        assert!(out[200..].iter().all(|v| *v == 0));
    }

    #[test]
    fn envelope_fits_trimmed_and_short_sources_and_protects_sample_edges() {
        let pcm = Decoded {
            rate: OUTPUT_RATE,
            channels: 1,
            samples: vec![10000; OUTPUT_RATE as usize],
        };
        let mut clip = numeric_clip();
        clip.set_fades(0.2, 0.2);
        let mut track = AudioTrack::new(clip, 0.0);
        let env = ClipEnvelope::new(&track, &pcm);
        let period = 1.0 / OUTPUT_RATE as f64;
        assert_eq!(env.gain_at(0.0), 0.0);
        assert_eq!(env.gain_at(period * 0.5), 0.0);
        assert!((env.gain_at((env.fade_in + period) * 0.5) - 0.5).abs() < 1e-5);
        assert_eq!(env.gain_at(0.5), 1.0);
        assert!((env.gain_at(env.end - (env.fade_out + period) * 0.5) - 0.5).abs() < 1e-5);
        assert_eq!(env.gain_at(1.0 - period), 0.0);
        assert_eq!(env.gain_at(1.0), 0.0);
        track.start = 0.123_456;
        track.end = track.start + 0.004;
        track.clip.set_fades(0.015, 0.045);
        let short = ClipEnvelope::new(&track, &pcm);
        let span = short.end - short.start;
        assert!((short.fade_in / span - 0.25).abs() < 1e-5);
        assert!((short.fade_out / span - 0.75).abs() < 1e-5);
        assert!((short.gain_at(short.start + short.fade_in) - 1.0).abs() < 1e-5);
        let first = (short.start * OUTPUT_RATE as f64).ceil() / OUTPUT_RATE as f64;
        let last = ((short.end * OUTPUT_RATE as f64).ceil() - 1.0) / OUTPUT_RATE as f64;
        assert_eq!(short.gain_at(first), 0.0);
        assert_eq!(short.gain_at(last), 0.0);

        // Track extends beyond the source. Its real audible end must fade, not the
        // later empty track boundary. The source-in adjustment is part of the span.
        track.start = 0.0;
        track.end = 1.0;
        track.clip.source_in = 0.9;
        track.clip.set_fades(0.0, 0.05);
        let exhausted = ClipEnvelope::new(&track, &pcm);
        assert!((exhausted.end - 0.1).abs() < 1e-6);
        assert_eq!(exhausted.gain_at(0.01), 1.0);
        assert!(exhausted.gain_at(0.08) < 0.5);
        assert_eq!(exhausted.gain_at(exhausted.end - period), 0.0);
        assert_eq!(exhausted.gain_at(0.2), 0.0);
    }

    #[test]
    fn real_game_wav_and_wrapped_ogg_manual_fades_match_export() {
        use std::{
            sync::atomic::AtomicBool,
            time::{SystemTime, UNIX_EPOCH},
        };
        let Ok(game) = GameRoot::detect() else {
            return;
        };
        let wav = AudioClip::game(&game, "sounds/AMB/AIRPLANE.WAV").unwrap();
        let ogg = AudioClip::game(&game, "sounds/CITY_SOUND/CHURCH1.OGG").unwrap();
        assert_eq!(
            (wav.fade_in, wav.fade_out, ogg.fade_in, ogg.fade_out),
            (0., 0., 0., 0.)
        );
        let mut wav = wav;
        let mut ogg = ogg;
        wav.source_in = 5.0;
        ogg.source_in = 0.5;
        wav.set_fades(0.015, 0.02);
        ogg.set_fades(0.005, 0.008);
        let tracks = [
            AudioTrack {
                clip: wav,
                start: 0.01,
                end: 0.09,
            },
            AudioTrack {
                clip: ogg,
                start: 0.025,
                end: 0.07,
            },
        ];
        let resolved: Vec<_> = tracks
            .iter()
            .map(|t| ResolvedTrack {
                track: t.clone(),
                path: t.clip.path.resolve(&game).unwrap(),
            })
            .collect();
        let mut cache = AudioCache::default();
        for r in &resolved {
            cache.ensure(&r.path).unwrap();
        }
        let n = OUTPUT_RATE as usize / 10;
        let mut live = vec![0i16; n * 2];
        for (i, chunk) in live.chunks_mut(BLOCK_FRAMES * 2).enumerate() {
            mix_block(
                chunk,
                (i * BLOCK_FRAMES) as f64 / OUTPUT_RATE as f64,
                &resolved,
                &mut cache,
            );
        }
        let first = (tracks[0].start as f64 * OUTPUT_RATE as f64).ceil() as usize;
        let last = (tracks[0].end as f64 * OUTPUT_RATE as f64).ceil() as usize - 1;
        assert!(live[..=first * 2 + 1].iter().all(|v| *v == 0));
        assert!(live[last * 2..].iter().all(|v| *v == 0));
        assert!(live[first * 2 + 2..last * 2].iter().any(|v| *v != 0));
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p =
            std::env::temp_dir().join(format!("vital-fade-qa-{}-{nonce}.wav", std::process::id()));
        struct Temporary(PathBuf);
        impl Drop for Temporary {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let temp = Temporary(p.clone());
        write_movie_wav(&game, &tracks, 0.1, &p, &AtomicBool::new(false)).unwrap();
        let bytes = fs::read(&temp.0).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[36..40], b"data");
        let export: Vec<i16> = bytes[44..]
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect();
        assert_eq!(export.len(), live.len());
        assert_eq!(
            export, live,
            "Live / export sample parity must include fades, source offsets and overlap"
        );
        println!("Manual fade WAV + wrapped OGG: export/live {} stereo frames exactly equal, zero edge samples", n);
    }

    #[test]
    fn rejects_external_and_invalid_paths() {
        let root = GameRoot(PathBuf::from("C:/dummy"));
        assert!(AudioPath::Game("sounds/../test.wav".into())
            .resolve(&root)
            .is_err());
        assert!(AudioPath::Game("rf2/a.wav".into()).resolve(&root).is_err());
        assert!(AudioClip::import(Path::new("relative.wav")).is_err());
        assert!(AudioClip::import(Path::new(r"\\server\share\clip.wav")).is_err());
    }
}

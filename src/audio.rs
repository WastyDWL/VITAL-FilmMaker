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

fn imported_audio_path(path: &Path) -> io::Result<PathBuf> {
    if !is_local_drive_path(path) || !accepted_extension(path) {
        return Err(data_error("Select a local WAV, OGG or MP3 file"));
    }
    let path = fs::canonicalize(path)?;
    if !is_local_drive_path(&path) || !path.is_file() {
        return Err(data_error("Select a local WAV, OGG or MP3 file"));
    }
    Ok(path)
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
/// Authored mixer routing; Auto classifies original game paths and leaves imported
/// material on Effects until the author explicitly chooses another bus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioBus {
    #[default]
    Auto,
    Voice,
    Environment,
    Music,
    Effects,
}
impl AudioBus {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Voice,
        Self::Environment,
        Self::Music,
        Self::Effects,
    ];
    pub const MIX_BUSES: [Self; 4] = [Self::Voice, Self::Environment, Self::Music, Self::Effects];
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Авто",
            Self::Voice => "Голоса",
            Self::Environment => "Окружение",
            Self::Music => "Музыка",
            Self::Effects => "Эффекты",
        }
    }
    pub fn classify(path: &AudioPath) -> Self {
        let AudioPath::Game(rel) = path else {
            return Self::Effects;
        };
        let folder = rel
            .split(['/', '\\'])
            .nth(1)
            .unwrap_or_default()
            .to_ascii_lowercase();
        match folder.as_str() {
            "voice" | "voices" | "dialogue" | "dialogues" => Self::Voice,
            "music" => Self::Music,
            "amb" | "animal" | "bar_new" | "city_sound" | "dvor" | "kichen" | "room" | "street"
            | "vodopad_reka" => Self::Environment,
            _ => Self::Effects,
        }
    }
}
/// A linear unity gain (1 = 0 dB) and explicit mute/solo. Mute wins over solo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BusMix {
    pub gain: f32,
    pub mute: bool,
    pub solo: bool,
}
impl Default for BusMix {
    fn default() -> Self {
        Self {
            gain: 1.0,
            mute: false,
            solo: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioMixer {
    pub master_gain: f32,
    pub master_mute: bool,
    pub voice: BusMix,
    pub environment: BusMix,
    pub music: BusMix,
    pub effects: BusMix,
}
impl Default for AudioMixer {
    fn default() -> Self {
        Self {
            master_gain: 1.0,
            master_mute: false,
            voice: BusMix::default(),
            environment: BusMix::default(),
            music: BusMix::default(),
            effects: BusMix::default(),
        }
    }
}
impl AudioMixer {
    pub fn bus(&self, bus: AudioBus) -> &BusMix {
        match bus {
            AudioBus::Voice => &self.voice,
            AudioBus::Environment => &self.environment,
            AudioBus::Music => &self.music,
            AudioBus::Auto | AudioBus::Effects => &self.effects,
        }
    }
    pub fn bus_mut(&mut self, bus: AudioBus) -> &mut BusMix {
        match bus {
            AudioBus::Voice => &mut self.voice,
            AudioBus::Environment => &mut self.environment,
            AudioBus::Music => &mut self.music,
            AudioBus::Auto | AudioBus::Effects => &mut self.effects,
        }
    }
    /// Resolve muted/solo tracks and return a non-destructive playback view of the clip.
    /// Both the live transport and offline mix use this exact view (no gain is written
    /// back into the authored clip). The final per-clip gain is bounded as before.
    pub fn apply(&self, clip: &AudioClip) -> Option<AudioClip> {
        let b = self.bus(clip.resolved_bus());
        if self.master_mute
            || b.mute
            || (AudioBus::MIX_BUSES.iter().any(|&v| self.bus(v).solo) && !b.solo)
        {
            return None;
        }
        let clean = |g: f32| {
            if g.is_finite() {
                g.clamp(0.0, 4.0)
            } else {
                0.0
            }
        };
        let gain = (clean(clip.gain) * clean(b.gain) * clean(self.master_gain)).min(4.0);
        if gain == 0.0 {
            return None;
        }
        let mut out = clip.clone();
        out.gain = gain;
        Some(out)
    }
}
/// An authored point sound source in world metres (Y up). A centred stereo source
/// remains unchanged unless this is explicitly enabled by the author.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpatialSource {
    pub position: [f32; 3],
    pub reference_distance: f32,
    pub far_distance: f32,
}
impl Default for SpatialSource {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            reference_distance: 2.0,
            far_distance: 100.0,
        }
    }
}
impl SpatialSource {
    pub fn valid(&self) -> bool {
        self.position.iter().all(|v| v.is_finite())
            && self.reference_distance.is_finite()
            && self.far_distance.is_finite()
            && self.reference_distance >= 0.01
            && self.far_distance > self.reference_distance
            && self.far_distance <= 10000.0
    }
    fn listener(self, camera: &crate::project::CameraKey) -> (f32, f32) {
        // f64 avoids overflow for unusual authored coordinates. X/Z azimuth follows
        // Renderer::Camera's Y-up orientation and +Z forward / +X right convention.
        let delta: [f64; 3] =
            std::array::from_fn(|i| self.position[i] as f64 - camera.position[i] as f64);
        let distance = delta[0].hypot(delta[1]).hypot(delta[2]);
        let near = self.reference_distance as f64;
        let far = self.far_distance as f64;
        let gain = if distance <= near {
            1.0
        } else if distance >= far {
            0.0
        } else {
            ((near / distance - near / far) / (1.0 - near / far)).clamp(0.0, 1.0)
        };
        let fx = camera.forward[0] as f64;
        let fz = camera.forward[2] as f64;
        let heading = fx.hypot(fz);
        let horizontal = delta[0].hypot(delta[2]);
        let pan = if heading <= 1e-8 || horizontal <= 1e-8 {
            0.0
        } else {
            ((fz * delta[0] - fx * delta[2]) / (heading * horizontal)).clamp(-1.0, 1.0)
        };
        (
            if gain.is_finite() { gain as f32 } else { 1.0 },
            if pan.is_finite() { pan as f32 } else { 0.0 },
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct SpatialKey {
    time: f64,
    gain: f32,
    pan: f32,
}
/// Nonserialized playback cache: calculated from the immutable authored camera path.
/// Duplicate timestamps represent an exact hard-cut left limit and right value.
#[derive(Clone, Debug, Default)]
pub struct SpatialCurve {
    keys: std::sync::Arc<[SpatialKey]>,
}
impl PartialEq for SpatialCurve {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.keys, &other.keys) || self.keys == other.keys
    }
}
impl SpatialCurve {
    const MAX_EVENTS: usize = 4096;
    const MAX_REGULAR: usize = 4096;
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    fn cursor(&self, time: f64) -> SpatialCursor<'_> {
        SpatialCursor {
            keys: &self.keys,
            next: self.keys.partition_point(|k| k.time <= time),
        }
    }
    /// A bounded 30 Hz interpolation curve plus exact authored key/cut boundaries.
    /// Duplicate-time keys retain the previous camera up to but not at the cut;
    /// unlike subtracting a fixed delta, this does not smear an abrupt switch over
    /// an entire audio block. CPU/memory stay bounded even for long sequences.
    fn build(
        source: SpatialSource,
        p: &crate::project::Project,
        start: f32,
        end: f32,
        fallback: Option<&crate::project::CameraKey>,
    ) -> Option<Self> {
        use crate::project::CameraInterpolation;
        if !source.valid() || !start.is_finite() || !end.is_finite() || end <= start {
            return None;
        }
        // Exclude the portion after the export boundary when possible, but preserve
        // arbitrary authored clip bounds when they remain within the supported range.
        let start = start.max(0.0);
        let end = if p.duration.is_finite() {
            end.min(p.duration.max(start))
        } else {
            end
        };
        if end <= start {
            return None;
        }
        // At a cut, sample a left limit at the previous representable f32 and store
        // it at the exact same timestamp as the new value. Binary search selects
        // the right hand value for the first sample at/after the cut.
        let mut cuts: Vec<f32> = p
            .director
            .cuts
            .iter()
            .filter_map(|c| (c.t.is_finite() && c.t > start && c.t <= end).then_some(c.t))
            .take(Self::MAX_EVENTS + 1)
            .collect();
        let mut authored: Vec<f32> = Vec::new();
        let key_lists = std::iter::once(p.camera.as_slice())
            .chain(p.director.cameras.iter().map(|c| c.keys.as_slice()));
        for keys in key_lists {
            for k in keys
                .iter()
                .filter(|k| k.t.is_finite() && k.t > start && k.t < end)
            {
                if authored.len() < Self::MAX_EVENTS {
                    authored.push(k.t);
                }
            }
            for pair in keys.windows(2) {
                let t = pair[1].t;
                if pair[0].interpolation == CameraInterpolation::Cut
                    && t.is_finite()
                    && t > start
                    && t <= end
                {
                    cuts.push(t);
                    if cuts.len() > Self::MAX_EVENTS {
                        return None;
                    }
                }
            }
        }
        if cuts.len() > Self::MAX_EVENTS {
            return None;
        }
        cuts.sort_by(f32::total_cmp);
        cuts.dedup();
        // Use capped regular subdivisions and exact knots, prioritizing hard cuts.
        let regular = ((end - start) as f64 * 30.0)
            .ceil()
            .clamp(1.0, Self::MAX_REGULAR as f64) as usize;
        let mut times: Vec<(f32, bool)> =
            Vec::with_capacity(regular + 1 + authored.len() + cuts.len() * 2);
        for i in 0..=regular {
            let t = if i == 0 {
                start
            } else if i == regular {
                end
            } else {
                (start as f64 + (end - start) as f64 * i as f64 / regular as f64) as f32
            };
            times.push((t, false));
        }
        times.extend(authored.into_iter().map(|t| (t, false)));
        // true sorts first in the comparator (left side of a hard cut).
        for t in cuts {
            times.push((t, true));
            times.push((t, false));
        }
        times.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        times.dedup();
        let mut out = Vec::with_capacity(times.len());
        for (t, left) in times {
            let sample_time = if left && t > 0.0 {
                f32::from_bits(t.to_bits() - 1)
            } else {
                t
            };
            let owned = p.sample(sample_time);
            let camera = owned.as_ref().or(fallback)?;
            let (gain, pan) = source.listener(camera);
            out.push(SpatialKey {
                time: t as f64,
                gain,
                pan,
            });
        }
        Some(Self { keys: out.into() })
    }
}
struct SpatialCursor<'a> {
    keys: &'a [SpatialKey],
    next: usize,
}
impl SpatialCursor<'_> {
    fn at(&mut self, time: f64) -> (f32, f32) {
        while self.next < self.keys.len() && self.keys[self.next].time <= time {
            self.next += 1;
        }
        let Some(a) = self.next.checked_sub(1).and_then(|i| self.keys.get(i)) else {
            return self.keys.first().map_or((1., 0.), |k| (k.gain, k.pan));
        };
        let Some(b) = self.keys.get(self.next) else {
            return (a.gain, a.pan);
        };
        let u = ((time - a.time) / (b.time - a.time).max(f64::EPSILON)).clamp(0., 1.) as f32;
        (a.gain + (b.gain - a.gain) * u, a.pan + (b.pan - a.pan) * u)
    }
}
/// Report the exact consequence of an explicitly selected replacement file.
/// Timeline start/end remain author-controlled; the new source may run out earlier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioRelinkReport {
    pub old_duration: f32,
    pub new_duration: f32,
    pub old_source_in: f32,
    pub new_source_in: f32,
    /// A game Auto route (e.g. VOICES) would become Effects on an imported path.
    /// Preserve its *effective* bus explicitly in that case, and disclose it.
    pub preserved_auto_bus: Option<AudioBus>,
}
impl AudioRelinkReport {
    pub fn source_in_clamped(&self) -> bool {
        self.old_source_in.to_bits() != self.new_source_in.to_bits()
    }
}
/// Exact source resolution diagnostics for existing authored tracks; no search,
/// substitution, copying, decoding or modification of game/authoring files.
#[derive(Clone, Debug)]
pub struct MissingAudio {
    pub track_index: usize,
    pub uid: u64,
    pub name: String,
    pub source: AudioPath,
    pub expected_path: PathBuf,
    pub error: String,
}
pub fn resolve_missing_audio(
    game: &GameRoot,
    tracks: &[crate::project::Track],
) -> Vec<MissingAudio> {
    tracks
        .iter()
        .enumerate()
        .filter_map(|(track_index, t)| {
            let source = t.audio.as_ref()?.path.clone();
            let error = source.resolve(game).err()?.to_string();
            let expected_path = match &source {
                AudioPath::Game(rel) => game.0.join(rel),
                AudioPath::Imported(p) => p.clone(),
            };
            Some(MissingAudio {
                track_index,
                uid: t.rig.uid,
                name: t.name.clone(),
                source,
                expected_path,
                error,
            })
        })
        .collect()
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
    #[serde(default)]
    pub bus: AudioBus,
    /// Linear stereo balance: -1 left, 0 exact legacy center, +1 right.
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub spatial: Option<SpatialSource>,
    #[serde(skip)]
    pub spatial_curve: SpatialCurve,
}
impl AudioClip {
    pub fn set_spatial(
        &mut self,
        position: [f32; 3],
        reference_distance: f32,
        far_distance: f32,
    ) -> bool {
        let source = SpatialSource {
            position,
            reference_distance,
            far_distance,
        };
        if !source.valid() {
            return false;
        }
        self.spatial = Some(source);
        self.spatial_curve = Default::default();
        true
    }
    pub fn clear_spatial(&mut self) {
        self.spatial = None;
        self.spatial_curve = Default::default();
    }
    /// Prepare a cloned playback clip after an authored camera/clip edit, not on
    /// every timer tick. Returns false if the director has no usable listener key
    /// (the unchanged stereo mix remains audible), or the event budget is exceeded.
    pub fn prepare_spatial(&mut self, p: &crate::project::Project, start: f32, end: f32) -> bool {
        self.prepare_spatial_with_fallback(p, start, end, None)
    }
    pub fn prepare_spatial_with_fallback(
        &mut self,
        p: &crate::project::Project,
        start: f32,
        end: f32,
        fallback: Option<&crate::project::CameraKey>,
    ) -> bool {
        self.spatial_curve = Default::default();
        let Some(source) = self.spatial else {
            return true;
        };
        let Some(curve) = SpatialCurve::build(source, p, start, end, fallback) else {
            return false;
        };
        self.spatial_curve = curve;
        true
    }
    pub fn resolved_bus(&self) -> AudioBus {
        if self.bus == AudioBus::Auto {
            AudioBus::classify(&self.path)
        } else {
            self.bus
        }
    }
    pub fn set_pan(&mut self, pan: f32) {
        self.pan = if pan.is_finite() {
            pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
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
            bus: AudioBus::Auto,
            pan: 0.0,
            spatial: None,
            spatial_curve: Default::default(),
        })
    }
    /// Relink only to a file consciously chosen by the author. Fully validate the
    /// existing source's decoded duration first; a failed replacement leaves every
    /// authored field untouched. The clip's fades remain requested values (bounded
    /// to the audible span by ClipEnvelope), not silently shortened during relink.
    pub fn relink_external(&mut self, path: &Path) -> io::Result<AudioRelinkReport> {
        let path = imported_audio_path(path)?;
        let decoded = decode(&path)?;
        let duration = decoded.frames() as f32 / decoded.rate as f32;
        if !duration.is_finite() || duration <= 0.0 {
            return Err(data_error("Replacement audio has no playable duration"));
        }
        let old_duration = self.duration;
        let old_source_in = self.source_in;
        // A shorter file cannot honor an out-of-range start offset. Preserve the
        // original when valid; otherwise retain up to a 10 ms tail (or the entire
        // source when shorter) so the start is not equal to EOF. Report explicitly.
        let source_in =
            if old_source_in.is_finite() && old_source_in >= 0.0 && old_source_in < duration {
                old_source_in
            } else if old_source_in.is_finite() && old_source_in >= duration {
                (duration - 0.01).max(0.0)
            } else {
                0.0
            };
        let prior_bus = self.resolved_bus();
        let replacement = AudioPath::Imported(path);
        let preserved_auto_bus =
            if self.bus == AudioBus::Auto && prior_bus != AudioBus::classify(&replacement) {
                Some(prior_bus)
            } else {
                None
            };
        self.path = replacement;
        self.duration = duration;
        self.source_in = source_in;
        if let Some(bus) = preserved_auto_bus {
            self.bus = bus;
        }
        self.spatial_curve = Default::default(); // runtime cache only; authored position is preserved
        Ok(AudioRelinkReport {
            old_duration,
            new_duration: duration,
            old_source_in,
            new_source_in: source_in,
            preserved_auto_bus,
        })
    }
    pub fn import(path: &Path) -> io::Result<Self> {
        let path = imported_audio_path(path)?;
        let duration = probe_duration(&path)?;
        Ok(Self {
            path: AudioPath::Imported(path),
            duration,
            source_in: 0.0,
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            bus: AudioBus::Auto,
            pan: 0.0,
            spatial: None,
            spatial_curve: Default::default(),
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
            && self.clip.pan.is_finite()
            && self.clip.spatial.as_ref().is_none_or(SpatialSource::valid)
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
fn check_cancelled(cancel: Option<&std::sync::atomic::AtomicBool>) -> io::Result<()> {
    if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Audio render cancelled",
        ));
    }
    Ok(())
}
fn decode_reader(format: Box<dyn FormatReader>) -> io::Result<Decoded> {
    decode_reader_cancellable(format, None)
}
fn decode_reader_cancellable(
    mut format: Box<dyn FormatReader>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<Decoded> {
    check_cancelled(cancel)?;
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
        check_cancelled(cancel)?;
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
    check_cancelled(cancel)?;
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
    decode_cancellable(path, None)
}
fn decode_cancellable(
    path: &Path,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<Decoded> {
    check_cancelled(cancel)?;
    decode_reader_cancellable(reader(path)?, cancel)
}
/// Read an explicitly authored existing audio source for dialogue analysis. Returns
/// native sample rate, channel count, and interleaved PCM; no source is modified.
pub fn dialogue_pcm(game: &GameRoot, clip: &AudioClip) -> io::Result<(u32, usize, Vec<i16>)> {
    let decoded = decode(&clip.path.resolve(game)?)?;
    Ok((decoded.rate, decoded.channels, decoded.samples))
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
        self.ensure_cancellable(path, None)
    }
    fn ensure_cancellable(
        &mut self,
        path: &Path,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> io::Result<()> {
        check_cancelled(cancel)?;
        self.tick += 1;
        if let Some(cached) = self.entries.get_mut(path) {
            cached.used = self.tick;
            return Ok(());
        }
        if self.failed.contains(path) {
            return Err(data_error("Audio source previously failed"));
        }
        let data = match decode_cancellable(path, cancel) {
            Ok(data) => data,
            Err(e) => {
                if e.kind() != io::ErrorKind::Interrupted {
                    self.failed.insert(path.to_owned());
                }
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
/// The one sample mixer used by the WinMM preview, MP4 PCM export and native
/// cutscene WAV export. Keeping this contribution separate lets the offline mixer
/// decode/evict one active source at a time without ever omitting overlaps.
fn mix_track(sum: &mut [f32], time: f64, t: &AudioTrack, decoded: &Decoded) {
    let gain = t.clip.gain.clamp(0.0, 4.0);
    let pan = t.clip.pan.clamp(-1.0, 1.0);
    let balance = [1.0 - pan.max(0.0), 1.0 + pan.min(0.0)];
    let envelope = ClipEnvelope::new(t, decoded);
    let positional = !t.clip.spatial_curve.is_empty();
    let mut spatial = t.clip.spatial_curve.cursor(time);
    for (frame, sample) in sum.chunks_exact_mut(2).enumerate() {
        let t_global = time + frame as f64 / OUTPUT_RATE as f64;
        if t_global < t.start as f64 || t_global >= t.end as f64 {
            continue;
        }
        let t_source = t_global - t.start as f64 + t.clip.source_in as f64;
        let gain = gain * envelope.gain_at(t_global);
        if positional {
            let (attenuation, camera_pan) = spatial.at(t_global);
            let pan = (camera_pan + pan).clamp(-1.0, 1.0);
            // Positioned mono source; viewport and both export paths use the same
            // camera-relative attenuation, authored pan and continuous fade.
            let mono = (decoded.sample_at(t_source, 0) + decoded.sample_at(t_source, 1))
                * 0.5
                * gain
                * attenuation;
            sample[0] += mono * (1.0 - pan.max(0.0));
            sample[1] += mono * (1.0 + pan.min(0.0));
        } else {
            for ch in 0..2 {
                sample[ch] += decoded.sample_at(t_source, ch) * gain * balance[ch];
            }
        }
    }
}
fn pcm16(v: f32) -> i16 {
    v.round().clamp(-32768.0, 32767.0) as i16
}
fn mix_block(out: &mut [i16], time: f64, tracks: &[ResolvedTrack], cache: &mut AudioCache) {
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
        mix_track(&mut sum, time, t, &cached.data);
    }
    for (dst, f) in out.iter_mut().zip(sum) {
        *dst = pcm16(f);
    }
}
fn resolve_offline_tracks(
    game: &GameRoot,
    clips: &[AudioTrack],
    seconds: f64,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<Vec<ResolvedTrack>> {
    check_cancelled(cancel)?;
    let mut tracks = Vec::new();
    for t in clips {
        check_cancelled(cancel)?;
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
    Ok(tracks)
}
fn mix_offline_block(
    out: &mut [i16],
    frame: u64,
    tracks: &[ResolvedTrack],
    cache: &mut AudioCache,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<()> {
    check_cancelled(cancel)?;
    let time = frame as f64 / OUTPUT_RATE as f64;
    let end = (frame + (out.len() / 2) as u64) as f64 / OUTPUT_RATE as f64;
    let mut sum = vec![0.0f32; out.len()];
    for r in tracks
        .iter()
        .filter(|r| (r.track.start as f64) < end && (r.track.end as f64) > time)
    {
        // Decode/mix before ensuring the next source; CACHE_LIMIT eviction never
        // causes a clip to be dropped from a dense offline mix.
        cache.ensure_cancellable(&r.path, cancel)?;
        mix_track(&mut sum, time, &r.track, &cache.entries[&r.path].data);
    }
    for (dst, v) in out.iter_mut().zip(sum) {
        *dst = pcm16(v);
    }
    Ok(())
}
fn wav_header(rate: u32, channels: u16, bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + bytes).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&channels.to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    let align = channels * 2;
    h[28..32].copy_from_slice(&(rate * align as u32).to_le_bytes());
    h[32..34].copy_from_slice(&align.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    h
}
/// Export the already-authored timeline, using the same sample rate, source offsets,
/// fades, panning and camera-relative audio as the live mixer.
/// No generated audio and no missing source substitution.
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
    if !seconds.is_finite() || seconds <= 0. {
        return Err(data_error("Invalid export audio duration"));
    }
    let frames = (seconds * OUTPUT_RATE as f64).round() as u64;
    let bytes = frames
        .checked_mul(4)
        .filter(|n| *n <= u32::MAX as u64 - 36)
        .ok_or_else(|| data_error("Audio track too long for WAV"))? as u32;
    let tracks = resolve_offline_tracks(game, clips, seconds, Some(cancelled))?;
    check_cancelled(Some(cancelled))?;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let mut out = BufWriter::new(file);
    out.write_all(&wav_header(OUTPUT_RATE, 2, bytes))?;
    let mut cache = AudioCache::default();
    let mut pos = 0u64;
    let mut block = vec![0i16; BLOCK_FRAMES * 2];
    let mut pcm = Vec::with_capacity(BLOCK_FRAMES * 4);
    while pos < frames {
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Export cancelled",
            ));
        }
        let n = (frames - pos).min(BLOCK_FRAMES as u64) as usize;
        mix_offline_block(
            &mut block[..n * 2],
            pos,
            &tracks,
            &mut cache,
            Some(cancelled),
        )?;
        pcm.clear();
        for &v in &block[..n * 2] {
            pcm.extend_from_slice(&v.to_le_bytes());
        }
        out.write_all(&pcm)?;
        pos += n as u64;
    }
    out.flush()
}
const NATIVE_RATE: u32 = 22050;
const MAX_NATIVE_WAV_BYTES: usize = 32 * 1024 * 1024;
// 48,000 / 22,050 = 320/147 exactly; precompute 147 fractional-phase kernels.
const NATIVE_NUM: u64 = 320;
const NATIVE_DEN: u64 = 147;
const NATIVE_HALF: i64 = 64;
const NATIVE_TAPS: usize = (NATIVE_HALF * 2) as usize;
fn native_filter() -> Vec<[f32; NATIVE_TAPS]> {
    // Blackman-windowed sinc; cutoff 9.84 kHz leaves a transition band before
    // the 11.025 kHz destination Nyquist. Per-phase normalization preserves DC.
    let cutoff = 0.205f64;
    (0..NATIVE_DEN)
        .map(|phase| {
            let fraction = phase as f64 / NATIVE_DEN as f64;
            let mut taps = [0f32; NATIVE_TAPS];
            let mut sum = 0f64;
            for (i, w) in taps.iter_mut().enumerate() {
                let x = (i as i64 - NATIVE_HALF + 1) as f64 - fraction;
                let a = std::f64::consts::PI * x / NATIVE_HALF as f64;
                let window = 0.42 + 0.5 * a.cos() + 0.08 * (2.0 * a).cos();
                let sinc = if x.abs() < 1e-12 {
                    2.0 * cutoff
                } else {
                    (2.0 * std::f64::consts::PI * cutoff * x).sin() / (std::f64::consts::PI * x)
                };
                let k = sinc * window;
                *w = k as f32;
                sum += k;
            }
            for w in &mut taps {
                *w /= sum as f32;
            }
            taps
        })
        .collect()
}
/// Render selected, existing timeline audio to the native SDK cutscene format:
/// standard PCM16 mono WAV at 22,050 Hz. Source files are only read, and export
/// returns bytes for the caller's chosen destination; no game files are written.
/// The stereo fold-down and anti-aliased resampling are bounded streaming edits;
/// absent/trimmed/out-of-range regions remain silence (zero padding, no synthesis).
pub fn native_cutscene_wav(
    game: &GameRoot,
    clips: &[AudioTrack],
    seconds: f64,
) -> io::Result<Vec<u8>> {
    if !seconds.is_finite() || seconds <= 0. {
        return Err(data_error("Invalid cutscene audio duration"));
    }
    let native_frames = (seconds * NATIVE_RATE as f64).round() as u64;
    let bytes = native_frames
        .checked_mul(2)
        .filter(|n| *n > 0 && *n <= MAX_NATIVE_WAV_BYTES as u64 - 44)
        .ok_or_else(|| data_error("Native cutscene WAV exceeds 32 MiB"))? as u32;
    let input_frames = (seconds * OUTPUT_RATE as f64).round() as u64;
    let tracks = resolve_offline_tracks(game, clips, seconds, None)?;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend_from_slice(&wav_header(NATIVE_RATE, 1, bytes));
    if tracks.is_empty() || input_frames == 0 {
        out.resize(44 + bytes as usize, 0);
        return Ok(out);
    }
    let filters = native_filter();
    let mut cache = AudioCache::default();
    // Only the current 48k mono blocks and 128-tap filter neighborhood are held in
    // memory, regardless of movie length. Source decoder cache remains bounded.
    let mut stereo = vec![0i16; BLOCK_FRAMES * 2];
    let mut mono = Vec::<f32>::with_capacity(BLOCK_FRAMES + NATIVE_TAPS * 2);
    let mut base = 0u64;
    let mut mixed = 0u64;
    for q in 0..native_frames {
        let time = q * NATIVE_NUM;
        let center = time / NATIVE_DEN;
        let phase = (time % NATIVE_DEN) as usize;
        let need = (center + NATIVE_HALF as u64).min(input_frames - 1);
        while mixed <= need {
            let keep = center.saturating_sub(NATIVE_HALF as u64);
            let discard = keep.saturating_sub(base).min(mono.len() as u64) as usize;
            mono.drain(..discard);
            base += discard as u64;
            let n = (input_frames - mixed).min(BLOCK_FRAMES as u64) as usize;
            if n == 0 {
                break;
            }
            mix_offline_block(&mut stereo[..n * 2], mixed, &tracks, &mut cache, None)?;
            mono.extend(
                stereo[..n * 2]
                    .chunks_exact(2)
                    .map(|v| (v[0] as f32 + v[1] as f32) * 0.5),
            );
            mixed += n as u64;
        }
        let first = center as i64 - NATIVE_HALF + 1;
        let mut sample = 0f32;
        // All out-of-range values are genuinely absent source/silence. Nothing is
        // reconstructed beyond the authored timeline duration.
        for (i, &w) in filters[phase].iter().enumerate() {
            let index = first + i as i64;
            if index >= base as i64 && (index as u64) < input_frames {
                if let Some(&v) = mono.get((index as u64 - base) as usize) {
                    sample += v * w;
                }
            }
        }
        out.extend_from_slice(&pcm16(sample).to_le_bytes());
    }
    Ok(out)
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
            bus: AudioBus::Auto,
            pan: 0.0,
            spatial: None,
            spatial_curve: Default::default(),
        }
    }

    #[test]
    fn spatial_audio_distance_pan_and_exact_camera_cut() {
        use crate::project::{CameraInterpolation, CameraKey, Project};
        let key = |t, position, forward| CameraKey {
            t,
            position,
            forward,
            hfov_deg: 75.,
            up: Some([0., 1., 0.]),
            interpolation: CameraInterpolation::Linear,
        };
        let mut p = Project::default();
        p.duration = 4.;
        p.key(key(0., [0., 0., 0.], [0., 0., 1.]));
        p.key(key(4., [0., 0., 0.], [0., 0., 1.]));
        let other = p
            .director
            .create("Reverse".into(), key(0., [0., 0., 0.], [0., 0., -1.]))
            .unwrap();
        assert!(p.director.set_cut(2., other));
        let mut clip = numeric_clip();
        let old = r#"{"path":{"kind":"game","path":"sounds/test.wav"},"duration":2.0}"#;
        let legacy: AudioClip = serde_json::from_str(old).unwrap();
        assert!(legacy.spatial.is_none());
        assert!(legacy.spatial_curve.is_empty());
        assert!(!clip.set_spatial([f32::NAN, 0., 0.], 1., 10.));
        assert!(clip.set_spatial([1., 0., 0.], 1., 10.));
        assert!(clip.prepare_spatial(&p, 0., 4.));
        let before = clip.spatial_curve.cursor(1.999).at(1.999);
        let after = clip.spatial_curve.cursor(2.).at(2.);
        assert_eq!(before, (1., 1.));
        assert_eq!(after, (1., -1.));
        let saved = serde_json::to_string(&clip).unwrap();
        let rt: AudioClip = serde_json::from_str(&saved).unwrap();
        assert_eq!(rt.spatial, clip.spatial);
        assert!(rt.spatial_curve.is_empty());
        assert!(!saved.contains("spatial_curve"));
        let path = PathBuf::from("spatial-numeric-fixture");
        let mut cache = AudioCache::default();
        // Existing numeric PCM only; no generated source or playback.
        cache.entries.insert(
            path.clone(),
            Cached {
                used: 0,
                data: Decoded {
                    rate: OUTPUT_RATE,
                    channels: 2,
                    samples: vec![1000, 3000].repeat(OUTPUT_RATE as usize * 4),
                },
            },
        );
        clip.duration = 4.;
        let track = ResolvedTrack {
            track: AudioTrack {
                clip: clip.clone(),
                start: 0.,
                end: 4.,
            },
            path,
        };
        let mut out = [0i16; 8];
        mix_block(&mut out, 1., &[track.clone()], &mut cache);
        assert_eq!(out, [0, 2000, 0, 2000, 0, 2000, 0, 2000]);
        mix_block(&mut out, 3., &[track], &mut cache);
        assert_eq!(out, [2000, 0, 2000, 0, 2000, 0, 2000, 0]);
        let source = SpatialSource {
            position: [0., 0., 5.],
            reference_distance: 1.,
            far_distance: 10.,
        };
        let (gain, pan) = source.listener(&key(0., [0., 0., 0.], [0., 0., 1.]));
        assert!((gain - 1. / 9.).abs() < 1e-6);
        assert_eq!(pan, 0.);
        assert_eq!(source.listener(&key(0., [0., 0., -5.], [0., 0., 1.])).0, 0.);
        clip.clear_spatial();
        assert!(clip.spatial.is_none() && clip.spatial_curve.is_empty());
    }
    #[test]
    fn spatial_audio_holds_prior_key_until_interpolation_cut_and_bounds_curve() {
        use crate::project::{CameraInterpolation, CameraKey, Project};
        let mut p = Project::default();
        p.duration = 3600.;
        let key = |t, position| CameraKey {
            t,
            position,
            forward: [0., 0., 1.],
            hfov_deg: 75.,
            up: None,
            interpolation: CameraInterpolation::Cut,
        };
        p.key(key(0., [0., 0., 0.]));
        p.key(key(2., [20., 0., 0.]));
        let mut clip = numeric_clip();
        assert!(clip.set_spatial([0., 0., 0.], 1., 10.));
        assert!(clip.prepare_spatial(&p, 0., 3600.));
        assert!(clip.spatial_curve.len() <= SpatialCurve::MAX_REGULAR + 4);
        assert_eq!(clip.spatial_curve.cursor(1.9).at(1.9), (1., 0.));
        assert_eq!(clip.spatial_curve.cursor(2.).at(2.).0, 0.);
        p.camera.clear();
        assert!(!clip.prepare_spatial(&p, 0., 1.));
        assert!(clip.spatial_curve.is_empty());
        assert!(clip.prepare_spatial_with_fallback(&p, 0., 1., Some(&key(0., [0., 0., 0.]))));
    }

    #[test]
    fn buses_and_pan_are_shared_non_destructive_and_legacy_unity() {
        let mut clip = numeric_clip();
        clip.path = AudioPath::Game("sounds/VOICES/test.wav".into());
        assert_eq!(clip.resolved_bus(), AudioBus::Voice);
        assert_eq!(
            AudioBus::classify(&AudioPath::Game("sounds\\AMB\\rain.wav".into())),
            AudioBus::Environment
        );
        let old = r#"{"path":{"kind":"game","path":"sounds/test.wav"},"duration":2.0,"source_in":0.0,"gain":1.0}"#;
        let legacy: AudioClip = serde_json::from_str(old).unwrap();
        assert_eq!((legacy.bus, legacy.pan), (AudioBus::Auto, 0.0));
        let mut mixer: AudioMixer = serde_json::from_str("{}").unwrap();
        assert_eq!(mixer.apply(&clip).unwrap(), clip);
        mixer.voice.gain = 0.5;
        mixer.master_gain = 0.5;
        let mixed = mixer.apply(&clip).unwrap();
        assert_eq!(mixed.gain, 0.25);
        assert_eq!(clip.gain, 1.0);
        mixer.music.solo = true;
        assert!(mixer.apply(&clip).is_none());
        mixer.voice.solo = true;
        assert_eq!(mixer.apply(&clip).unwrap().gain, 0.25);
        mixer.voice.mute = true;
        assert!(mixer.apply(&clip).is_none());
        assert_eq!(
            serde_json::from_str::<AudioMixer>(&serde_json::to_string(&mixer).unwrap()).unwrap(),
            mixer
        );
        // Numeric PCM fixture: verify that exact same sample mixer routes pan both for
        // Wave::enqueue and write_movie_wav. No generated audio output is persisted.
        let path = PathBuf::from("pan-numeric-fixture");
        let mut cache = AudioCache::default();
        cache.entries.insert(
            path.clone(),
            Cached {
                used: 0,
                data: Decoded {
                    rate: OUTPUT_RATE,
                    channels: 1,
                    samples: vec![1000; 8],
                },
            },
        );
        clip.gain = 0.5;
        clip.set_pan(-1.0);
        let mut t = ResolvedTrack {
            track: AudioTrack::new(clip, 0.0),
            path,
        };
        let mut out = [0i16; 8];
        mix_block(&mut out, 0.0, &[t.clone()], &mut cache);
        assert_eq!(out, [500, 0, 500, 0, 500, 0, 500, 0]);
        t.track.clip.set_pan(1.0);
        mix_block(&mut out, 0.0, &[t.clone()], &mut cache);
        assert_eq!(out, [0, 500, 0, 500, 0, 500, 0, 500]);
        t.track.clip.set_pan(0.0);
        mix_block(&mut out, 0.0, &[t], &mut cache);
        assert_eq!(out, [500; 8]);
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
        wav.set_pan(-0.25);
        ogg.set_pan(0.35);
        let mut project = crate::project::Project::default();
        project.key(crate::project::CameraKey {
            t: 0.,
            position: [0., 0., 0.],
            forward: [0., 0., 1.],
            hfov_deg: 75.,
            up: None,
            interpolation: Default::default(),
        });
        assert!(ogg.set_spatial([3., 0., 3.], 1., 20.));
        assert!(ogg.prepare_spatial(&project, 0.025, 0.07));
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
            "Live / export sample parity must include fades, source offsets, pan, spatial positioning and overlap"
        );
        println!("Manual fade WAV + wrapped OGG: export/live {} stereo frames exactly equal, zero edge samples", n);
    }

    #[test]
    fn native_wav_exact_sdk_header_and_bounded_duration() {
        let dummy = GameRoot(PathBuf::from("C:/dummy"));
        let seconds = 4095.0 / 30.0;
        // Check a tiny awkward duration to prove round-to-nearest rather than floor.
        let t = 0.01235;
        let n = (t * NATIVE_RATE as f64).round() as usize;
        let wav = native_cutscene_wav(&dummy, &[], t).unwrap();
        assert_eq!(wav.len(), 44 + 2 * n);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 22050);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 44100);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
            wav.len() - 8
        );
        assert_eq!(
            u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize,
            2 * n
        );
        assert!(wav[44..].iter().all(|v| *v == 0));
        assert!(((seconds * NATIVE_RATE as f64).round() as usize) * 2 + 44 < MAX_NATIVE_WAV_BYTES);
        assert!(native_cutscene_wav(&dummy, &[], f64::INFINITY).is_err());
        assert!(native_cutscene_wav(&dummy, &[], 10000.).is_err());
    }
    #[test]
    fn native_polyphase_filter_preserves_dc_and_rejects_high_frequency() {
        let taps = native_filter();
        assert_eq!(taps.len(), 147);
        for row in taps {
            let dc: f32 = row.iter().sum();
            assert!((dc - 1.).abs() < 1e-5);
            // Numerical alternating-sign Nyquist coefficient test, not an audio file.
            let nyquist: f32 = row
                .iter()
                .enumerate()
                .map(|(i, &v)| if i % 2 == 0 { v } else { -v })
                .sum();
            assert!(nyquist.abs() < 1e-4);
            let response = |hz: f64| {
                let (re, im) =
                    row.iter()
                        .enumerate()
                        .fold((0.0f64, 0.0f64), |(re, im), (i, &v)| {
                            let a = std::f64::consts::TAU * hz * i as f64 / OUTPUT_RATE as f64;
                            (re + v as f64 * a.cos(), im + v as f64 * a.sin())
                        });
                re.hypot(im)
            };
            assert!(response(8000.0) > 0.99);
            assert!(response(NATIVE_RATE as f64 / 2.0) < 0.0002);
        }
    }
    #[test]
    fn native_wav_from_existing_game_source_is_deterministic_and_trimmed() {
        let Ok(game) = GameRoot::detect() else {
            return;
        };
        let Ok(mut clip) = AudioClip::game(&game, "sounds/AMB/AIRPLANE.WAV") else {
            return;
        };
        clip.set_pan(0.5);
        clip.source_in = 5.0;
        clip.set_fades(0.01, 0.01);
        let tracks = [AudioTrack {
            clip,
            start: 0.03,
            end: 0.09,
        }];
        let a = native_cutscene_wav(&game, &tracks, 0.15).unwrap();
        let b = native_cutscene_wav(&game, &tracks, 0.15).unwrap();
        assert_eq!(a, b);
        let n = (0.15 * NATIVE_RATE as f64).round() as usize;
        assert_eq!(a.len(), 44 + n * 2);
        let samples: Vec<_> = a[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert!(samples[..NATIVE_RATE as usize / 100]
            .iter()
            .all(|v| *v == 0));
        assert!(samples[(0.12 * NATIVE_RATE as f64) as usize..]
            .iter()
            .all(|v| *v == 0));
        assert!(samples.iter().any(|v| *v != 0));
    }

    #[test]
    fn cooperative_decode_cancel_is_not_cached_as_a_bad_source() {
        use std::sync::atomic::AtomicBool;
        let flag = AtomicBool::new(true);
        let mut cache = AudioCache::default();
        let p = PathBuf::from("cancelled-numeric-fixture");
        let e = cache.ensure_cancellable(&p, Some(&flag)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert!(cache.failed.is_empty());
        assert_eq!(
            decode_cancellable(&p, Some(&flag)).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let mut out = [0i16; 2];
        assert_eq!(
            mix_offline_block(&mut out, 0, &[], &mut cache, Some(&flag))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }
    #[test]
    fn preflight_reports_exact_unresolved_sources_and_uid_without_mutation() {
        let game = GameRoot(PathBuf::from("C:/vital-missing-audio-fixture"));
        let mut p = crate::project::Project::default();
        let mut a = numeric_clip();
        a.path = AudioPath::Game("sounds/VOICES/missing.wav".into());
        let id = p.add_audio(a, "missing voice".into(), 0.);
        let mut b = numeric_clip();
        b.path = AudioPath::Imported(PathBuf::from("relative.wav"));
        p.add_audio(b, "unresolved recording".into(), 0.);
        let before = serde_json::to_string(&p).unwrap();
        let missing = resolve_missing_audio(&game, &p.tracks);
        assert_eq!(missing.len(), 2);
        assert_eq!(missing[0].track_index, id);
        assert_eq!(missing[0].uid, p.tracks[id].rig.uid);
        assert_eq!(missing[0].name, "missing voice");
        assert_eq!(
            missing[0].expected_path,
            game.0.join("sounds/VOICES/missing.wav")
        );
        assert_eq!(missing[1].expected_path, PathBuf::from("relative.wav"));
        assert_eq!(serde_json::to_string(&p).unwrap(), before);
    }
    #[test]
    fn relink_preserves_authored_controls_and_reports_short_source() {
        let mut clip = numeric_clip();
        clip.path = AudioPath::Game("sounds/VOICES/missing.wav".into());
        clip.gain = 0.35;
        clip.set_pan(-0.4);
        clip.fade_in = 0.2;
        clip.fade_out = 0.3;
        assert!(clip.set_spatial([2., 3., 5.], 1., 100.));
        clip.source_in = 100000.0;
        let before = clip.clone();
        assert!(clip.relink_external(Path::new("relative.wav")).is_err());
        assert_eq!(clip, before);
        let Ok(game) = GameRoot::detect() else {
            return;
        };
        let path = game.0.join("sounds/AMB/AIRPLANE.WAV");
        if !path.is_file() {
            return;
        }
        let report = clip.relink_external(&path).unwrap();
        assert!(matches!(clip.path, AudioPath::Imported(_)));
        assert_eq!(clip.duration, report.new_duration);
        assert_eq!(report.old_source_in, before.source_in);
        assert!(report.source_in_clamped());
        assert!(clip.source_in < clip.duration && clip.source_in >= 0.0);
        assert_eq!(
            (
                clip.gain,
                clip.pan,
                clip.fade_in,
                clip.fade_out,
                clip.spatial
            ),
            (
                before.gain,
                before.pan,
                before.fade_in,
                before.fade_out,
                before.spatial
            )
        );
        assert_eq!(clip.bus, AudioBus::Voice);
        assert_eq!(report.preserved_auto_bus, Some(AudioBus::Voice));
        clip.source_in = 0.0;
        let report = clip.relink_external(&path).unwrap();
        assert!(!report.source_in_clamped());
        assert_eq!(clip.source_in, 0.0);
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

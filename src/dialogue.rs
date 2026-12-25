use crate::{
    asset::GameRoot,
    audio::{dialogue_pcm, AudioTrack},
    rig::{BoneChannel, BoneEdit, BoneKey, Rig},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

const MAX_SRT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_CUES: usize = 50_000;
const MAX_TIMELINE: f32 = 3600.0;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubtitleCue {
    pub start: f32,
    pub end: f32,
    #[serde(default)]
    pub speaker: String,
    pub text: String,
}
impl SubtitleCue {
    pub fn valid(&self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && self.start >= 0.0
            && self.end > self.start
            && self.end <= MAX_TIMELINE
            && !self.text.trim().is_empty()
            && !self.text.contains('\0')
            && !self.speaker.contains(['\n', '\r', '\0', '[', ']'])
    }
    pub fn display_text(&self) -> String {
        if self.speaker.is_empty() {
            self.text.clone()
        } else {
            format!("{}: {}", self.speaker, self.text)
        }
    }
}

/// A separately editable set of cues. Times are scene seconds rather than source seconds.
/// Existing projects can deserialize an omitted track using Default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubtitleTrack {
    #[serde(default)]
    pub cues: Vec<SubtitleCue>,
}
impl SubtitleTrack {
    pub fn add(&mut self, cue: SubtitleCue) -> io::Result<()> {
        if !cue.valid() || self.cues.len() >= MAX_CUES {
            return Err(invalid("Invalid or excessive subtitle cue"));
        }
        let at = self.cues.partition_point(|c| c.start <= cue.start);
        self.cues.insert(at, cue);
        Ok(())
    }

    /// Overlapping cues are allowed for simultaneous speakers. End is exclusive.
    pub fn active(&self, t: f32) -> Vec<&SubtitleCue> {
        if !t.is_finite() {
            return vec![];
        }
        self.cues
            .iter()
            .filter(|c| c.valid() && c.start <= t && t < c.end)
            .collect()
    }

    pub fn read_srt(path: &Path) -> io::Result<Self> {
        let f = File::open(path)?;
        if f.metadata()?.len() > MAX_SRT_BYTES {
            return Err(invalid("Subtitle file exceeds 4 MiB"));
        }
        let mut bytes = vec![];
        f.take(MAX_SRT_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SRT_BYTES {
            return Err(invalid("Subtitle file exceeds 4 MiB"));
        }
        let text = decode_srt(&bytes)?;
        Self::parse_srt(&text)
    }

    pub fn write_srt(&self, path: &Path) -> io::Result<()> {
        let text = self.to_srt()?;
        let mut f = File::create(path)?;
        f.write_all(text.as_bytes())
    }

    pub fn parse_srt(text: &str) -> io::Result<Self> {
        if text.len() as u64 > MAX_SRT_BYTES || text.contains('\0') {
            return Err(invalid("Invalid or excessive SRT text"));
        }
        let normalized = text
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut result = Self::default();
        let mut lines = normalized.lines().peekable();
        while let Some(line) = lines.next() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            // Optional numeric cue index. Ignore its value but not a missing time line.
            let timing = if line.bytes().all(|b| b.is_ascii_digit()) {
                lines
                    .next()
                    .ok_or_else(|| invalid("Missing subtitle timing"))?
                    .trim()
            } else {
                line
            };
            let (left, right) = timing
                .split_once("-->")
                .ok_or_else(|| invalid("Invalid SRT timing line"))?;
            let start = parse_timestamp(left.trim())?;
            // SRT may append positioning metadata; timestamps are still the first token.
            let end = parse_timestamp(
                right
                    .split_whitespace()
                    .next()
                    .ok_or_else(|| invalid("Missing end time"))?,
            )?;
            let mut body = Vec::new();
            while lines.peek().is_some_and(|s| !s.trim().is_empty()) {
                body.push(lines.next().unwrap().trim_end());
            }
            let mut content = body.join("\n");
            let mut speaker = String::new();
            // The explicit [Speaker] convention is reversible and does not mistake
            // punctuation inside ordinary dialogue for a character name.
            if let Some((name, remainder)) =
                content.strip_prefix('[').and_then(|s| s.split_once(']'))
            {
                if !name.trim().is_empty()
                    && !name.contains(['\n', '\r', '['])
                    && remainder.starts_with(' ')
                {
                    speaker = name.trim().to_owned();
                    content = remainder.trim_start().to_owned();
                }
            }
            if result.cues.len() >= MAX_CUES {
                return Err(invalid("Too many subtitle cues"));
            }
            let cue = SubtitleCue {
                start,
                end,
                speaker,
                text: content,
            };
            if !cue.valid() {
                return Err(invalid(format!(
                    "Invalid subtitle cue {}",
                    result.cues.len() + 1
                )));
            }
            result.cues.push(cue);
        }
        result.cues.sort_by(|a, b| a.start.total_cmp(&b.start));
        Ok(result)
    }

    pub fn to_srt(&self) -> io::Result<String> {
        if self.cues.len() > MAX_CUES || !self.cues.iter().all(SubtitleCue::valid) {
            return Err(invalid("Invalid or excessive subtitle track"));
        }
        let mut ordered: Vec<_> = self.cues.iter().collect();
        ordered.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut out = String::new();
        for (i, c) in ordered.into_iter().enumerate() {
            let start = (c.start as f64 * 1000.0).round() as u64;
            let end = (c.end as f64 * 1000.0).round() as u64;
            if end <= start {
                return Err(invalid("Subtitle cue shorter than SRT resolution"));
            }
            // Blank lines are block delimiters in SRT, not text.
            let body = c.text.replace("\r\n", "\n").replace('\r', "\n");
            if body.lines().any(|l| l.trim().is_empty()) {
                return Err(invalid("Subtitle text contains an empty line"));
            }
            let body = if c.speaker.is_empty() {
                body.trim_end().to_owned()
            } else {
                format!("[{}] {}", c.speaker, body.trim())
            };
            out.push_str(&format!(
                "{}\r\n{} --> {}\r\n{}\r\n\r\n",
                i + 1,
                format_timestamp(start),
                format_timestamp(end),
                body.replace('\n', "\r\n")
            ));
            if out.len() as u64 > MAX_SRT_BYTES {
                return Err(invalid("Subtitle track exceeds 4 MiB"));
            }
        }
        Ok(out)
    }

    /// Produce a timed, editable draft from a human-provided transcript. This is
    /// allocation by word/character count, not ASR and not phoneme alignment.
    /// Each nonempty line is a separate cue.
    pub fn from_transcript(text: &str, start: f32, end: f32, speaker: &str) -> io::Result<Self> {
        if !start.is_finite()
            || !end.is_finite()
            || start < 0.0
            || end <= start
            || end > MAX_TIMELINE
            || text.len() as u64 > MAX_SRT_BYTES
        {
            return Err(invalid("Invalid transcript range"));
        }
        let lines: Vec<_> = text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if lines.is_empty() || lines.len() > MAX_CUES {
            return Err(invalid("Transcript must contain cue text"));
        }
        let span = end - start;
        if span < 0.05 * lines.len() as f32 {
            return Err(invalid("Transcript range is too short"));
        }
        let weights: Vec<f64> = lines
            .iter()
            .map(|l| l.chars().filter(|c| !c.is_whitespace()).count().max(1) as f64)
            .collect();
        let total: f64 = weights.iter().sum();
        let floor = 0.05f64;
        let remainder = (span as f64 - floor * lines.len() as f64).max(0.0);
        let mut elapsed = 0.0f64;
        let mut cues = Vec::with_capacity(lines.len());
        for (i, (text, weight)) in lines.iter().zip(weights).enumerate() {
            let t0 = (start as f64 + elapsed) as f32;
            elapsed += floor + remainder * weight / total;
            let t1 = if i + 1 == lines.len() {
                end
            } else {
                (start as f64 + elapsed) as f32
            };
            let cue = SubtitleCue {
                start: t0,
                end: t1,
                speaker: speaker.to_owned(),
                text: (*text).to_owned(),
            };
            if !cue.valid() {
                return Err(invalid("Invalid transcript cue"));
            }
            cues.push(cue);
        }
        Ok(Self { cues })
    }
}

fn decode_srt(bytes: &[u8]) -> io::Result<String> {
    if let Some(data) = bytes
        .strip_prefix(&[0xFF, 0xFE])
        .or_else(|| bytes.strip_prefix(&[0xFE, 0xFF]))
    {
        if data.len() % 2 != 0 {
            return Err(invalid("Invalid UTF-16 SRT"));
        }
        let little = bytes[0] == 0xFF;
        let units: Vec<_> = data
            .chunks_exact(2)
            .map(|p| {
                if little {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect();
        return String::from_utf16(&units).map_err(|_| invalid("Invalid UTF-16 SRT"));
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return Ok(utf8.to_owned());
    }
    let (decoded, _, malformed) = encoding_rs::WINDOWS_1251.decode(bytes);
    if malformed {
        return Err(invalid("Invalid SRT encoding"));
    }
    Ok(decoded.into_owned())
}

fn parse_timestamp(value: &str) -> io::Result<f32> {
    let bad_time = || invalid(format!("Invalid SRT timestamp: {value}"));
    let (hms, fraction) = value.split_once([',', '.']).ok_or_else(bad_time)?;
    let parts: Vec<_> = hms.split(':').collect();
    if parts.len() != 3 || fraction.len() != 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad_time());
    }
    let parse = |s: &str| s.parse::<u64>().map_err(|_| bad_time());
    if parts
        .iter()
        .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(bad_time());
    }
    let (h, m, s, ms) = (
        parse(parts[0])?,
        parse(parts[1])?,
        parse(parts[2])?,
        parse(fraction)?,
    );
    if h > 1 || m > 59 || s > 59 {
        return Err(bad_time());
    }
    let total = h * 3600_000 + m * 60_000 + s * 1000 + ms;
    if total > (MAX_TIMELINE * 1000.) as u64 {
        return Err(bad_time());
    }
    Ok(total as f32 * 0.001)
}

fn format_timestamp(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MouthFrame {
    /// Absolute scene seconds.
    pub t: f32,
    /// Normalized jaw opening, 0 (closed) through 1.
    pub openness: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MouthEnvelope {
    pub start: f32,
    pub end: f32,
    pub keys: Vec<MouthFrame>,
}
impl MouthEnvelope {
    pub fn valid(&self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && self.start >= 0.0
            && self.end > self.start
            && self.end <= MAX_TIMELINE
            && (2..=216_002).contains(&self.keys.len())
            && self
                .keys
                .first()
                .is_some_and(|k| k.t == self.start && k.openness == 0.0)
            && self
                .keys
                .last()
                .is_some_and(|k| k.t == self.end && k.openness == 0.0)
            && self.keys.iter().all(|k| {
                k.t.is_finite() && k.openness.is_finite() && (0.0..=1.0).contains(&k.openness)
            })
            && self.keys.windows(2).all(|p| p[0].t < p[1].t)
    }
    pub fn sample(&self, t: f32) -> f32 {
        if !t.is_finite() || t <= self.start || t >= self.end || self.keys.len() < 2 {
            return 0.0;
        }
        let j = self.keys.partition_point(|k| k.t <= t);
        if j == 0 || j == self.keys.len() {
            return 0.0;
        }
        let (a, b) = (self.keys[j - 1], self.keys[j]);
        let u = ((t - a.t) / (b.t - a.t)).clamp(0.0, 1.0);
        (a.openness + (b.openness - a.openness) * u).clamp(0.0, 1.0)
    }
}

/// Real decoded local/game clip analysis. Only the audible trimmed span is sampled.
/// This is deterministic amplitude-driven mouth motion, not phonetic visemes.
pub fn analyze_audio(game: &GameRoot, track: &AudioTrack, fps: f32) -> io::Result<MouthEnvelope> {
    if !track.valid() {
        return Err(invalid("Invalid dialogue audio clip"));
    }
    let (rate, channels, pcm) = dialogue_pcm(game, &track.clip)?;
    analyze_pcm(
        &pcm,
        rate,
        channels,
        track.clip.source_in,
        track.start,
        track
            .end
            .min(track.start + (track.clip.duration - track.clip.source_in).max(0.0)),
        fps,
    )
}

/// Testable analysis of existing interleaved PCM. The window is centered on each
/// scene sample, constrained by trims. Stereo energy is averaged, not canceled.
pub fn analyze_pcm(
    samples: &[i16],
    rate: u32,
    channels: usize,
    source_in: f32,
    start: f32,
    end: f32,
    fps: f32,
) -> io::Result<MouthEnvelope> {
    if rate == 0
        || rate > 384_000
        || !(1..=16).contains(&channels)
        || samples.is_empty()
        || samples.len() % channels != 0
        || !source_in.is_finite()
        || source_in < 0.0
        || !start.is_finite()
        || !end.is_finite()
        || start < 0.0
        || end <= start
        || end > MAX_TIMELINE
        || !fps.is_finite()
        || !(10.0..=60.0).contains(&fps)
    {
        return Err(invalid("Invalid dialogue PCM/range"));
    }
    let frames = samples.len() / channels;
    let rate = rate as f64;
    let available = frames as f64 / rate - source_in as f64;
    let span = (end - start).min(available.max(0.0) as f32);
    let end = start + span;
    if !end.is_finite() || end <= start {
        return Err(invalid("Dialogue range is outside source"));
    }
    let frame_lo = ((source_in as f64 * rate).ceil() as usize).min(frames);
    let frame_hi = (((source_in as f64 + span as f64) * rate).ceil() as usize).min(frames);
    let step = 1.0 / fps;
    let count = (span * fps).ceil() as usize;
    let radius = (0.020 * rate).round().max(1.0) as usize;
    let mut measurements = Vec::with_capacity(count + 1);
    // Closed boundaries prevent a clip from leaving the mouth stuck open.
    for i in 1..count {
        let t = (i as f32 * step).min(span);
        if start + t >= end {
            break;
        }
        let center = (((source_in as f64 + t as f64) * rate).round() as usize).min(frames);
        let lo = center.saturating_sub(radius).max(frame_lo);
        let hi = center.saturating_add(radius).min(frame_hi);
        let rms = if hi > lo {
            let sum: f64 = samples[lo * channels..hi * channels]
                .iter()
                .map(|s| {
                    let v = *s as f64 / 32768.0;
                    v * v
                })
                .sum();
            (sum / ((hi - lo) * channels) as f64).sqrt() as f32
        } else {
            0.0
        };
        measurements.push((start + t, rms));
    }
    let mut levels: Vec<_> = measurements.iter().map(|(_, v)| *v).collect();
    levels.sort_by(f32::total_cmp);
    let percentile = |p: f32| -> f32 {
        levels
            .get(((levels.len().saturating_sub(1)) as f32 * p).round() as usize)
            .copied()
            .unwrap_or(0.0)
    };
    // A fixed minimum gate avoids amplifying digital silence/noise. The relative
    // floor is bounded so continuous dialogue still yields a useful motion.
    let peak = percentile(0.95).max(0.020);
    let floor = (percentile(0.15) * 1.25).min(peak * 0.22).max(0.004);
    let mut openness = 0.0f32;
    let mut keys = Vec::with_capacity(measurements.len() + 2);
    keys.push(MouthFrame {
        t: start,
        openness: 0.0,
    });
    for (t, rms) in measurements {
        let target = ((rms - floor) / (peak - floor).max(0.001))
            .clamp(0.0, 1.0)
            .sqrt();
        let tau = if target > openness { 0.025 } else { 0.065 };
        openness += (target - openness) * (1.0 - (-step / tau).exp());
        if openness < 0.002 {
            openness = 0.0;
        }
        if keys.last().is_some_and(|k| k.t < t) {
            keys.push(MouthFrame { t, openness });
        }
    }
    keys.push(MouthFrame {
        t: end,
        openness: 0.0,
    });
    let result = MouthEnvelope { start, end, keys };
    if !result.valid() {
        return Err(invalid("Invalid generated mouth envelope"));
    }
    Ok(result)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MouthBinding {
    pub bone: usize,
    pub name: String,
    /// Local named bone axis index (0/1/2 for X/Y/Z). Must be user-calibrated.
    pub axis: u8,
    /// Signed opening angle in degrees; the exact RF2 axes differ by skeleton.
    pub degrees: f32,
    /// Optional local translation at full opening (scene metres).
    #[serde(default)]
    pub translation: [f32; 3],
}
impl MouthBinding {
    pub fn new(bone: usize, name: String, axis: u8, degrees: f32) -> Self {
        Self {
            bone,
            name,
            axis,
            degrees,
            translation: [0.0; 3],
        }
    }
    pub fn valid(&self, info: &[(String, Option<usize>)]) -> bool {
        self.axis < 3
            && self.degrees.is_finite()
            && self.degrees.abs() <= 45.0
            && self
                .translation
                .iter()
                .all(|x| x.is_finite() && x.abs() <= 0.1)
            && info
                .get(self.bone)
                .is_some_and(|(n, p)| n == &self.name && p.is_some() && mouth_rank(n).is_some())
            && (self.degrees.abs() > 0.001 || self.translation.iter().any(|v| v.abs() > 0.00001))
    }
}
fn mouth_rank(name: &str) -> Option<u8> {
    let n = name.to_ascii_lowercase();
    let tokens: Vec<_> = n
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect();
    if tokens.iter().any(|t| matches!(*t, "jaw" | "mandible")) || n.ends_with("lowerjaw") {
        Some(0)
    } else if tokens.iter().any(|t| *t == "mouth") || n.ends_with("mouth") {
        Some(1)
    } else {
        None
    }
}

/// Native RF2s very often duplicate the GR_08_MOUTH group name across all facial
/// control bones. Keep the concrete bone index and real subtree skin influence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MouthCandidate {
    pub bone: usize,
    pub name: String,
    pub influenced_vertices: usize,
    pub mouth_descendants: usize,
}

pub fn mouth_candidates(
    info: &[(String, Option<usize>)],
    influence: &[usize],
) -> Vec<MouthCandidate> {
    if info.len() != influence.len() {
        return Vec::new();
    }
    let mut ranked = Vec::new();
    for (i, (name, parent)) in info.iter().enumerate() {
        let Some(rank) = mouth_rank(name) else {
            continue;
        };
        let Some(p) = parent.filter(|p| *p < i) else {
            continue;
        };
        if influence[i] == 0 {
            continue;
        }
        let nested = mouth_rank(&info[p].0).is_some();
        let mut subtree = vec![false; info.len()];
        subtree[i] = true;
        let mut children = 0usize;
        for j in i + 1..info.len() {
            if info[j].1.is_some_and(|p| p < j && subtree[p]) {
                subtree[j] = true;
                if mouth_rank(&info[j].0).is_some() && influence[j] > 0 {
                    children += 1;
                }
            }
        }
        let candidate = MouthCandidate {
            bone: i,
            name: name.clone(),
            influenced_vertices: influence[i],
            mouth_descendants: children,
        };
        ranked.push((rank, nested, candidate));
    }
    ranked.sort_by(|(ar, an, a), (br, bn, b)| {
        ar.cmp(br)
            .then_with(|| an.cmp(bn))
            .then_with(|| b.influenced_vertices.cmp(&a.influenced_vertices))
            .then_with(|| b.mouth_descendants.cmp(&a.mouth_descendants))
            .then_with(|| a.bone.cmp(&b.bone))
    });
    ranked.into_iter().map(|(_, _, c)| c).collect()
}

/// Legacy metadata-only helper. For ambiguous duplicated names, do not choose a
/// random group member: pass the actual model's weighted counts to mouth_candidates.
pub fn recommend_mouth(info: &[(String, Option<usize>)]) -> Option<(usize, String)> {
    let count = vec![1usize; info.len()];
    let found = mouth_candidates(info, &count);
    let first = found.first()?;
    if let Some(second) = found.get(1) {
        let rank_a = mouth_rank(&first.name)?;
        let rank_b = mouth_rank(&second.name)?;
        let nested = |i: usize| {
            info[i]
                .1
                .is_some_and(|p| p < info.len() && mouth_rank(&info[p].0).is_some())
        };
        if rank_a == rank_b
            && nested(first.bone) == nested(second.bone)
            && first.mouth_descendants == second.mouth_descendants
        {
            return None;
        }
    }
    Some((first.bone, first.name.clone()))
}

/// A coherent additive pose extracted from an actor's original FACE_MOUSETALK
/// RF2 clip. The open pose uses only actual mouth/jaw bone transforms, relative
/// to the original neutral frame. This contains no synthesized phoneme labels.
#[derive(Clone, Debug)]
pub struct NativeFaceBone {
    pub bone: usize,
    pub name: String,
    pub full_open: BoneEdit,
}
#[derive(Clone, Debug)]
pub struct NativeFace {
    pub model_id: u32,
    pub clip_id: u16,
    pub neutral_frame: u16,
    pub open_frame: u16,
    /// Composed frame-zero native vertical deformation metric (metres, not lip gap).
    pub opening_measure: f32,
    pub bones: Vec<NativeFaceBone>,
}
impl NativeFace {
    pub fn valid(&self, info: &[(String, Option<usize>)]) -> bool {
        if self.neutral_frame == self.open_frame
            || !self.opening_measure.is_finite()
            || self.opening_measure <= 0.0
            || self.bones.is_empty()
            || self.bones.len() > 64
        {
            return false;
        }
        let mut identified = std::collections::HashSet::new();
        self.bones.iter().all(|b| {
            identified.insert(b.bone)
                && info.get(b.bone).is_some_and(|(name, parent)| {
                    *name == b.name && parent.is_some() && mouth_rank(name).is_some()
                })
                && b.full_open.valid()
                && b.full_open.rotation.iter().all(|v| v.abs() <= 120.)
                && b.full_open.translation.iter().all(|v| v.abs() <= 0.2)
        })
    }
}

/// Clip motion local to one interval; existing unrelated manual keys survive.
/// Explicit replacement permission protects authored mouth-bone keyframes.
fn merge_mouth_channel(
    existing: Option<&BoneChannel>,
    envelope: &MouthEnvelope,
    bone: usize,
    name: &str,
    full_open: BoneEdit,
    replace_existing: bool,
) -> io::Result<(BoneChannel, usize)> {
    let mut preserved = existing.cloned().unwrap_or(BoneChannel {
        bone,
        name: name.to_owned(),
        keys: vec![],
        curve: crate::rig::CurveMode::Linear,
    });
    let epsilon = 0.00001f32;
    let in_range = |t: f32| t >= envelope.start - epsilon && t <= envelope.end + epsilon;
    let at_boundary =
        |t: f32| (t - envelope.start).abs() <= epsilon || (t - envelope.end).abs() <= epsilon;
    if preserved
        .keys
        .iter()
        .any(|k| !k.t.is_finite() || !k.edit.valid())
        || preserved.keys.windows(2).any(|p| p[0].t >= p[1].t)
    {
        return Err(invalid("Invalid existing mouth bone channel"));
    }
    if !replace_existing
        && preserved
            .keys
            .iter()
            .any(|k| in_range(k.t) && !(at_boundary(k.t) && k.edit == BoneEdit::default()))
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Mouth channel overlaps this clip; explicit interval replacement is required",
        ));
    }
    // A second clip may touch a closed endpoint; regenerate exactly one key there.
    preserved.keys.retain(|k| !in_range(k.t));
    if preserved.keys.len().saturating_add(envelope.keys.len()) > 216_002 {
        return Err(invalid("Mouth channel key limit exceeded"));
    }
    // Non-overlap keeps existing authored pose as a base. Interval replacement
    // uses only surviving keys: the deleted speech is not added a second time.
    let baseline = if replace_existing {
        &preserved
    } else {
        existing.unwrap_or(&preserved)
    };
    let keys = envelope
        .keys
        .iter()
        .map(|v| {
            let mut edit = baseline.sample(v.t);
            for i in 0..3 {
                edit.rotation[i] += full_open.rotation[i] * v.openness;
                edit.translation[i] += full_open.translation[i] * v.openness;
            }
            BoneKey { t: v.t, edit }
        })
        .collect::<Vec<_>>();
    if keys.iter().any(|k| !k.edit.valid()) {
        return Err(invalid("Invalid combined mouth pose"));
    }
    let count = keys.len();
    preserved.keys.extend(keys);
    preserved.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    Ok((preserved, count))
}

/// Disjoint generated clips can share one editable bone channel rather than
/// blocking every subsequent dialogue. Fallback uses a user-calibrated bone.
pub fn apply_baked_mouth(
    rig: &mut Rig,
    envelope: &MouthEnvelope,
    binding: &MouthBinding,
    info: &[(String, Option<usize>)],
    replace_existing: bool,
) -> io::Result<usize> {
    if !envelope.valid() || !binding.valid(info) {
        return Err(invalid("Unsupported mouth bone or invalid opening motion"));
    }
    let i = rig
        .channels
        .iter()
        .position(|c| c.bone == binding.bone && c.name == binding.name);
    let mut rotation = [0.; 3];
    rotation[binding.axis as usize] = binding.degrees;
    let full_open = BoneEdit {
        rotation,
        translation: binding.translation,
    };
    let (preserved, count) = merge_mouth_channel(
        i.map(|i| &rig.channels[i]),
        envelope,
        binding.bone,
        &binding.name,
        full_open,
        replace_existing,
    )?;
    if let Some(i) = i {
        rig.channels[i] = preserved;
    } else {
        rig.channels.push(preserved);
    }
    Ok(count)
}

/// Bake original facial-only RF2 deltas. Atomic across all controlled face
/// channels: a conflict in any one leaves the complete rig unchanged.
pub fn apply_native_face(
    rig: &mut Rig,
    envelope: &MouthEnvelope,
    face: &NativeFace,
    info: &[(String, Option<usize>)],
    replace_interval: bool,
) -> io::Result<usize> {
    if !envelope.valid() || !face.valid(info) {
        return Err(invalid("Original face clip or mouth envelope unsupported"));
    }
    if envelope.keys.len().saturating_mul(face.bones.len()) > 1_000_000 {
        return Err(invalid(
            "Dialogue clip is too long to bake editable face keys",
        ));
    }
    let mut updates = Vec::with_capacity(face.bones.len());
    let mut total = 0usize;
    for b in &face.bones {
        let i = rig
            .channels
            .iter()
            .position(|c| c.bone == b.bone && c.name == b.name);
        let (channel, count) = merge_mouth_channel(
            i.map(|i| &rig.channels[i]),
            envelope,
            b.bone,
            &b.name,
            b.full_open,
            replace_interval,
        )?;
        total += count;
        updates.push((i, channel));
    }
    for (i, c) in updates {
        if let Some(i) = i {
            rig.channels[i] = c;
        } else {
            rig.channels.push(c);
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_face_bake_is_atomic_and_body_channels_unchanged() {
        let info: Vec<(String, Option<usize>)> = vec![
            ("ROOT".into(), None),
            ("GR_08_mouth".into(), Some(0)),
            ("GR_08_mouth".into(), Some(0)),
            ("HEAD".into(), Some(0)),
        ];
        let face = NativeFace {
            model_id: 1,
            clip_id: 195,
            neutral_frame: 10,
            open_frame: 19,
            opening_measure: 0.01,
            bones: vec![
                NativeFaceBone {
                    bone: 1,
                    name: info[1].0.clone(),
                    full_open: BoneEdit {
                        rotation: [5., 2., 0.],
                        translation: [0., -0.01, 0.],
                    },
                },
                NativeFaceBone {
                    bone: 2,
                    name: info[2].0.clone(),
                    full_open: BoneEdit {
                        rotation: [0., 0., 8.],
                        translation: [0.002, 0., 0.],
                    },
                },
            ],
        };
        let e = analyze_pcm(&vec![12000; 1000], 1000, 1, 0., 0., 1., 30.).unwrap();
        let mut rig = Rig::default();
        rig.key(
            2,
            &info[2].0,
            0.5,
            BoneEdit {
                rotation: [0., 10., 0.],
                translation: [0.; 3],
            },
        );
        rig.key(
            3,
            "HEAD",
            0.,
            BoneEdit {
                rotation: [2., 0., 0.],
                translation: [0.; 3],
            },
        );
        let before = serde_json::to_string(&rig).unwrap();
        assert!(apply_native_face(&mut rig, &e, &face, &info, false).is_err());
        assert_eq!(before, serde_json::to_string(&rig).unwrap());
        assert!(apply_native_face(&mut rig, &e, &face, &info, true).unwrap() > 30);
        assert!(rig.sample(1, &info[1].0, 0.5).rotation[0] > 2.);
        assert!(rig.sample(2, &info[2].0, 0.5).rotation[2] > 4.);
        assert_eq!(rig.sample(3, "HEAD", 0.5).rotation[0], 2.);
    }
    #[test]
    fn duplicate_group_names_need_actual_influence() {
        let info: Vec<(String, Option<usize>)> = vec![
            ("ROOT".into(), None),
            ("GR_01_Head".into(), Some(0)),
            ("GR_08_mouth".into(), Some(1)),
            ("GR_08_mouth".into(), Some(1)),
            ("GR_08_mouth".into(), Some(3)),
            ("GR_08_mouth".into(), Some(1)),
        ];
        let candidates = mouth_candidates(&info, &[500, 300, 17, 159, 28, 0]);
        assert_eq!(
            candidates.iter().map(|c| c.bone).collect::<Vec<_>>(),
            [3, 2, 4]
        );
        assert_eq!(recommend_mouth(&info).unwrap().0, 3);
        assert!(mouth_candidates(&info, &[1, 2]).is_empty());
        assert!(recommend_mouth(&[
            (String::from("head"), None),
            (String::from("mouth"), Some(0)),
            (String::from("mouth"), Some(0))
        ])
        .is_none());
    }
    #[test]
    fn srt_round_trip_and_overlap() {
        let s = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\n[Sol] Hello\r\nworld!\r\n\r\n2\r\n00:00:02,000 --> 00:00:03,000\r\nBye\r\n";
        let t = SubtitleTrack::parse_srt(s).unwrap();
        assert_eq!(t.active(2.0).len(), 2);
        assert_eq!(t.active(2.5).len(), 1);
        assert_eq!(t.cues[0].speaker, "Sol");
        let recovered = SubtitleTrack::parse_srt(&t.to_srt().unwrap()).unwrap();
        assert_eq!(t, recovered);
    }
    #[test]
    fn malformed_srt_and_text_draft() {
        assert!(SubtitleTrack::parse_srt("1\n00:00:61,000 --> 00:01:02,000\nInvalid").is_err());
        assert!(SubtitleTrack::parse_srt("00:00:02,000 --> 00:00:01,000\nInvalid").is_err());
        let t = SubtitleTrack::from_transcript("Hi\nMuch longer phrase", 4.0, 7.0, "Sol").unwrap();
        assert_eq!(t.cues[0].start, 4.0);
        assert_eq!(t.cues[1].end, 7.0);
        assert_eq!(t.cues[0].end, t.cues[1].start);
        assert!(t.cues[0].end < 5.0);
        let txt = t.to_srt().unwrap();
        assert!(txt.contains("[Sol] Much longer phrase"));
    }
    #[test]
    fn utf16_and_legacy_encoded_text() {
        let text =
            "1\n00:00:00,000 --> 00:00:01,000\n\u{041f}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode_srt(&bytes).unwrap(), text);
        let (encoded, _, _) = encoding_rs::WINDOWS_1251.encode(text);
        assert_eq!(decode_srt(&encoded).unwrap(), text);
    }
    #[test]
    fn envelope_respects_trim_and_silence() {
        let mut pcm = vec![0i16; 2000];
        // Numerical sample fixture: opposite-polarity stereo must retain energy.
        for pair in pcm[400..1000].chunks_exact_mut(2) {
            pair[0] = 10000;
            pair[1] = -10000;
        }
        let a = analyze_pcm(&pcm, 1000, 2, 0.1, 2.0, 2.9, 30.0).unwrap();
        let b = analyze_pcm(&pcm, 1000, 2, 0.1, 2.0, 2.9, 30.0).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.sample(2.0), 0.0);
        assert!(a.sample(2.25) > 0.75);
        assert!(a.sample(2.85) < 0.02);
        assert_eq!(a.sample(3.0), 0.0);
        let sil = analyze_pcm(&vec![0; 1000], 1000, 1, 0., 0., 1., 30.).unwrap();
        assert!(sil.keys.iter().all(|k| k.openness == 0.0));
    }
    #[test]
    fn bake_protects_manual_channel_and_unsupported_bones() {
        let info: Vec<(String, Option<usize>)> = vec![
            ("ROOT".into(), None),
            ("GR_08_mouth".into(), Some(0)),
            ("HEAD".into(), Some(0)),
        ];
        let (bone, name) = recommend_mouth(&info).unwrap();
        assert_eq!(bone, 1);
        let e = analyze_pcm(&vec![12000; 1000], 1000, 1, 0., 0., 1., 30.).unwrap();
        let b = MouthBinding::new(bone, name, 0, 20.);
        let mut rig = Rig::default();
        rig.key(
            2,
            "HEAD",
            0.,
            BoneEdit {
                rotation: [0., 0., 10.],
                translation: [0.; 3],
            },
        );
        assert!(apply_baked_mouth(&mut rig, &e, &b, &info, false).unwrap() > 2);
        assert!(rig.sample(1, "GR_08_mouth", 0.5).rotation[0] > 10.);
        assert_eq!(rig.sample(1, "GR_08_mouth", 1.0).rotation[0], 0.);
        assert!(apply_baked_mouth(&mut rig, &e, &b, &info, false).is_err());
        assert!(apply_baked_mouth(&mut rig, &e, &b, &info, true).is_ok());
        let before = rig.sample(1, "GR_08_mouth", 0.5);
        let second = analyze_pcm(&vec![12000; 1000], 1000, 1, 0., 2., 3., 30.).unwrap();
        assert!(apply_baked_mouth(&mut rig, &second, &b, &info, false).is_ok());
        assert_eq!(rig.sample(1, "GR_08_mouth", 0.5), before);
        assert!(rig.sample(1, "GR_08_mouth", 2.5).rotation[0] > 10.);
        assert_eq!(rig.sample(1, "GR_08_mouth", 1.5).rotation[0], 0.);
        let revised = MouthBinding::new(bone, "GR_08_mouth".into(), 0, 10.);
        assert!(apply_baked_mouth(&mut rig, &second, &revised, &info, true).is_ok());
        assert_eq!(rig.sample(1, "GR_08_mouth", 0.5), before);
        assert!(rig.sample(1, "GR_08_mouth", 2.5).rotation[0] < 10.1);
        assert_eq!(rig.sample(2, "HEAD", 0.).rotation[2], 10.);
        assert!(recommend_mouth(&[("HEAD".into(), Some(0))]).is_none());
    }
}

/// Cached grayscale GDI text raster composited into the movie's clean top-down BGRA
/// frame. No HWND, subtitle window, desktop capture, or modification of source assets.
#[derive(Default)]
pub struct SubtitlePainter {
    cache: Option<SubtitleRaster>,
    generation: u64,
}
pub(crate) struct SubtitleRaster {
    text: String,
    frame_size: (u32, u32),
    scale: u16,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) x: usize,
    pub(crate) y: usize,
    coverage: Vec<u8>,
    outline: Vec<u8>,
}
impl SubtitlePainter {
    pub fn paint_bgra(
        &mut self,
        frame: &mut [u8],
        width: u32,
        height: u32,
        track: &SubtitleTrack,
        t: f32,
    ) -> io::Result<bool> {
        let size = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| invalid("Subtitle frame dimensions overflow"))?;
        if width == 0 || height == 0 || width > 8192 || height > 8192 || frame.len() != size {
            return Err(invalid("Invalid BGRA subtitle frame dimensions"));
        }
        let Some((_, r)) = self.prepare(width, height, track, t, 100)? else {
            return Ok(false);
        };
        for row in 0..r.height {
            let frame_row = ((r.y + row) * width as usize + r.x) * 4;
            for x in 0..r.width {
                let i = row * r.width + x;
                let glyph = r.coverage[i] as u32;
                let outline = r.outline[i] as u32;
                if glyph == 0 && outline == 0 {
                    continue;
                }
                let pixel = &mut frame[frame_row + x * 4..frame_row + x * 4 + 4];
                // Black outline under antialiased white glyph; preserve movie alpha.
                let shade = (outline * 235 + 127) / 255;
                for c in &mut pixel[..3] {
                    let dark = (*c as u32 * (255 - shade) + 127) / 255;
                    *c = ((dark * (255 - glyph) + 255 * glyph + 127) / 255) as u8;
                }
            }
        }
        Ok(true)
    }
    /// A cue is rasterized once for each text/size/scale combination. Both the
    /// movie compositor and GPU viewport use this same compact text mask.
    pub(crate) fn prepare(&mut self, width: u32, height: u32, track: &SubtitleTrack, t: f32, scale: u16) -> io::Result<Option<(u64, &SubtitleRaster)>> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 { return Err(invalid("Invalid subtitle size")); }
        let scale = scale.clamp(60, 130);
        let current = track.active(t);
        if current.is_empty() {
            return Ok(None);
        }
        let mut text = String::new();
        // Keep the display raster bounded even for maliciously oversized imported
        // text; the full cue is still retained in the editable track and SRT.
        let mut remaining = 2048usize;
        for cue in current {
            if remaining == 0 {
                break;
            }
            if !text.is_empty() {
                text.push('\n');
            }
            let display = cue.display_text();
            for c in display.chars() {
                if remaining == 0 {
                    text.push('\u{2026}');
                    break;
                }
                text.push(c);
                remaining -= 1;
            }
        }
        if self
            .cache
            .as_ref()
            .is_none_or(|r| r.text != text || r.frame_size != (width, height) || r.scale != scale)
        {
            self.cache = Some(rasterize_text(text, width, height, scale)?);
            self.generation = self.generation.wrapping_add(1);
        }
        Ok(self.cache.as_ref().map(|r| (self.generation, r)))

    }
}
impl SubtitleRaster {
    /// Straight-alpha BGRA for the D3D9 overlay. The background stays transparent.
    pub(crate) fn texels(&self) -> crate::texture::Texels {
        let mut bgra = Vec::with_capacity(self.width * self.height * 4);
        for (&glyph, &outline) in self.coverage.iter().zip(&self.outline) {
            let g = glyph as u32;
            let shade = (outline as u32 * 235 + 127) / 255;
            let alpha = 255 - ((255 - shade) * (255 - g) + 127) / 255;
            let gray = if alpha > 0 { ((g * 255 + alpha / 2) / alpha).min(255) as u8 } else { 0 };
            bgra.extend([gray,gray,gray,alpha as u8]);
        }
        crate::texture::Texels { w:self.width as u32, h:self.height as u32, bgra }
    }

}

/// Radius-limited outline via separable max filter. Rasterization only occurs on
/// cue/dimension changes, not for each movie frame.
fn dilate(coverage: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let mut horizontal = vec![0; coverage.len()];
    let mut out = vec![0; coverage.len()];
    for y in 0..h {
        for x in 0..w {
            horizontal[y * w + x] = *coverage
                [y * w + x.saturating_sub(radius)..y * w + (x + radius + 1).min(w)]
                .iter()
                .max()
                .unwrap_or(&0);
        }
    }
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = (y.saturating_sub(radius)..(y + radius + 1).min(h))
                .map(|sy| horizontal[sy * w + x])
                .max()
                .unwrap_or(0);
        }
    }
    out
}

fn rasterize_text(text: String, frame_width: u32, frame_height: u32, scale: u16) -> io::Result<SubtitleRaster> {
    use std::{mem::zeroed, ptr::null_mut, slice};
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};
    let width_px = ((frame_width as f32 * 0.90).round() as i32).max(1);
    let font_px = ((frame_height as f32 * 0.029 * scale as f32 / 100.).round() as i32).clamp(6, 96);
    let radius = (font_px as usize / 18).clamp(1, 5);
    let pad = radius as i32 + 3;
    let top = pad;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let family: Vec<u16> = "Segoe UI".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let font = CreateFontW(
            -font_px,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            1,
            0,
            0,
            4,
            0,
            family.as_ptr(),
        );
        if font.is_null() {
            DeleteDC(dc);
            return Err(io::Error::last_os_error());
        }
        let old_font = SelectObject(dc, font as HGDIOBJ);
        if old_font.is_null() || old_font as isize == -1 {
            DeleteObject(font as HGDIOBJ);
            DeleteDC(dc);
            return Err(io::Error::last_os_error());
        }
        // All early returns inside this closure release GDI handles below.
        let raster = (|| -> io::Result<SubtitleRaster> {
            let mut measure = RECT {
                left: pad,
                top,
                right: (width_px - pad).max(pad + 1),
                bottom: 0,
            };
            let flags = DT_WORDBREAK | DT_CENTER | DT_NOPREFIX;
            if DrawTextW(dc, wide.as_ptr(), -1, &mut measure, flags | DT_CALCRECT) <= 0 {
                return Err(invalid("Failed to measure subtitle text"));
            }
            // Use at most 18% of the frame height for subtitles and keep the
            // bottom safe margin, rather than allocate unbounded text bitmaps.
            let max_h = ((frame_height as f32 * 0.18).round() as i32).max(1);
            let mh = (measure.bottom - measure.top + pad * 2)
                .max(1)
                .min(max_h)
                .min(frame_height as i32);
            let mw = width_px.min(frame_width as i32);
            let stride = mw as usize * 4;
            let len = stride * mh as usize;
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = mw;
            bmi.bmiHeader.biHeight = -mh;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            let mut data = null_mut();
            let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if bmp.is_null() || data.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp as HGDIOBJ);
                }
                return Err(io::Error::last_os_error());
            }
            let old = SelectObject(dc, bmp as HGDIOBJ);
            if old.is_null() || old as isize == -1 {
                DeleteObject(bmp as HGDIOBJ);
                return Err(io::Error::last_os_error());
            }
            // No borrow of DIB memory may survive the GDI drawing operation.
            slice::from_raw_parts_mut(data as *mut u8, len).fill(0);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00ff_ffff);
            let mut rect = RECT {
                left: pad.min(mw / 2),
                top: top.min(mh / 2),
                right: (mw - pad).max(mw / 2 + 1).min(mw),
                bottom: (mh - pad).max(mh / 2 + 1).min(mh),
            };
            let drawn = DrawTextW(dc, wide.as_ptr(), -1, &mut rect, flags | DT_END_ELLIPSIS);
            GdiFlush();
            let coverage: Vec<u8> = slice::from_raw_parts(data as *const u8, len)
                .chunks_exact(4)
                .map(|p| ((p[0] as u32 + p[1] as u32 + p[2] as u32 + 1) / 3) as u8)
                .collect();
            SelectObject(dc, old);
            DeleteObject(bmp as HGDIOBJ);
            if drawn <= 0 {
                return Err(invalid("Failed to draw subtitle text"));
            }
            let width = mw as usize;
            let height = mh as usize;
            let safe_margin = ((frame_height as f32 * 0.045).round() as usize)
                .min(frame_height as usize - height);
            let y = frame_height as usize - height - safe_margin;
            let x = (frame_width as usize - width) / 2;
            let outline = dilate(&coverage, width, height, radius);
            Ok(SubtitleRaster {
                text,
                frame_size: (frame_width, frame_height),
                scale,
                width,
                height,
                x,
                y,
                coverage,
                outline,
            })
        })();
        SelectObject(dc, old_font);
        DeleteObject(font as HGDIOBJ);
        DeleteDC(dc);
        raster
    }
}

#[cfg(test)]
mod painter_tests {
    use super::*;
    #[test]
    fn preview_overlay_stays_compact_and_caches_raster() {
        let track=SubtitleTrack::from_transcript("Длинная реплика должна оставаться компактной, даже когда окно предпросмотра имеет небольшое разрешение.",0.,2.,"").unwrap();
        let mut p=SubtitlePainter::default();
        for (w,h) in [(432,324),(640,480),(1280,720),(2560,1080),(480,200)] {
            let (g,r)=p.prepare(w,h,&track,0.2,100).unwrap().unwrap();
            assert!(r.height as f32 <= h as f32 * 0.18 + 1.);
            assert!(r.y as f32 >= h as f32 * 0.76);
            let px=r.texels();assert!(px.bgra.chunks_exact(4).any(|p|p[3]==0));
            assert!(px.bgra.chunks_exact(4).any(|p|p[3]>200));
            assert_eq!(p.prepare(w,h,&track,0.7,100).unwrap().unwrap().0,g);
            assert_ne!(p.prepare(w,h,&track,0.7,75).unwrap().unwrap().0,g);
            assert!(p.prepare(w,h,&track,2.,75).unwrap().is_none());
        }
    }
    #[test]
    fn overlay_is_deterministic_and_does_not_touch_other_frames_or_alpha() {
        let track =
            SubtitleTrack::from_transcript("Subtitle test\nsecond line", 0., 2., "Sol").unwrap();
        let mut p = SubtitlePainter::default();
        let original = vec![100u8; 640 * 360 * 4];
        let mut a = original.clone();
        let mut b = original.clone();
        assert!(p.paint_bgra(&mut a, 640, 360, &track, 0.2).unwrap());
        assert_ne!(a, original);
        assert!(a.chunks_exact(4).all(|p| p[3] == 100));
        assert!(p.paint_bgra(&mut b, 640, 360, &track, 0.2).unwrap());
        assert_eq!(a, b);
        let mut c = original.clone();
        assert!(!p.paint_bgra(&mut c, 640, 360, &track, 3.).unwrap());
        assert_eq!(c, original);
        assert!(p.paint_bgra(&mut c, 641, 360, &track, 0.2).is_err());
    }
}

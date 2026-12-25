use crate::asset::{safe_relative, Asset, GameRoot, Kind};
use encoding_rs::WINDOWS_1251;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneSpec {
    pub name: String,
    pub folder: String,
    pub config: String,
    pub first: u16,
    pub last: u16,
    pub fps: u32,
    pub tint: f32,
    pub rotate_light: bool,
    pub camera: Option<String>,
    pub events: Option<String>,
    pub actors: Vec<String>,
    pub sound: Option<String>,
    pub hidden: Vec<u32>,
}
impl SceneSpec {
    pub fn duration(&self) -> f32 {
        self.last.saturating_sub(self.first) as f32 / self.fps.max(1) as f32
    }
    pub fn asset(&self) -> Asset {
        Asset {
            kind: Kind::Cutscene,
            key: format!("cutscene:{}", self.name),
            name: format!("SCENE-{}", self.name),
            relative: Some(self.config.clone()),
            size: 0,
            clip: None,
            details: vec![
                format!("Кадры {} → {} • {} FPS", self.first, self.last, self.fps),
                format!(
                    "Длительность {:.2} с • {} актёров",
                    self.duration(),
                    self.actors.len()
                ),
                format!(
                    "Камера: {} • события: {}",
                    self.camera.is_some(),
                    self.events.is_some()
                ),
                format!(
                    "TintLighting {:.2} • RotateLighting {}",
                    self.tint, self.rotate_light
                ),
                format!("HidePid: {}", self.hidden.len()),
            ],
        }
    }
}
fn err(t: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, t)
}
fn ci(dir: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}
pub fn parse_config(s: &str) -> io::Result<(u16, u16, u32, f32, bool, Vec<u32>)> {
    let k: BTreeMap<String, String> = s
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(a, b)| (a.trim().to_ascii_lowercase(), b.trim().to_owned()))
        .collect();
    let first = k
        .get("startframe")
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| err("Нет StartFrame"))?;
    let last = k
        .get("endframe")
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| err("Нет EndFrame"))?;
    let fps = k
        .get("fps")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 1. && *v <= 240.)
        .ok_or_else(|| err("Неверный FPS"))? as u32;
    if last < first {
        return Err(err("EndFrame раньше StartFrame"));
    }
    let tint = k
        .get("tintlighting")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.);
    let rotate = k
        .get("rotatelighting")
        .is_some_and(|v| v != "0" && !v.is_empty());
    let hidden = k
        .iter()
        .filter(|(k, _)| k.starts_with("hidepid"))
        .filter_map(|(_, v)| v.parse().ok())
        .collect();
    Ok((first, last, fps, tint, rotate, hidden))
}
pub fn scan(g: &GameRoot) -> io::Result<Vec<SceneSpec>> {
    let root = g.0.join("rf2/cutscenes");
    let mut out = vec![];
    for d in fs::read_dir(&root)?.flatten() {
        if !d.file_type()?.is_dir() {
            continue;
        }
        let folder = d.file_name().to_string_lossy().into_owned();
        let Some(name) = folder
            .to_ascii_uppercase()
            .strip_prefix("SCENE-")
            .map(str::to_owned)
        else {
            continue;
        };
        let dir = d.path();
        let Some(cfg) = ci(&dir, "CUTSCENE.TXT") else {
            continue;
        };
        let config = WINDOWS_1251.decode(&fs::read(&cfg)?).0.into_owned();
        let (first, last, fps, tint, rotate_light, hidden) = parse_config(&config)?;
        let rf = |p: &Path| {
            p.strip_prefix(&g.0)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        };
        let mut camera = None;
        let mut events = None;
        let mut actors = vec![];
        for e in fs::read_dir(&dir)?.flatten() {
            if !e.file_type()?.is_file() {
                continue;
            }
            let n = e.file_name().to_string_lossy().to_ascii_uppercase();
            if !n.ends_with(".RF2") {
                continue;
            }
            let p = rf(&e.path());
            if !safe_relative(&p) {
                continue;
            }
            if n == "CAMERA.RF2" {
                camera = Some(p)
            } else if n == "EVENTS.RF2" {
                events = Some(p)
            } else {
                actors.push(p)
            }
        }
        actors.sort();
        let audio = g.0.join("sounds/cutscenes");
        let sound = ci(&audio, &format!("{name}.WAV")).map(|x| rf(&x));
        out.push(SceneSpec {
            name,
            folder: rf(&dir),
            config: rf(&cfg),
            first,
            last,
            fps,
            tint,
            rotate_light,
            camera,
            events,
            actors,
            sound,
            hidden,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config() {
        let (f, l, p, t, r, h) = parse_config(
            "StartFrame=1\nEndFrame=700\nFPS=30\nTintLighting=0.8\nRotateLighting=1\nHidePid1=134",
        )
        .unwrap();
        assert_eq!((f, l, p, r, h), (1, 700, 30, true, vec![134]));
        assert!((t - 0.8).abs() < 0.001);
    }
}

// Native in-engine scene authoring. The on-disk contract is from SDK
// TCutSceneManager::Play (verender2 0x69032620) and RF2-format.md. No game
// executable, engine hooking, mission changes, or generated game assets.
use crate::{asset::Cell, project::CameraKey};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SceneAnchor {
    pub smid: u16,
    /// Target native cell origin in editor's fixed scene coordinate frame, m.
    pub offset: [f32; 3],
    /// Original WORLD.MAP quarter-turn about Y.
    pub rotation: u8,
}
impl SceneAnchor {
    pub fn for_cell(cell: &Cell, scene_center: &Cell) -> Self {
        Self {
            smid: cell.smid,
            offset: crate::world::place_cell([0.; 3], cell, scene_center),
            rotation: cell.rotation % 4,
        }
    }
    fn rotate(&self, p: [f32; 3], inverse: bool) -> [f32; 3] {
        let angle = (self.rotation % 4) as f32 * std::f32::consts::FRAC_PI_2;
        let (sin, cos) = if inverse { -angle } else { angle }.sin_cos();
        [p[0] * cos + p[2] * sin, p[1], -p[0] * sin + p[2] * cos]
    }
    /// RF2 camera keys contain original local centimetres, no X reflection.
    pub fn to_editor(&self, mut key: CameraKey) -> CameraKey {
        let p = self.rotate(key.position.map(|x| x / 100.), false);
        key.position = std::array::from_fn(|i| p[i] + self.offset[i]);
        key.forward = self.rotate(key.forward, false);
        key.up = key.up.map(|p| self.rotate(p, false));
        key
    }
    /// Editor-scene metres to the target original cell, centimetres.
    pub fn native_point(&self, p: [f32; 3]) -> [f32; 3] {
        self.rotate(std::array::from_fn(|i| p[i] - self.offset[i]), true)
            .map(|x| x * 100.)
    }
    pub fn native_direction(&self, p: [f32; 3]) -> [f32; 3] {
        self.rotate(p, true)
    }
    /// Convert editor scene-relative metres to the target native cell (cm).
    pub fn to_native(&self, mut key: CameraKey) -> CameraKey {
        let p = std::array::from_fn(|i| key.position[i] - self.offset[i]);
        key.position = self.rotate(p, true).map(|x| x * 100.);
        key.forward = self.rotate(key.forward, true);
        key.up = key.up.map(|p| self.rotate(p, true));
        key
    }
}

/// Import original camera with its true native placement, unlike free-camera
/// path insertion which intentionally anchors the first key at the working eye.
pub fn import_native_camera(
    g: &GameRoot,
    spec: &SceneSpec,
    anchor: SceneAnchor,
) -> io::Result<Vec<CameraKey>> {
    let relative = spec
        .camera
        .as_deref()
        .ok_or_else(|| err("Scene has no CAMERA.RF2"))?;
    if !safe_relative(relative) {
        return Err(err("Invalid camera path"));
    }
    let bytes = fs::read(g.0.join(relative))?;
    let end = rf2_frames(&bytes)?.saturating_sub(1);
    // Native TRF2Model pose (verender2 0x6904255b..0x690425ad) clamps
    // requested frame to header frame_count-1. SDK scenes 1B-1 and 14-2
    // intentionally have CUTSCENE.TXT EndFrame beyond this camera tape.
    let mut keys =
        crate::rf2::camera_keys(&bytes, spec.first.min(end), spec.last.min(end), spec.fps)?;
    for (i, key) in keys.iter_mut().enumerate() {
        key.t = i as f32 / spec.fps as f32;
    }
    let count = (spec.last - spec.first) as usize + 1;
    while keys.len() < count {
        let mut key = keys
            .last()
            .ok_or_else(|| err("Empty camera samples"))?
            .clone();
        key.t = keys.len() as f32 / spec.fps as f32;
        keys.push(key);
    }
    Ok(keys.into_iter().map(|k| anchor.to_editor(k)).collect())
}

// RF2 skeleton writer: preserve the installed game's full template mesh,
// materials, binds, LODs, movement and collision data. Replace only selected
// original tracks, and rebase section offsets. This avoids inventing an
// unverified empty RF2 mesh format. Track packing matches the documented
// rf2_write.py (A 19-bit table, B frame indices, <=4095 keys per track).
const RF2_HEADER: usize = 0x5a;
const MAX_TRACK_KEYS: usize = 4095;
fn get_u16(b: &[u8], p: usize) -> io::Result<u16> {
    b.get(p..p.saturating_add(2))
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| err("RF2 truncated u16"))
}
fn get_u32(b: &[u8], p: usize) -> io::Result<u32> {
    b.get(p..p.saturating_add(4))
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| err("RF2 truncated u32"))
}
fn rf2_frames(b: &[u8]) -> io::Result<u16> {
    if b.len() < RF2_HEADER || !matches!(get_u16(b, 0)?, 0x4568 | 0x4569) || !matches!(b[2], 5 | 6)
    {
        return Err(err("RF2 template version"));
    }
    let frames = get_u16(b, 4)?;
    if frames == 0 {
        return Err(err("RF2 template has no frames"));
    }
    Ok(frames)
}

pub(crate) fn encode_position(position: [f64; 3]) -> io::Result<[u8; 6]> {
    let mut out = [0; 6];
    for (i, v) in position.into_iter().enumerate() {
        let rounded = (v.abs() * 1000.).round();
        if !v.is_finite() || rounded > u32::MAX as f64 {
            return Err(err("RF2 position cannot be encoded"));
        }
        let m = rounded as u32;
        let u = if m < 2 {
            0
        } else {
            let e = 31 - m.leading_zeros();
            let rest = m - (1u32 << e);
            let mant = if e <= 10 {
                rest << (10 - e)
            } else {
                rest >> (e - 10)
            };
            ((if v < 0. { 0x8000 } else { 0 }) | (e << 10) | (mant & 0x3ff)) as u16
        };
        out[2 * i..2 * i + 2].copy_from_slice(&u.to_le_bytes());
    }
    Ok(out)
}
pub(crate) fn encode_quaternion(mut q: [f64; 4]) -> io::Result<[u8; 6]> {
    let length = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !length.is_finite() || length < 1e-8 {
        return Err(err("RF2 invalid quaternion"));
    }
    let sign = if q[3] < 0. { -1. } else { 1. };
    for v in &mut q {
        *v *= sign / length;
    }
    let mut out = [0; 6];
    for i in 0..3 {
        let v = (q[i] * 32767.).round().clamp(-32767., 32767.) as i16;
        out[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
    }
    Ok(out)
}
fn write_bits(out: &mut Vec<u8>, values: &[u32], width: u8) -> io::Result<()> {
    if values.len() > u16::MAX as usize || width == 0 || width > 31 {
        return Err(err("RF2 bit array size"));
    }
    let width_usize = width as usize;
    let mut words = vec![0u32; (values.len() * width_usize + 31) / 32];
    for (i, &v) in values.iter().enumerate() {
        if v >= (1u32 << width) {
            return Err(err("RF2 bit array overflow"));
        }
        let bit = i * width_usize;
        let (word, shift) = (bit / 32, bit % 32);
        words[word] |= v << shift;
        if shift + width_usize > 32 {
            words[word + 1] |= v >> (32 - shift);
        }
    }
    out.extend_from_slice(&(values.len() as u16).to_le_bytes());
    out.push(width);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    Ok(())
}
pub(crate) fn pack_track(frames: u16, key_frames: &[u16], keys: &[[u8; 6]]) -> io::Result<Vec<u8>> {
    if frames == 0
        || key_frames.is_empty()
        || key_frames.len() > MAX_TRACK_KEYS
        || key_frames.len() != keys.len()
        || key_frames.first() != Some(&0)
        || key_frames.last() != Some(&(frames - 1))
        || key_frames.windows(2).any(|p| p[0] >= p[1])
    {
        return Err(err("RF2 invalid track frame range or key count"));
    }
    let mut a = Vec::new();
    let mut idx = 0usize;
    for base in (0..frames as usize).step_by(8) {
        while idx + 1 < key_frames.len() && key_frames[idx + 1] as usize <= base {
            idx += 1;
        }
        let mut mask = 0u32;
        for j in 1..8 {
            if key_frames.binary_search(&((base + j) as u16)).is_ok() {
                mask |= 1 << (j - 1);
            }
        }
        a.push(idx as u32 | mask << 12);
    }
    let mut out = (keys.len() as u32).to_le_bytes().to_vec();
    for k in keys {
        out.extend_from_slice(k);
    }
    write_bits(&mut out, &a, 19)?;
    let b = key_frames
        .iter()
        .copied()
        .map(u32::from)
        .collect::<Vec<_>>();
    let width = (16 - (frames - 1).leading_zeros()).max(1) as u8;
    write_bits(&mut out, &b, width)?;
    out.extend_from_slice(&frames.to_le_bytes());
    Ok(out)
}

#[derive(Debug)]
struct BoneRecord {
    name: String,
    parent: u8,
    header: usize,
    tail: usize,
}
struct SkeletonLayout {
    frames: u16,
    start: usize,
    end: usize,
    matrix_start: usize,
    bones: Vec<BoneRecord>,
}
fn skeleton_layout(data: &[u8]) -> io::Result<SkeletonLayout> {
    let frames = rf2_frames(data)?;
    let start = get_u32(data, 10)? as usize;
    let end = get_u32(data, 14)? as usize;
    if start < RF2_HEADER || end > data.len() || start >= end {
        return Err(err("RF2 template skeleton section"));
    }
    let count = data[start] as usize;
    if count == 0 || count > 200 {
        return Err(err("RF2 template bone count"));
    }
    let mut p = start + 1;
    let mut bones = Vec::with_capacity(count);
    for i in 0..count {
        let h = data
            .get(p..p.checked_add(27).ok_or_else(|| err("RF2 bone overflow"))?)
            .filter(|_| p + 27 <= end)
            .ok_or_else(|| err("RF2 bone header"))?;
        let name =
            String::from_utf8_lossy(&h[..20.min(h.iter().position(|b| *b == 0).unwrap_or(20))])
                .to_string();
        let parent = h[20];
        if parent != 255 && parent as usize >= i {
            return Err(err("RF2 invalid parent bone"));
        }
        let tail = p
            .checked_add(27)
            .and_then(|v| v.checked_add(get_u32(h, 23).ok()? as usize))
            .filter(|n| *n <= end)
            .ok_or_else(|| err("RF2 bone animation size"))?;
        bones.push(BoneRecord {
            name,
            parent,
            header: p,
            tail,
        });
        p = tail;
    }
    if p.checked_add(count * 134).is_none_or(|n| n > end) {
        return Err(err("RF2 matrices and LODs truncated"));
    }
    Ok(SkeletonLayout {
        frames,
        start,
        end,
        matrix_start: p,
        bones,
    })
}
pub(crate) fn replace_skeleton_tracks(
    template: &[u8],
    replacements: &BTreeMap<usize, Vec<u8>>,
) -> io::Result<Vec<u8>> {
    let s = skeleton_layout(template)?;
    if replacements.keys().any(|i| *i >= s.bones.len()) {
        return Err(err("RF2 replacement bone out of range"));
    }
    let mut out = template[..s.start + 1].to_vec();
    for (i, b) in s.bones.iter().enumerate() {
        if let Some(track) = replacements.get(&i) {
            if track.is_empty() || track.len() > u32::MAX as usize {
                return Err(err("RF2 replacement track size"));
            }
            out.extend_from_slice(&template[b.header..b.header + 23]);
            out.extend_from_slice(&(track.len() as u32).to_le_bytes());
            out.extend_from_slice(track);
        } else {
            out.extend_from_slice(&template[b.header..b.tail]);
        }
    }
    out.extend_from_slice(&template[s.matrix_start..s.end]);
    let delta = out.len() as i64 - s.end as i64;
    out.extend_from_slice(&template[s.end..]);
    for p in (6..=30).step_by(4) {
        let old = get_u32(template, p)? as usize;
        if old > template.len() {
            return Err(err("RF2 section offset beyond template"));
        }
        if old >= s.end {
            let new = u32::try_from(old as i64 + delta)
                .map_err(|_| err("RF2 new section offset overflow"))?;
            out[p..p + 4].copy_from_slice(&new.to_le_bytes());
        } else if old > s.start {
            return Err(err("RF2 overlapping template sections"));
        }
    }
    Ok(out)
}

type NativeMatrix = [[f64; 4]; 4];
fn read_bind(data: &[u8], s: &SkeletonLayout, i: usize) -> io::Result<NativeMatrix> {
    let mut m = [[0.; 4]; 4];
    for (r, row) in m.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = f32::from_bits(get_u32(
                data,
                s.matrix_start + i * 128 + 64 + (r * 4 + c) * 4,
            )?) as f64;
        }
    }
    if m.iter().flatten().any(|x| !x.is_finite()) {
        return Err(err("RF2 nonfinite bind matrix"));
    }
    Ok(m)
}
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit3(a: [f64; 3]) -> io::Result<[f64; 3]> {
    let n = dot3(a, a).sqrt();
    if !n.is_finite() || n < 1e-8 {
        Err(err("Degenerate camera orientation"))
    } else {
        Ok(a.map(|v| v / n))
    }
}
fn invert_rigid(m: NativeMatrix) -> io::Result<NativeMatrix> {
    let rows: [[f64; 3]; 3] = std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]]);
    for i in 0..3 {
        for j in 0..3 {
            if (dot3(rows[i], rows[j]) - if i == j { 1. } else { 0. }).abs() > 0.001 {
                return Err(err("Camera template bind is not rigid"));
            }
        }
    }
    if dot3(cross3(rows[0], rows[1]), rows[2]) < 0.999 {
        return Err(err("Reflected camera bind"));
    }
    let mut o = [[0.; 4]; 4];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = m[j][i];
        }
    }
    for j in 0..3 {
        o[3][j] = -(0..3).map(|i| m[3][i] * o[i][j]).sum::<f64>();
    }
    o[3][3] = 1.;
    Ok(o)
}
fn mul_matrix(a: NativeMatrix, b: NativeMatrix) -> NativeMatrix {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}
fn matrix_quat(m: NativeMatrix) -> [f64; 4] {
    let tr = m[0][0] + m[1][1] + m[2][2];
    if tr > 0. {
        let s = (tr + 1.).sqrt() * 2.;
        [
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
            s / 4.,
        ]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1. + m[0][0] - m[1][1] - m[2][2]).max(0.).sqrt() * 2.;
        [
            s / 4.,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[2][1] - m[1][2]) / s,
        ]
    } else if m[1][1] > m[2][2] {
        let s = (1. + m[1][1] - m[0][0] - m[2][2]).max(0.).sqrt() * 2.;
        [
            (m[0][1] + m[1][0]) / s,
            s / 4.,
            (m[1][2] + m[2][1]) / s,
            (m[0][2] - m[2][0]) / s,
        ]
    } else {
        let s = (1. + m[2][2] - m[0][0] - m[1][1]).max(0.).sqrt() * 2.;
        [
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            s / 4.,
            (m[1][0] - m[0][1]) / s,
        ]
    }
}
fn camera_matrix(k: &CameraKey) -> io::Result<NativeMatrix> {
    if k.position.iter().any(|v| !v.is_finite()) {
        return Err(err("Nonfinite camera position"));
    }
    let z = unit3(k.forward.map(f64::from))?;
    let up = k.up.unwrap_or([0., 1., 0.]).map(f64::from);
    let up = unit3(std::array::from_fn(|i| up[i] - dot3(up, z) * z[i]))?;
    let y = up.map(|x| -x);
    let x = unit3(cross3(y, z))?;
    Ok([
        [x[0], x[1], x[2], 0.],
        [y[0], y[1], y[2], 0.],
        [z[0], z[1], z[2], 0.],
        [
            k.position[0] as f64,
            k.position[1] as f64,
            k.position[2] as f64,
            1.,
        ],
    ])
}
fn fov_matrix(deg: f32) -> io::Result<NativeMatrix> {
    if !deg.is_finite() || !(1. ..179.).contains(&deg) {
        return Err(err(
            "Native horizontal FOV must be between 1 and 179 degrees",
        ));
    }
    let (sin, cos) = (deg as f64).to_radians().sin_cos();
    // RF2 native camera reader: atan2(PORT_CAMERAFOV[1][2], [1][1]).
    Ok([
        [1., 0., 0., 0.],
        [0., cos, sin, 0.],
        [0., -sin, cos, 0.],
        [0., 0., 0., 1.],
    ])
}
fn key_range(first: u16, count: usize, frames: u16) -> io::Result<Vec<u16>> {
    if count == 0 || first as usize + count > frames as usize {
        return Err(err("Camera sample range exceeds native template"));
    }
    let mut out = Vec::with_capacity(count + 2);
    if first > 0 {
        out.push(0);
    }
    out.extend((first as usize..first as usize + count).map(|f| f as u16));
    if *out.last().unwrap() != frames - 1 {
        out.push(frames - 1);
    }
    if out.len() > MAX_TRACK_KEYS {
        return Err(err("Native camera track exceeds 4095 keys"));
    }
    Ok(out)
}
/// Bake dense samples for an exact native frame interval. Inputs are in
/// native target-cell coordinates (centimetres, not editor metres).
/// Frames outside the authored interval hold the nearest sample.
pub fn write_camera(
    template: &[u8],
    first: u16,
    keys_native_cm: &[CameraKey],
) -> io::Result<Vec<u8>> {
    let layout = skeleton_layout(template)?;
    let kf = key_range(first, keys_native_cm.len(), layout.frames)?;
    let mut replacements = BTreeMap::new();
    for name in ["PORT_CAMERA", "PORT_CAMERAFOV"] {
        let i = layout
            .bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| err("Native template lacks camera port"))?;
        if layout.bones[i].parent != 255 {
            return Err(err("Native camera template port is not a root"));
        }
        let bind_inv = invert_rigid(read_bind(template, &layout, i)?)?;
        let mut positions = Vec::with_capacity(kf.len());
        let mut rotations = Vec::with_capacity(kf.len());
        for &f in &kf {
            let k =
                &keys_native_cm[(f.saturating_sub(first) as usize).min(keys_native_cm.len() - 1)];
            let w = if name == "PORT_CAMERA" {
                camera_matrix(k)?
            } else {
                fov_matrix(k.hfov_deg)?
            };
            let local = mul_matrix(w, bind_inv);
            positions.push(encode_position([local[3][0], local[3][1], local[3][2]])?);
            rotations.push(encode_quaternion(matrix_quat(local))?);
        }
        let mut track = pack_track(layout.frames, &kf, &positions)?;
        track.extend(pack_track(layout.frames, &kf, &rotations)?);
        replacements.insert(i, track);
    }
    let data = replace_skeleton_tracks(template, &replacements)?;
    // Verify using the editor's independent decoder, including exact frame bounds.
    let last = first + (keys_native_cm.len() - 1) as u16;
    let _ = crate::rf2::camera_keys(&data, first, last, 30)?;
    Ok(data)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NativeSceneSettings {
    pub first: u16,
    pub fps: u32,
    pub tint: f32,
    pub rotate_light: bool,
    pub hidden: Vec<u32>,
    /// Original cutscene procedural event definitions (IDs >=10000). The
    /// EVENTS.RF2 tape is distinct and contains the actual event fire frames.
    pub event_definitions: BTreeMap<u32, String>,
}
impl Default for NativeSceneSettings {
    fn default() -> Self {
        Self {
            first: 0,
            fps: 30,
            tint: 1.,
            rotate_light: false,
            hidden: Vec::new(),
            event_definitions: BTreeMap::new(),
        }
    }
}
impl NativeSceneSettings {
    pub fn from_spec(g: &GameRoot, spec: &SceneSpec) -> io::Result<Self> {
        if !safe_relative(&spec.config) {
            return Err(err("Invalid cutscene config path"));
        }
        let txt = WINDOWS_1251
            .decode(&fs::read(g.0.join(&spec.config))?)
            .0
            .into_owned();
        let mut events = BTreeMap::new();
        for (k, v) in txt.lines().filter_map(|l| l.split_once('=')) {
            let key = k.trim().to_ascii_lowercase();
            if let Some(id) = key
                .strip_prefix("event")
                .and_then(|s| s.parse::<u32>().ok())
            {
                events.insert(id, v.trim().to_owned());
            }
        }
        Ok(Self {
            first: spec.first,
            fps: spec.fps,
            tint: spec.tint,
            rotate_light: spec.rotate_light,
            hidden: spec.hidden.clone(),
            event_definitions: events,
        })
    }
}
fn known_config_key(line: &str) -> bool {
    let Some((key, _)) = line.split_once('=') else {
        return false;
    };
    let key = key.trim().to_ascii_lowercase();
    matches!(
        key.as_str(),
        "newformat" | "startframe" | "endframe" | "fps" | "tintlighting" | "rotatelighting"
    ) || ["hidepid", "event"].iter().any(|prefix| {
        key.strip_prefix(prefix)
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    })
}
fn config_text(
    settings: &NativeSceneSettings,
    last: u16,
    original: Option<&str>,
) -> io::Result<String> {
    if !(1..=240).contains(&settings.fps)
        || last < settings.first
        || !settings.tint.is_finite()
        || !(0. ..=10.).contains(&settings.tint)
    {
        return Err(err("Invalid native cutscene settings"));
    }
    let mut out=format!("NewFormat=1\r\nStartFrame={}\r\nEndFrame={}\r\nFPS={}\r\n\r\nRotateLighting={}\r\nTintLighting={}\r\n",settings.first,last,settings.fps,u8::from(settings.rotate_light),settings.tint);
    for (i, pid) in settings.hidden.iter().enumerate() {
        out.push_str(&format!("HidePid{}={}\r\n", i + 1, pid));
    }
    for (id, event) in &settings.event_definitions {
        if *id < 10000 || event.is_empty() || event.contains(['\n', '\r', '\0']) {
            return Err(err("Invalid native procedural event definition"));
        }
        out.push_str(&format!("Event{id}={event}\r\n"));
    }
    if let Some(source) = original {
        out.push_str("\r\n");
        for line in source.lines() {
            if !known_config_key(line) && !line.trim().is_empty() {
                out.push_str(line);
                out.push_str("\r\n");
            }
        }
    }
    Ok(out)
}
fn cp1251_bytes(text: &str) -> io::Result<Vec<u8>> {
    let (b, _, lossy) = WINDOWS_1251.encode(text);
    if lossy {
        return Err(err("Native cutscene text is not Windows-1251"));
    }
    Ok(b.into_owned())
}

/// Authored RF2 supplied by the actor baker. Same on-disk role as the SDK's
/// actor files; separate from CAMERA.RF2 and EVENTS.RF2.
pub use crate::cutscene_actor::NativeActorFile;

pub struct NativeExportRequest<'a> {
    /// Scene ID, without the SCENE- prefix; a fresh folder will be created.
    pub name: &'a str,
    pub anchor: SceneAnchor,
    pub settings: &'a NativeSceneSettings,
    /// Retain the original RF2 actors, events, descriptive/preload records and sound.
    /// New RF2 actor records with matching filenames explicitly replace those actors.
    pub source: Option<&'a SceneSpec>,
    /// False when the editor supplies the exact current actor list, so deleted stock
    /// tracks do not silently reappear in the output scene.
    pub preserve_original_actors: bool,
    /// False when the editor supplies the exact audio mix (or user removed audio).
    pub preserve_original_sound: bool,
    /// One dense camera pose for each native frame, in editor scene metres.
    pub editor_samples: &'a [CameraKey],
    pub actors: &'a [NativeActorFile],
    /// Optional authored event tape. Otherwise preserve source's bytes if present.
    pub events_rf2: Option<&'a [u8]>,
    /// Optional already-prepared native RIFF/WAVE. Source WAV otherwise retained.
    pub sound_wav: Option<&'a [u8]>,
}
#[derive(Clone, Debug)]
pub struct NativePackage {
    pub path: PathBuf,
    pub scene_folder: PathBuf,
    pub name: String,
    pub smid: u16,
    pub first: u16,
    pub last: u16,
    pub fps: u32,
    pub files: usize,
    pub warnings: Vec<String>,
}
fn valid_scene_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn valid_actor_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.len() > 4
        && name.len() <= 100
        && name.ends_with(".RF2")
        && !matches!(name.as_str(), "CAMERA.RF2" | "EVENTS.RF2")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'&'))
        && !name.contains("..")
}
fn read_native_resource(g: &GameRoot, p: &str) -> io::Result<Vec<u8>> {
    if !safe_relative(p) {
        return Err(err("Invalid game resource path"));
    }
    let path = g.0.join(p);
    let meta = fs::symlink_metadata(&path)?;
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return Err(err("Native resource is not a regular file"));
    }
    fs::read(path)
}
fn native_actor_basename(path: &str) -> io::Result<String> {
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| err("Missing native actor filename"))?;
    if valid_actor_name(name) {
        Ok(name.to_ascii_uppercase())
    } else {
        Err(err("Invalid native actor filename"))
    }
}
fn select_camera(
    g: &GameRoot,
    source: Option<&SceneSpec>,
    first: u16,
    count: usize,
) -> io::Result<Vec<u8>> {
    if let Some(spec) = source {
        let p = spec
            .camera
            .as_deref()
            .ok_or_else(|| err("Original cutscene has no camera template"))?;
        let data = read_native_resource(g, p)?;
        if key_range(first, count, rf2_frames(&data)?).is_ok() {
            return Ok(data);
        }
        // A stock camera can have fewer samples than CUTSCENE.TXT; choose another
        // installed template when authored keys extend its tape.
    }
    // New shots use an installed template, not redistributable stock content.
    // Prefer a template with no additional PORT_CAMERAROT quaternion channel.
    let root = g.0.join("RF2/CUTSCENES");
    let mut best: Option<(bool, u16, Vec<u8>)> = None;
    for dir in fs::read_dir(root)?.filter_map(Result::ok) {
        if !dir.file_type()?.is_dir() {
            continue;
        }
        let Some(path) = ci(&dir.path(), "CAMERA.RF2") else {
            continue;
        };
        let data = fs::read(path)?;
        let Ok(frames) = rf2_frames(&data) else {
            continue;
        };
        if key_range(first, count, frames).is_err() {
            continue;
        }
        let Ok(layout) = skeleton_layout(&data) else {
            continue;
        };
        if !["PORT_CAMERA", "PORT_CAMERAFOV"].iter().all(|name| {
            layout
                .bones
                .iter()
                .any(|b| b.parent == 255 && b.name.eq_ignore_ascii_case(name))
        }) {
            continue;
        }
        let no_rot = !layout
            .bones
            .iter()
            .any(|b| b.name.eq_ignore_ascii_case("PORT_CAMERAROT"));
        if best
            .as_ref()
            .is_none_or(|(r, f, _)| (no_rot, frames) > (*r, *f))
        {
            best = Some((no_rot, frames, data));
        }
    }
    best.map(|(_, _, d)| d).ok_or_else(|| {
        err("No installed native camera template long enough (SDK longest is 4071 frames)")
    })
}
fn replace_folded_ascii(text: &str, old: &str, new: &str) -> String {
    let folded = text.to_ascii_uppercase();
    let old = old.to_ascii_uppercase();
    let mut out = String::new();
    let mut offset = 0;
    while let Some(at) = folded[offset..].find(&old) {
        let start = offset + at;
        out.push_str(&text[offset..start]);
        out.push_str(new);
        offset = start + old.len();
    }
    out.push_str(&text[offset..]);
    out
}
fn read_source_sidecar(g: &GameRoot, spec: &SceneSpec, name: &str) -> io::Result<Option<Vec<u8>>> {
    if !safe_relative(&spec.folder) {
        return Err(err("Invalid original scene folder"));
    }
    let Some(p) = ci(&g.0.join(&spec.folder), name) else {
        return Ok(None);
    };
    let meta = fs::symlink_metadata(&p)?;
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return Err(err("Invalid original sidecar file"));
    }
    Ok(Some(fs::read(p)?))
}
fn validate_wav(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() < 44 || bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(err("Native cutscene audio must be RIFF/WAVE"));
    }
    Ok(())
}
fn path_folded(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_ascii_lowercase()
}
fn create_output(g: &GameRoot, destination: &Path) -> io::Result<PathBuf> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| err("Choose an absolute output folder"))?;
    let name = destination
        .file_name()
        .ok_or_else(|| err("Choose a named new output folder"))?;
    let parent = fs::canonicalize(parent)?;
    let root = fs::canonicalize(&g.0)?;
    let p = parent.join(name);
    let folded = path_folded(&p);
    let game = path_folded(&root);
    if folded == game || folded.starts_with(&format!("{}/", game.trim_end_matches('/'))) {
        return Err(err("Native export cannot write inside the installed game"));
    }
    fs::create_dir(&p)?;
    Ok(p)
}

/// Create a new, standalone staging folder containing the exact native
/// directory layout. Never writes to the installed game or overwrites an
/// existing package. Original actor/event/sidecar bytes are preserved except
/// explicit actor/event replacement and scene-name references in PRELOAD.TXT.
/// Runtime compatibility must still be tested in-game by the mod author.
pub fn export_native(
    g: &GameRoot,
    destination: &Path,
    request: NativeExportRequest<'_>,
) -> io::Result<NativePackage> {
    if !valid_scene_name(request.name)
        || request.anchor.smid == 0
        || request.anchor.offset.iter().any(|v| !v.is_finite())
    {
        return Err(err("Invalid scene ID or native target cell"));
    }
    let name = request.name.to_ascii_uppercase();
    let first = request.settings.first;
    if request.editor_samples.is_empty() || request.editor_samples.len() > MAX_TRACK_KEYS {
        return Err(err("Native scene must have 1..4095 dense camera samples"));
    }
    let last = u16::try_from(first as usize + request.editor_samples.len() - 1)
        .map_err(|_| err("Native scene frame range overflow"))?;
    let original_config = request
        .source
        .map(|s| read_native_resource(g, &s.config))
        .transpose()?;
    let original_text = original_config.as_ref().map(|b| WINDOWS_1251.decode(b).0);
    let config = cp1251_bytes(&config_text(
        request.settings,
        last,
        original_text.as_deref(),
    )?)?;
    let template = select_camera(g, request.source, first, request.editor_samples.len())?;
    let native_keys = request
        .editor_samples
        .iter()
        .cloned()
        .map(|k| request.anchor.to_native(k))
        .collect::<Vec<_>>();
    let camera = write_camera(&template, first, &native_keys)?;
    let mut actors = BTreeMap::<String, Vec<u8>>::new();
    let mut events = None;
    let mut sound = None;
    let mut desc = None;
    let mut preload = String::new();
    let mut warnings = Vec::new();
    if let Some(src) = request.source {
        if let Some(rel) = src.camera.as_deref() {
            let original = read_native_resource(g, rel)?;
            if key_range(first, request.editor_samples.len(), rf2_frames(&original)?).is_err() {
                warnings.push("Original camera tape is shorter than authored interval; a longer installed native CAMERA.RF2 template is used.".into());
            }
        }
        if request.preserve_original_actors {
            for rel in &src.actors {
                actors.insert(native_actor_basename(rel)?, read_native_resource(g, rel)?);
            }
        }
        events = src
            .events
            .as_deref()
            .map(|p| read_native_resource(g, p))
            .transpose()?;
        if request.preserve_original_sound {
            sound = src
                .sound
                .as_deref()
                .map(|p| read_native_resource(g, p))
                .transpose()?;
        }
        desc = read_source_sidecar(g, src, "DESC.TXT")?;
        if let Some(b) = read_source_sidecar(g, src, "PRELOAD.TXT")? {
            let text = WINDOWS_1251.decode(&b).0;
            preload = replace_folded_ascii(
                &text,
                &format!("CUTSCENES\\SCENE-{}\\", src.name),
                &format!("CUTSCENES\\SCENE-{name}\\"),
            );
            preload = replace_folded_ascii(
                &preload,
                &format!("CUTSCENES/SCENE-{}/", src.name),
                &format!("CUTSCENES/SCENE-{name}/"),
            );
        }
        if request.settings.fps != src.fps || first != src.first || last != src.last {
            warnings.push("Original retained audio and event timing may require adjustment for the new frame interval/FPS.".to_owned());
        }
    }
    let mut supplied = std::collections::BTreeSet::new();
    for actor in request.actors {
        if !valid_actor_name(&actor.name) {
            return Err(err("Invalid authored actor RF2 filename"));
        }
        let filename = actor.name.to_ascii_uppercase();
        if !supplied.insert(filename.clone()) {
            return Err(err("Duplicate authored actor RF2 filename"));
        }
        actors.insert(filename, actor.data.clone());
    }
    for (filename, data) in &actors {
        if last >= rf2_frames(data)? {
            warnings.push(format!("Native actor {filename} has a shorter tape; SDK pose evaluation holds its last frame."));
        }
    }
    if let Some(data) = request.events_rf2 {
        events = Some(data.to_vec());
    }
    if let Some(ref data) = events {
        if last >= rf2_frames(data)? {
            warnings.push("Retained native EVENTS.RF2 tape is shorter than EndFrame; original engine pose evaluation clamps to its last frame.".to_owned());
        }
        if request.events_rf2.is_none() {
            warnings.push(
                "Original EVENTS.RF2 events are preserved, not graph-edited by this build."
                    .to_owned(),
            );
        }
    } else if !request.settings.event_definitions.is_empty() {
        return Err(err("Procedural events require an EVENTS.RF2 tape"));
    }
    if let Some(data) = request.sound_wav {
        sound = Some(data.to_vec());
    }
    if let Some(ref data) = sound {
        validate_wav(data)?;
    }
    let mut files = BTreeMap::<String, Vec<u8>>::new();
    files.insert("CAMERA.RF2".into(), camera);
    files.insert("CUTSCENE.TXT".into(), config);
    for (filename, data) in actors {
        files.insert(filename, data);
    }
    if let Some(data) = events {
        files.insert("EVENTS.RF2".into(), data);
    }
    // Real PRELOAD uses typed RF2: paths. Keep original texture records and
    // ensure all new/retained model files have corresponding preload records.
    let local_prefix = format!("RF2:CUTSCENES/SCENE-{name}/");
    preload = preload
        .lines()
        .filter(|l| {
            let canonical = l.trim().replace('\\', "/").to_ascii_uppercase();
            canonical
                .strip_prefix(&local_prefix)
                .is_none_or(|filename| files.contains_key(filename))
        })
        .map(|l| format!("{l}\r\n"))
        .collect();
    if !preload.is_empty() && !preload.ends_with('\n') {
        preload.push_str("\r\n");
    }
    for f in files.keys().filter(|s| s.ends_with(".RF2")) {
        let line = format!("RF2:CUTSCENES\\SCENE-{name}\\{f}");
        if !preload
            .lines()
            .any(|v| v.trim().eq_ignore_ascii_case(&line))
        {
            preload.push_str(&line);
            preload.push_str("\r\n");
        }
    }
    files.insert("PRELOAD.TXT".into(), cp1251_bytes(&preload)?);
    files.insert(
        "DESC.TXT".into(),
        desc.unwrap_or_else(|| {
            format!(
                "Vital Filmmaker native cutscene\r\nSCENE-{name}\r\nSMID {}\r\n",
                request.anchor.smid
            )
            .into_bytes()
        }),
    );
    warnings.push("Native-format camera/actor tapes are generated; actual game playback has not been verified.".into());
    warnings.push("Editor-only weather/postprocessing, project attachments/IK not baked by the actor module, subtitles, and arbitrary audio tracks do not become native cutscene features automatically.".into());
    if files.keys().all(|n| !valid_actor_name(n)) {
        warnings.push("Camera-only native scene; no actor RF2 was supplied.".into());
    }
    // All reads/validation happen before creating a new output directory.
    let root = create_output(g, destination)?;
    let scene = root.join("RF2/CUTSCENES").join(format!("SCENE-{name}"));
    fs::create_dir_all(&scene)?;
    let mut count = 0;
    for (filename, data) in files {
        fs::write(scene.join(filename), data)?;
        count += 1;
    }
    if let Some(data) = sound {
        let path = root.join("SOUNDS/CUTSCENES");
        fs::create_dir_all(&path)?;
        fs::write(path.join(format!("{name}.WAV")), data)?;
        count += 1;
    }
    let readme=format!("Native cutscene staging package\nSCENE-{name} / SMID {} / frames {first}..{last} @ {} FPS\n\nNo game files were changed.\nUse the included RF2 and SOUNDS folders in your mod installation. Set up your own script trigger and ensure that the target SMID is loaded before invoking cutscene playback.\nDo not distribute stock assets without permission.\n\n{}\n",request.anchor.smid,request.settings.fps,warnings.join("\n"));
    fs::write(root.join("NATIVE-SCENE-README.txt"), readme)?;
    count += 1;
    Ok(NativePackage {
        path: root,
        scene_folder: scene,
        name,
        smid: request.anchor.smid,
        first,
        last,
        fps: request.settings.fps,
        files: count,
        warnings,
    })
}

/// Original cutscene actor world root motion is encoded in PORT_ZERO with
/// opposite sign; TCutSceneActor::Render subtracts it from the cell matrix.
/// Return editor positions per native frame (clamping a short original tape).
pub fn original_actor_positions(
    g: &GameRoot,
    relative: &str,
    spec: &SceneSpec,
    anchor: SceneAnchor,
) -> io::Result<Vec<[f32; 3]>> {
    let data = read_native_resource(g, relative)?;
    let tape = crate::rf2::PoseTape::read(&data)?;
    if tape.frames() == 0 || spec.last < spec.first {
        return Err(err("Invalid original actor sample range"));
    }
    let zero = tape
        .bone_info()
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case("PORT_ZERO"));
    let mut positions = Vec::with_capacity((spec.last - spec.first) as usize + 1);
    for frame in spec.first..=spec.last {
        let local = if let Some(i) = zero {
            let (_, world) = tape.evaluate(frame.min(tape.frames() - 1), false, &[])?;
            [-world[i][3][0], -world[i][3][1], -world[i][3][2]]
        } else {
            [0.; 3]
        };
        let pos = anchor.rotate(local, false);
        positions.push(std::array::from_fn(|i| pos[i] + anchor.offset[i]));
    }
    Ok(positions)
}

/// One native procedural particle activation. Position is in the target
/// native cell's centimetres; direction/up are in the same local axes.
/// IDs >=10000 start native PPR once per named PORT_EVENT and the PPR itself
/// owns its playback duration. Ordinary <10000 game-message events are not
/// manufactured by this helper.
#[derive(Clone, Debug)]
pub struct NativeParticleCue {
    pub id: u32,
    pub frame: u16,
    pub position_cm: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
}
fn identity_bytes(out: &mut Vec<u8>) {
    for i in 0..4 {
        for j in 0..4 {
            let v = if i == j { 1f32 } else { 0f32 };
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}
fn event_orientation(cue: &NativeParticleCue) -> io::Result<[f64; 4]> {
    let z = unit3(cue.forward.map(f64::from))?;
    let up = cue.up.map(f64::from);
    let y = unit3(std::array::from_fn(|i| up[i] - dot3(up, z) * z[i]))?;
    let x = unit3(cross3(y, z))?;
    Ok(matrix_quat([
        [x[0], x[1], x[2], 0.],
        [y[0], y[1], y[2], 0.],
        [z[0], z[1], z[2], 0.],
        [0., 0., 0., 1.],
    ]))
}
fn event_track(frames: u16, cue: &NativeParticleCue) -> io::Result<Vec<u8>> {
    if cue.id < 10000 || cue.frame == 0 || cue.frame >= frames {
        return Err(err(
            "Native PPR event must activate at a valid frame >=1, ID >=10000",
        ));
    }
    let p = cue.position_cm.map(f64::from);
    // SDK TEventsDriveModel::FireEvents + GetPortMatrix compare consecutive
    // frame positions, epsilon=30cm. Keep a constant pose until one exact
    // 100cm step to actual event position; no unintended early interpolation.
    let mut prior = p;
    prior[0] -= 100.;
    let mut kf = vec![0, cue.frame - 1, cue.frame, frames - 1];
    kf.sort_unstable();
    kf.dedup();
    let pos = kf
        .iter()
        .map(|f| encode_position(if *f < cue.frame { prior } else { p }))
        .collect::<io::Result<Vec<_>>>()?;
    let q = encode_quaternion(event_orientation(cue)?)?;
    let mut out = pack_track(frames, &kf, &pos)?;
    out.extend(pack_track(frames, &[0, frames - 1], &[q, q])?);
    Ok(out)
}
fn name20(name: &str) -> io::Result<[u8; 20]> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 19 || !name.is_ascii() {
        return Err(err("RF2 port name size"));
    }
    let mut b = [0; 20];
    b[..bytes.len()].copy_from_slice(bytes);
    Ok(b)
}
fn append_event_ports(
    template: &[u8],
    cues: &[NativeParticleCue],
    preserve_original: bool,
    replaced_particle_ids: &[u32],
) -> io::Result<Vec<u8>> {
    if replaced_particle_ids.iter().any(|id| *id < 10000) {
        return Err(err(
            "Cannot remove original script messages as particle cues",
        ));
    }
    let replaced = |name: &str| {
        name.to_ascii_uppercase()
            .strip_prefix("PORT_EVENT")
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|id| replaced_particle_ids.contains(&id))
    };
    let s = skeleton_layout(template)?;
    if s.bones.len() + cues.len() > 200 {
        return Err(err("Native event template bone count limit"));
    }
    let mut ids = std::collections::BTreeSet::new();
    if preserve_original {
        for b in &s.bones {
            if let Some(id) = b
                .name
                .to_ascii_uppercase()
                .strip_prefix("PORT_EVENT")
                .and_then(|v| v.parse::<u32>().ok())
            {
                if !replaced_particle_ids.contains(&id) {
                    ids.insert(id);
                }
            }
        }
    }
    for cue in cues {
        if !ids.insert(cue.id) {
            return Err(err("Duplicate native event ID"));
        }
    }
    let mut out = template[..s.start].to_vec();
    out.push((s.bones.len() + cues.len()) as u8);
    for (i, b) in s.bones.iter().enumerate() {
        if (!preserve_original && b.name.to_ascii_uppercase().starts_with("PORT_EVENT"))
            || replaced(&b.name)
        {
            out.extend_from_slice(&name20(&format!("VFS_UNUSED_{i:03}"))?);
            out.extend_from_slice(&template[b.header + 20..b.tail]);
        } else {
            out.extend_from_slice(&template[b.header..b.tail]);
        }
    }
    for cue in cues {
        let track = event_track(s.frames, cue)?;
        out.extend_from_slice(&name20(&format!("PORT_EVENT{}", cue.id))?);
        out.extend_from_slice(&[255, 0, 0]);
        out.extend_from_slice(&(track.len() as u32).to_le_bytes());
        out.extend(track);
    }
    let n = s.bones.len();
    let lod = s.matrix_start + n * 128;
    out.extend_from_slice(&template[s.matrix_start..lod]);
    for _ in cues {
        identity_bytes(&mut out);
        identity_bytes(&mut out);
    }
    for level in 0..6 {
        out.extend_from_slice(&template[lod + level * n..lod + (level + 1) * n]);
        for i in 0..cues.len() {
            out.push(if level == 5 { 0 } else { (n + i) as u8 });
        }
    }
    out.extend_from_slice(&template[lod + 6 * n..s.end]);
    let delta = out.len() as i64 - s.end as i64;
    out.extend_from_slice(&template[s.end..]);
    for p in (6..=30).step_by(4) {
        let old = get_u32(template, p)? as usize;
        if old > template.len() {
            return Err(err("RF2 section offset beyond template"));
        }
        if old >= s.end {
            let new = u32::try_from(old as i64 + delta)
                .map_err(|_| err("RF2 new section offset overflow"))?;
            out[p..p + 4].copy_from_slice(&new.to_le_bytes());
        } else if old > s.start {
            return Err(err("RF2 overlapping template event sections"));
        }
    }
    let tape = crate::rf2::PoseTape::read(&out)?;
    let info = tape.bone_info();
    for cue in cues {
        let i = info
            .iter()
            .position(|(name, _)| name == &format!("PORT_EVENT{}", cue.id))
            .ok_or_else(|| err("Written event port missing"))?;
        let (_, prev) = tape.evaluate(cue.frame - 1, false, &[])?;
        let (_, now) = tape.evaluate(cue.frame, false, &[])?;
        if (now[i][3][0] - prev[i][3][0]).abs() < 0.5 {
            return Err(err("Written event did not contain native activation step"));
        }
        for axis in 0..3 {
            // RF2 native 10-bit mantissa quantization increases with distance
            // (4 cm per representable step around 50m); verify no larger than
            // one native unit of resolution, not an impossible fixed tolerance.
            let tolerance = (cue.position_cm[axis].abs() / 1024. + 0.01).max(0.05);
            if (now[i][3][axis] * 100. - cue.position_cm[axis]).abs() > tolerance {
                return Err(err(
                    "Written event exceeds native RF2 position quantization",
                ));
            }
        }
    }
    Ok(out)
}
/// Construct an EVENTS.RF2 tape using an installed SDK event template and
/// seamlessly appended root ports. A new scene neutralises template event
/// names; an original scene retains its original ports and event IDs.
/// No automatic gameplay/mission triggers are invented.
pub fn write_native_events(
    g: &GameRoot,
    source: Option<&SceneSpec>,
    last: u16,
    cues: &[NativeParticleCue],
) -> io::Result<Vec<u8>> {
    write_native_events_edit(g, source, last, cues, &[])
}
/// Same writer with exact stock procedural IDs to remove/replace. Unknown
/// script <10000 ports remain intact, and no existing PPR reappears after
/// deleting its timeline cue.
pub fn write_native_events_edit(
    g: &GameRoot,
    source: Option<&SceneSpec>,
    last: u16,
    cues: &[NativeParticleCue],
    replaced_particle_ids: &[u32],
) -> io::Result<Vec<u8>> {
    if (cues.is_empty() && replaced_particle_ids.is_empty())
        || cues.iter().any(|cue| cue.frame == 0 || cue.frame > last)
    {
        return Err(err("Invalid native procedural event sample range"));
    }
    let max_cue = cues.iter().map(|c| c.frame).max().unwrap_or(0);
    if let Some(spec) = source {
        if let Some(rel) = spec.events.as_deref() {
            let template = read_native_resource(g, rel)?;
            if max_cue >= rf2_frames(&template)? {
                return Err(err("New event exceeds original event tape; extending retained stock events is not implemented"));
            }
            return append_event_ports(&template, cues, true, replaced_particle_ids);
        }
    }
    if cues.is_empty() {
        return Err(err("No original event tape to edit"));
    }
    let mut best: Option<(u16, Vec<u8>)> = None;
    for dir in fs::read_dir(g.0.join("RF2/CUTSCENES"))?.filter_map(Result::ok) {
        if !dir.file_type()?.is_dir() {
            continue;
        }
        let Some(path) = ci(&dir.path(), "EVENTS.RF2") else {
            continue;
        };
        let data = fs::read(path)?;
        let Ok(s) = skeleton_layout(&data) else {
            continue;
        };
        if s.frames <= max_cue || s.bones.len() + cues.len() > 200 {
            continue;
        }
        if best.as_ref().is_none_or(|(frames, _)| s.frames > *frames) {
            best = Some((s.frames, data));
        }
    }
    let template = best
        .map(|(_, d)| d)
        .ok_or_else(|| err("No installed native event template covers the authored event range"))?;
    append_event_ports(&template, cues, false, replaced_particle_ids)
}

#[derive(Clone, Debug)]
pub struct NativeImportedParticle {
    pub cue: NativeParticleCue,
    /// Original installed resource relative path, including PARTICLES/ + .PPR.
    pub relative: String,
}
fn local_pose_cm(m: [[f32; 4]; 4], bind_inv: NativeMatrix) -> NativeMatrix {
    let mut w = m.map(|r| r.map(f64::from));
    for j in 0..3 {
        w[3][j] *= 100.;
    }
    mul_matrix(w, bind_inv)
}
/// Read actual stock particle activation frames, using the native >30cm
/// consecutive *local* pose threshold and first-trigger latch. Original
/// non-PPR procedural assets and script messages remain preserved in the tape.
pub fn read_native_particle_cues(
    g: &GameRoot,
    spec: &SceneSpec,
) -> io::Result<Vec<NativeImportedParticle>> {
    let Some(relative) = spec.events.as_deref() else {
        return Ok(Vec::new());
    };
    let settings = NativeSceneSettings::from_spec(g, spec)?;
    let data = read_native_resource(g, relative)?;
    let layout = skeleton_layout(&data)?;
    let tape = crate::rf2::PoseTape::read(&data)?;
    let mut candidates = Vec::new();
    for (i, b) in layout.bones.iter().enumerate() {
        let Some(id) = b
            .name
            .to_ascii_uppercase()
            .strip_prefix("PORT_EVENT")
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|id| *id >= 10000)
        else {
            continue;
        };
        let Some(def) = settings.event_definitions.get(&id) else {
            continue;
        };
        let Some((kind, part)) = def.split_once(';') else {
            continue;
        };
        if !kind.trim().eq_ignore_ascii_case("PARTICLES") {
            continue;
        }
        if b.parent != 255 {
            return Err(err("Stock PPR event port is not a root bone"));
        }
        let mut path = part.trim().replace('\\', "/");
        if !path.to_ascii_lowercase().starts_with("particles/") {
            path = format!("particles/{path}");
        }
        if !path.to_ascii_lowercase().ends_with(".ppr") {
            path.push_str(".ppr");
        }
        if !safe_relative(&path) {
            return Err(err("Invalid native particle path"));
        }
        candidates.push((i, id, path, invert_rigid(read_bind(&data, &layout, i)?)?));
    }
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let start = spec.first.max(1);
    let end = spec.last.min(tape.frames() - 1);
    if start > end {
        return Ok(Vec::new());
    }
    let (_, mut prev) = tape.evaluate(start - 1, false, &[])?;
    let mut result = Vec::new();
    let mut fired = vec![false; candidates.len()];
    for f in start..=end {
        let (_, world) = tape.evaluate(f, false, &[])?;
        for (j, (i, id, path, bind_inv)) in candidates.iter().enumerate() {
            if fired[j] {
                continue;
            }
            let a = local_pose_cm(prev[*i], *bind_inv);
            let b = local_pose_cm(world[*i], *bind_inv);
            if (0..3).any(|axis| (a[3][axis] - b[3][axis]).abs() > 30.) {
                let m = world[*i];
                result.push(NativeImportedParticle {
                    cue: NativeParticleCue {
                        id: *id,
                        frame: f,
                        position_cm: [m[3][0] * 100., m[3][1] * 100., m[3][2] * 100.],
                        forward: [m[2][0], m[2][1], m[2][2]],
                        up: [m[1][0], m[1][1], m[1][2]],
                    },
                    relative: path.clone(),
                });
                fired[j] = true;
            }
        }
        if fired.iter().all(|v| *v) {
            break;
        }
        prev = world;
    }
    result.sort_by_key(|r| (r.cue.frame, r.cue.id));
    Ok(result)
}

/// CutsceneFrame::Init loads QRC strings at (language<<24)|0x120000|id.
/// ProcessCutsceneEvent dispatches IDs below 1024 to SetSubtitle; each new
/// event replaces the previous subtitle, expiring after (ANSI bytes+10)*100ms.
/// Source text and event timings are read from the installed game, never bundled.
fn authored_subtitle_track(
    events: &[(u16, u32)], spec: &SceneSpec, texts: &BTreeMap<u32, (String, usize)>,
) -> io::Result<crate::dialogue::SubtitleTrack> {
    use crate::dialogue::{SubtitleCue, SubtitleTrack};
    let mut track = SubtitleTrack::default();
    let mut events = events.to_vec();
    events.sort_by_key(|(frame, id)| (*frame, *id));
    for (i, &(frame, id)) in events.iter().enumerate() {
        let Some((text, length)) = texts.get(&id).filter(|(t, _)| id != 0 && !t.trim().is_empty()) else { continue };
        let t = frame.saturating_sub(spec.first) as f32 / spec.fps.max(1) as f32;
        let next = events.get(i + 1).map(|(f, _)| f.saturating_sub(spec.first) as f32 / spec.fps.max(1) as f32).unwrap_or(spec.duration());
        let end = (t + (*length as f32 + 10.) * 0.1).min(next).min(spec.duration());
        if end > t {
            track.add(SubtitleCue { start: t, end, speaker: String::new(), text: text.clone() })?;
        }
    }
    Ok(track)
}

fn subtitle_texts(qrc: &[u8], lang: u32) -> io::Result<BTreeMap<u32, (String, usize)>> {
    if qrc.get(..4) != Some(b"ZRes") { return Err(err("Invalid subtitle QRC")); }
    let mut rows = BTreeMap::new();
    let encoding = if lang == 1 { WINDOWS_1251 } else { encoding_rs::WINDOWS_1252 };
    for (id, offset, size) in crate::asset::section(qrc, 0)? {
        if id >> 24 != lang || id & 0x00fffc00 != 0x00120000 || size < 4 { continue; }
        let n = u16::from_le_bytes([qrc[offset+2], qrc[offset+3]]) as usize;
        if n > size - 4 { return Err(err("Invalid subtitle QRC length")); }
        let raw = &qrc[offset+4..offset+4+n];
        let raw = raw.split(|b| *b == 0).next().unwrap_or_default();
        let (text, _, _) = encoding.decode(raw);
        rows.insert(id & 0x3ff, (text.replace('|', "\n"), raw.len()));
    }
    Ok(rows)
}

pub fn read_native_subtitles(g: &GameRoot, spec: &SceneSpec) -> io::Result<crate::dialogue::SubtitleTrack> {
    let Some(relative) = spec.events.as_deref() else { return Ok(Default::default()); };
    let data = read_native_resource(g, relative)?;
    let layout = skeleton_layout(&data)?;
    let tape = crate::rf2::PoseTape::read(&data)?;
    let mut ports = vec![];
    for (i, b) in layout.bones.iter().enumerate() {
        let Some(id) = b.name.to_ascii_uppercase().strip_prefix("PORT_EVENT")
            .and_then(|v| v.parse::<u32>().ok()).filter(|id| *id < 1024) else { continue; };
        if b.parent != 255 { return Err(err("Native subtitle event port is not a root bone")); }
        ports.push((i, id, invert_rigid(read_bind(&data, &layout, i)?)?));
    }
    if ports.is_empty() || tape.frames() < 2 { return Ok(Default::default()); }
    let start = spec.first.max(1);
    let end = spec.last.min(tape.frames() - 1);
    if start > end { return Ok(Default::default()); }
    let (_, mut prev) = tape.evaluate(start - 1, false, &[])?;
    let mut events = vec![];
    let mut fired = vec![false; ports.len()];
    for f in start..=end {
        let (_, world) = tape.evaluate(f, false, &[])?;
        for (j, (i, id, inv)) in ports.iter().enumerate() {
            if fired[j] { continue; }
            let a = local_pose_cm(prev[*i], *inv);
            let b = local_pose_cm(world[*i], *inv);
            if (0..3).any(|axis| (a[3][axis] - b[3][axis]).abs() > 30.) {
                events.push((f, *id)); fired[j] = true;
            }
        }
        if fired.iter().all(|v| *v) { break; }
        prev = world;
    }
    if events.is_empty() { return Ok(Default::default()); }
    let lang = fs::read(g.0.join("GAME.INI")).ok().and_then(|b| WINDOWS_1251.decode(&b).0.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("Language"))
        .and_then(|(_, v)| v.trim().parse::<u32>().ok())).unwrap_or(0);
    let qrc = fs::read(g.0.join("resource.qrc"))?;
    let texts = subtitle_texts(&qrc, lang)?;
    authored_subtitle_track(&events, spec, &texts)
}

#[cfg(test)]
mod native_tests {
    use super::*;
    #[test]
    fn subtitle_timing_truncates_at_next_event_and_expires() {
        let spec = SceneSpec { name:"TEST".into(),folder:String::new(),config:String::new(),first:1,last:301,fps:30,tint:1.,rotate_light:false,camera:None,events:None,actors:vec![],sound:None,hidden:vec![] };
        let texts=BTreeMap::from([(1,("One line".into(),8)),(2,("Line two".into(),8)),(3,("Long".into(),4))]);
        let cues=authored_subtitle_track(&[(1,1),(31,2),(121,3),(130,0)],&spec,&texts).unwrap();
        assert_eq!(cues.cues.len(),3);
        assert_eq!(cues.cues[0].start,0.);
        assert_eq!(cues.cues[0].end,1.);
        assert!((cues.cues[1].end-2.8).abs()<0.0001);
        assert!(cues.active(3.).is_empty());
        assert!((cues.cues[2].end-4.3).abs()<0.0001);
        assert!(cues.active(4.31).is_empty());
    }
    #[test]
    #[ignore = "requires installed original game resources"]
    fn sdk_all_native_subtitles() {
        let paths = std::env::var_os("VITAL_FILMMAKER_TEST_GAMES").expect("Set VITAL_FILMMAKER_TEST_GAMES to one or more installed game roots");
        for path in std::env::split_paths(&paths) {
            let game=GameRoot::validate(&path).expect("Invalid test game root");
            let mut total=0;
            for spec in scan(&game).unwrap() {
                let track=read_native_subtitles(&game,&spec).unwrap_or_else(|e|panic!("{}: {e}",spec.name));
                assert!(track.cues.iter().all(|c|c.valid() && c.end<=spec.duration()));
                assert!(track.cues.windows(2).all(|p|p[0].end<=p[1].start));
                if spec.name=="10" {
                    assert_eq!(track.cues.len(),8);
                    println!("SCENE-10 cues: {:?}",track.cues.iter().map(|c|(c.start,c.end)).collect::<Vec<_>>());
                }
                total+=track.cues.len();
            }
            println!("Native subtitle count: {total}");
            assert!(total>=100);
        }
    }
    fn synthetic_template(names: &[&str], frames: u16) -> Vec<u8> {
        // Bounded synthetic skeleton fixture only, not a game asset.
        let mut d = vec![0; RF2_HEADER];
        d[0..2].copy_from_slice(&0x4569u16.to_le_bytes());
        d[2] = 6;
        d[3] = 1;
        d[4..6].copy_from_slice(&frames.to_le_bytes());
        let mat = d.len() as u32;
        d.extend([0, 0]);
        let skel = d.len() as u32;
        d.push(names.len() as u8);
        let kf = [0, frames - 1];
        let mut track = pack_track(frames, &kf, &[[0; 6]; 2]).unwrap();
        track.extend(pack_track(frames, &kf, &[[0; 6]; 2]).unwrap());
        for name in names {
            d.extend(name20(name).unwrap());
            d.extend([255, 0, 0]);
            d.extend((track.len() as u32).to_le_bytes());
            d.extend_from_slice(&track);
        }
        for _ in names {
            identity_bytes(&mut d);
            identity_bytes(&mut d);
        }
        for level in 0..6 {
            for i in 0..names.len() {
                d.push(if level == 5 { 0 } else { i as u8 });
            }
        }
        let mesh = d.len() as u32;
        d.extend([0; 26]);
        let end = d.len() as u32;
        for (index, v) in [mat, skel, mesh, end, end, end, end]
            .into_iter()
            .enumerate()
        {
            d[6 + index * 4..10 + index * 4].copy_from_slice(&v.to_le_bytes());
        }
        d
    }
    fn sample(position: [f32; 3], forward: [f32; 3], fov: f32) -> CameraKey {
        CameraKey {
            position,
            forward,
            up: Some([0., 1., 0.]),
            hfov_deg: fov,
            ..Default::default()
        }
    }
    #[test]
    fn anchor_roundtrip_rotated_height() {
        let a = SceneAnchor {
            smid: 3594,
            offset: [200., 73., -400.],
            rotation: 1,
        };
        let k = sample([50., 150., 200.], [1., 0., 0.], 45.);
        let q = a.to_native(a.to_editor(k.clone()));
        for i in 0..3 {
            assert!((k.position[i] - q.position[i]).abs() < 0.01);
            assert!((k.forward[i] - q.forward[i]).abs() < 1e-5);
        }
    }
    #[test]
    fn native_camera_skeleton_roundtrip() {
        let t = synthetic_template(&["PORT_CAMERA", "PORT_CAMERAFOV", "Object01"], 8);
        let keys = vec![
            sample([1200., 340., -840.], [1., 0., 0.], 42.),
            sample([1800., 370., -920.], [0.6, 0., 0.8], 65.),
        ];
        let d = write_camera(&t, 2, &keys).unwrap();
        let decoded = crate::rf2::camera_keys(&d, 2, 3, 30).unwrap();
        for (want, got) in keys.iter().zip(decoded) {
            for axis in 0..3 {
                assert!(
                    (want.position[axis] - got.position[axis]).abs() < 2.,
                    "position {:?} != {:?}",
                    want.position,
                    got.position
                );
                assert!((want.forward[axis] - got.forward[axis]).abs() < 0.02);
            }
            assert!((want.hfov_deg - got.hfov_deg).abs() < 0.35);
        }
        let old = skeleton_layout(&t).unwrap();
        let new = skeleton_layout(&d).unwrap();
        assert_eq!(&t[old.end..], &d[new.end..]);
    }
    #[test]
    fn event_replacement_keeps_script_port() {
        let t = synthetic_template(&["PORT_EVENT20", "PORT_EVENT10000"], 8);
        let cue = NativeParticleCue {
            id: 10000,
            frame: 3,
            position_cm: [200., 300., 400.],
            forward: [0., 0., 1.],
            up: [0., 1., 0.],
        };
        let d = append_event_ports(&t, &[cue], true, &[10000]).unwrap();
        let p = crate::rf2::PoseTape::read(&d).unwrap();
        let names = p.bone_info();
        assert_eq!(
            names.iter().filter(|(n, _)| n == "PORT_EVENT10000").count(),
            1
        );
        assert!(names.iter().any(|(n, _)| n == "PORT_EVENT20"));
        let d = append_event_ports(&t, &[], true, &[10000]).unwrap();
        let p = crate::rf2::PoseTape::read(&d).unwrap();
        assert!(!p.bone_info().iter().any(|(n, _)| n == "PORT_EVENT10000"));
        assert!(p.bone_info().iter().any(|(n, _)| n == "PORT_EVENT20"));
    }
    #[test]
    fn config_keeps_unknown_fields_and_native_events() {
        let mut settings = NativeSceneSettings::default();
        settings
            .event_definitions
            .insert(10000, "PARTICLES;cutscenes\\10\\heli_landing".into());
        let text = config_text(
            &settings,
            180,
            Some("NewFormat=1\r\nUnexpected=42\r\nFPS=9\r\nEvent10002=old\r\n"),
        )
        .unwrap();
        assert!(text.contains("Unexpected=42"));
        assert!(text.contains("FPS=30"));
        assert!(text.contains("Event10000=PARTICLES;cutscenes"));
        assert!(!text.contains("Event10002"));
    }
    #[test]
    #[ignore = "Requires installed SDK, local read-only RF2 roundtrip"]
    fn sdk_camera_event_roundtrip() {
        let g = GameRoot::detect().unwrap();
        let specs = scan(&g).unwrap();
        let s = specs.iter().find(|s| s.name == "2A").unwrap();
        let original = read_native_resource(&g, s.camera.as_ref().unwrap()).unwrap();
        let keys = crate::rf2::camera_keys(&original, 1, 30, s.fps).unwrap();
        let d = write_camera(&original, 1, &keys).unwrap();
        let got = crate::rf2::camera_keys(&d, 1, 30, s.fps).unwrap();
        for (a, b) in keys.iter().zip(got) {
            for j in 0..3 {
                assert!(
                    (a.position[j] - b.position[j]).abs() < 5.,
                    "native position error"
                );
                assert!(
                    (a.forward[j] - b.forward[j]).abs() < 0.03,
                    "native orientation error"
                );
            }
            assert!((a.hfov_deg - b.hfov_deg).abs() < 0.5, "native FOV error");
        }
        if let Some(short) = specs.iter().find(|s| s.name == "14-2") {
            let keys = import_native_camera(
                &g,
                short,
                SceneAnchor {
                    smid: 1,
                    offset: [0.; 3],
                    rotation: 0,
                },
            )
            .unwrap();
            assert_eq!(keys.len(), (short.last - short.first + 1) as usize);
        }
        if let Some(particles) = specs.iter().find(|s| s.name == "1B-2") {
            let p = read_native_particle_cues(&g, particles).unwrap();
            assert_eq!(p.len(), 2);
            let cues = p.iter().map(|x| x.cue.clone()).collect::<Vec<_>>();
            let d = write_native_events_edit(
                &g,
                Some(particles),
                particles.last,
                &cues,
                &[10000, 10001],
            )
            .unwrap();
            let tape = crate::rf2::PoseTape::read(&d).unwrap();
            assert_eq!(
                tape.bone_info()
                    .iter()
                    .filter(|(n, _)| n.starts_with("PORT_EVENT1000"))
                    .count(),
                2
            );
        }
    }
}

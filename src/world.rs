//! Original LV2 renderer data. No executable, save-game, or game-world runtime.
use crate::asset::{safe_relative, GameRoot};
use encoding_rs::WINDOWS_1251;
use flate2::read::ZlibDecoder;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: u32,
    pub uv: [f32; 2],
    pub light_uv: [f32; 2],
    pub mask_uv: [f32; 2],
}
#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    pub texture: Option<PathBuf>,
    pub transparent: bool,
    pub filtered: bool,
    pub translucent: bool,
    pub two_sided: bool,
    pub layer: u8,
    pub vertex_alpha: bool,
    pub mask_texture: Option<PathBuf>,
    pub mask_index: Option<usize>,
    pub water: Option<u32>,
    pub water_scale: [f32; 2],
    pub water_reflection: bool,
    pub water_opacity: u8,
    pub sunflower: bool,
    pub ignore_light: bool,
    pub scale: [f32; 2],
}
/// Baked LV2 vertex colors. The original D3DCOLOR stream 0x20 is day,
/// 0x40 is night. The night stream also supplies the existing Vertex.color alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeColor {
    pub day: Option<[u8; 3]>,
    pub night: Option<[u8; 3]>,
}
impl TimeColor {
    pub fn from_streams(day: Option<u32>, night: Option<u32>) -> Self {
        let rgb = |v: u32| [(v >> 16) as u8, (v >> 8) as u8, v as u8];
        Self {
            day: day.map(rgb),
            night: night.map(rgb),
        }
    }
    /// Original COLOR_VERTEX / COLOR_VERTEX_NIGHTMODULATED:
    /// RGB = day * DayModulate + night * NightModulate (missing streams contribute zero).
    /// Texture-only geometry has no vertex lighting; lightmapped geometry uses zero additive
    /// light when both streams are absent. Alpha is the packed original draw-vertex alpha.
    pub fn blend(self, day: [f32; 3], night: [f32; 3], alpha: u32, has_lm: bool) -> u32 {
        if self.day.is_none() && self.night.is_none() {
            return (alpha & 0xff000000) | if has_lm { 0 } else { 0xffffff };
        }
        let d = self.day.unwrap_or([0; 3]);
        let n = self.night.unwrap_or([0; 3]);
        let rgb: [u32; 3] = std::array::from_fn(|i| {
            ((d[i] as f32 * day[i].clamp(0., 1.) + n[i] as f32 * night[i].clamp(0., 1.))
                .clamp(0., 255.))
            .round() as u32
        });
        (alpha & 0xff000000) | (rgb[0] << 16) | (rgb[1] << 8) | rgb[2]
    }
}
#[derive(Clone, Debug)]
pub struct Batch {
    pub material: Material,
    pub lightmap: Option<usize>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// LV2: one color pair per vertex; empty only for RF2/static model mesh data.
    pub time_colors: Vec<TimeColor>,
}
#[derive(Clone, Debug)]
pub struct PlacedEntity {
    pub pid: u32,
    pub smid: u16,
    pub class: String,
    pub sid: u32,
    pub lod_sid: u32,
    pub model: String,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub scale: [f32; 3],
    pub cell_yaw: f32,
    pub layer: i32,
    pub condition: String,
}
#[derive(Clone, Debug)]
pub struct MeshScene {
    pub name: String,
    pub batches: Vec<Batch>,
    pub lightmaps: Vec<Vec<u8>>,
    pub masks: Vec<Vec<u8>>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub vertices: usize,
    pub triangles: usize,
    pub missing_mat: usize,
    pub cells: usize,
    pub entities: Vec<PlacedEntity>,
    pub grids: Vec<crate::lightgrid::CellGrid>,
}
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn u16(b: &[u8], p: usize) -> io::Result<u16> {
    b.get(p..p + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("LV2 u16"))
}
fn u32(b: &[u8], p: usize) -> io::Result<u32> {
    b.get(p..p + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("LV2 u32"))
}
fn f32(b: &[u8], p: usize) -> io::Result<f32> {
    Ok(f32::from_bits(u32(b, p)?))
}
fn chunk(b: &[u8], p: usize, n: usize) -> io::Result<&[u8]> {
    b.get(p..p.checked_add(n).ok_or_else(|| bad("LV2 overflow"))?)
        .ok_or_else(|| bad("LV2 section truncated"))
}
fn cp(b: &[u8]) -> String {
    WINDOWS_1251.decode(b).0.into_owned()
}
struct Bits<'a> {
    src: &'a [u8],
    i: usize,
    bb: u32,
}
impl<'a> Bits<'a> {
    fn byte(&mut self) -> io::Result<u32> {
        let v = *self.src.get(self.i).ok_or_else(|| bad("NRV2E truncated"))? as u32;
        self.i += 1;
        Ok(v)
    }
    fn bit(&mut self) -> io::Result<u32> {
        if self.bb & 0x7f != 0 {
            self.bb <<= 1
        } else {
            self.bb = self.byte()? * 2 + 1
        }
        Ok((self.bb >> 8) & 1)
    }
}
fn nrv2e(src: &[u8], size: usize) -> io::Result<Vec<u8>> {
    let mut b = Bits { src, i: 0, bb: 0 };
    let mut out = Vec::with_capacity(size);
    let mut last = 1u32;
    loop {
        while b.bit()? != 0 {
            if out.len() >= size {
                return Err(bad("NRV2E overflow"));
            };
            out.push(b.byte()? as u8)
        }
        let mut off = 1u32;
        loop {
            off = off
                .checked_mul(2)
                .and_then(|v| v.checked_add(b.bit().ok()?))
                .ok_or_else(|| bad("NRV2E offset"))?;
            if b.bit()? != 0 {
                break;
            }
            off = (off - 1)
                .checked_mul(2)
                .and_then(|v| v.checked_add(b.bit().ok()?))
                .ok_or_else(|| bad("NRV2E offset"))?
        }
        let mut len;
        if off == 2 {
            off = last;
            len = b.bit()?
        } else {
            off = off
                .wrapping_sub(3)
                .wrapping_mul(256)
                .wrapping_add(b.byte()?);
            if off == u32::MAX {
                break;
            }
            len = (off ^ 1) & 1;
            off = (off >> 1) + 1;
            last = off
        }
        if len != 0 {
            len = 1 + b.bit()?
        } else if b.bit()? != 0 {
            len = 3 + b.bit()?
        } else {
            len = 1;
            loop {
                len = len
                    .checked_mul(2)
                    .and_then(|v| v.checked_add(b.bit().ok()?))
                    .ok_or_else(|| bad("NRV2E length"))?;
                if b.bit()? != 0 {
                    break;
                }
            }
            len += 3
        }
        len += u32::from(off > 0x500);
        let n = len as usize + 1;
        if off == 0 || off as usize > out.len() || out.len() + n > size {
            return Err(bad("NRV2E invalid backref"));
        }
        for _ in 0..n {
            let v = out[out.len() - off as usize];
            out.push(v)
        }
    }
    if out.len() != size {
        return Err(bad("NRV2E output length"));
    }
    Ok(out)
}
pub fn unpack(blob: &[u8]) -> io::Result<Vec<u8>> {
    let w = u32(blob, 0)?;
    let method = w >> 28;
    let size = (w & 0x0fff_ffff) as usize;
    let total = u32(blob, 4)? as usize;
    if size > 128 * 1024 * 1024 || total < 8 || total > blob.len() {
        return Err(bad("VELoader bounds"));
    }
    let mut d = blob[8..total].to_vec();
    if matches!(method, 2..=6) {
        for x in d.iter_mut().take(16) {
            *x ^= 0x6e
        }
    }
    let out = match method {
        0 => chunk(&d, 0, size)?.to_vec(),
        1..=3 => nrv2e(&d, size)?,
        4..=6 => {
            let mut out = Vec::new();
            ZlibDecoder::new(d.as_slice())
                .take(size as u64 + 1)
                .read_to_end(&mut out)?;
            out
        }
        _ => return Err(bad("Unknown VELoader codec")),
    };
    if out.len() != size {
        return Err(bad("VELoader length mismatch"));
    }
    Ok(out)
}
const STREAMS: [(u32, usize); 21] = [
    (0x1, 12),
    (0x2000, 16),
    (0x2, 4),
    (0x4, 4),
    (0x8, 8),
    (0x10, 4),
    (0x20000, 4),
    (0x40000, 4),
    (0x20, 4),
    (0x40, 4),
    (0x1000, 4),
    (0x80, 4),
    (0x100, 8),
    (0x200, 4),
    (0x4000, 4),
    (0x400, 8),
    (0x10000, 4),
    (0x800, 8),
    (0x8000, 4),
    (0x80000, 4),
    (0x100000, 4),
];
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct GroupKey(i16, u16, u8, u16);
fn parse_mesh(
    d: &[u8],
    groups: &mut BTreeMap<GroupKey, (Vec<Vertex>, Vec<u32>, Vec<TimeColor>)>,
) -> io::Result<()> {
    let ni = u16(d, 4)? as usize;
    let lod = u16(d, 6)? as usize;
    if lod == 0 || lod > 64 || ni > 20000 {
        return Err(bad("LV2 mesh count"));
    }
    let mut p = 8;
    for _ in 0..ni {
        let h = chunk(d, p, 34)?;
        let mat = u16(h, 0)? as i16;
        let code = h[3];
        let lm = u16(h, 4)?;
        let data = u16(h, 6)?;
        let nv = u16(h, 11)? as usize;
        let nf = u16(h, 13)? as usize;
        let mask = u32(h, 30)?;
        let mut q = p + 34;
        let faces = chunk(d, q, nf * 6)?;
        q += nf * 6;
        let mut s = HashMap::<u32, &[u8]>::new();
        for (bit, stride) in STREAMS {
            if mask & bit != 0 {
                let n = nv * stride;
                s.insert(bit, chunk(d, q, n)?);
                q += n
            }
        }
        for _ in 1..lod {
            let n = u16(d, q + 2)? as usize;
            let _ = chunk(d, q, 4 + 6 * n)?;
            q += 4 + 6 * n
        }
        p = q;
        if nv == 0 || nf == 0 {
            continue;
        }
        let Some(pos) = s.get(&1) else { continue };
        let group = groups.entry(GroupKey(mat, lm, code, data)).or_default();
        let base = group.0.len() as u32;
        for i in 0..nv {
            let position = [
                f32(pos, 12 * i)? / 100.,
                f32(pos, 12 * i + 4)? / 100.,
                f32(pos, 12 * i + 8)? / 100.,
            ];
            if position.iter().any(|v| !v.is_finite()) {
                return Err(bad("LV2 nonfinite vertex"));
            }
            let uv = if let Some(v) = s.get(&0x200) {
                [
                    (u16(v, i * 4)? as i16) as f32 / 2048.,
                    (u16(v, i * 4 + 2)? as i16) as f32 / 2048.,
                ]
            } else if let Some(v) = s.get(&0x100) {
                [f32(v, i * 8)?, f32(v, i * 8 + 4)?]
            } else {
                [0., 0.]
            };
            let light_uv = if let Some(v) = s.get(&0x8000) {
                [
                    (u16(v, i * 4)? as i16) as f32 / 32767. + 0.5,
                    (u16(v, i * 4 + 2)? as i16) as f32 / 32767. + 0.5,
                ]
            } else {
                [0.5, 0.5]
            };
            let mask_uv = if let Some(v) = s.get(&0x10000) {
                [
                    (u16(v, i * 4)? as i16) as f32 / 32767. + 0.5,
                    (u16(v, i * 4 + 2)? as i16) as f32 / 32767. + 0.5,
                ]
            } else {
                [0.5, 0.5]
            };
            let day = s.get(&0x20).map(|v| u32(v, i * 4)).transpose()?;
            let night = s.get(&0x40).map(|v| u32(v, i * 4)).transpose()?;
            // Preserve the previous default-day Vertex.color representation and ABI.
            // The two complete original RGB streams remain available separately for rendering.
            let color = match (day, night) {
                (Some(d), Some(n)) => (d & 0x00ffffff) | (n & 0xff000000),
                (Some(d), None) => d,
                (None, Some(n)) => n,
                (None, None) => 0xff000000,
            };
            group.2.push(TimeColor::from_streams(day, night));
            group.0.push(Vertex {
                position,
                normal: [0., 1., 0.],
                color,
                uv,
                light_uv,
                mask_uv,
            });
        }
        for i in 0..nf * 3 {
            let idx = u16(faces, i * 2)? as u32;
            if idx >= nv as u32 {
                return Err(bad("LV2 face index outside vertices"));
            }
            group.1.push(base + idx)
        }
    }
    if p != d.len() {
        return Err(bad("LV2 mesh stream not entirely consumed"));
    }
    Ok(())
}
pub(crate) fn index_materials(root: &Path, dir: &Path, idx: &mut HashMap<String, PathBuf>) {
    if let Ok(rd) = fs::read_dir(dir) {
        for d in rd.flatten() {
            let Ok(ty) = d.file_type() else { continue };
            if ty.is_symlink() {
                continue;
            }
            let p = d.path();
            if ty.is_dir() {
                index_materials(root, &p, idx)
            } else if p.extension().is_some_and(|s| s.eq_ignore_ascii_case("mat")) {
                if let Some(n) = p.file_stem() {
                    idx.entry(n.to_string_lossy().to_ascii_uppercase())
                        .or_insert(p);
                }
            }
        }
    }
}
fn parse_mat(p: &Path) -> HashMap<String, String> {
    let Ok(b) = fs::read(p) else {
        return HashMap::new();
    };
    cp(&b)
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim().to_string()))
        .collect()
}
fn yes(v: Option<&String>) -> bool {
    v.is_some_and(|s| matches!(s.to_ascii_uppercase().as_str(), "YES" | "1" | "TRUE"))
}
fn texture_path(g: &GameRoot, rel: &str) -> Option<PathBuf> {
    let rel = rel.replace('\\', "/");
    if !safe_relative(&rel) || rel.eq_ignore_ascii_case("none") {
        return None;
    }
    let p = g.0.join("TEXTURES").join(rel);
    if p.is_file() {
        return Some(p);
    }
    for ext in ["tga", "dds", "bmp", "jpg", "png"] {
        let k = p.with_extension(ext);
        if k.is_file() {
            return Some(k);
        }
    }
    None
}
pub(crate) fn material(
    g: &GameRoot,
    idx: &HashMap<String, PathBuf>,
    name: &str,
    code: u8,
    data: u16,
) -> Material {
    let m = idx
        .get(&name.to_ascii_uppercase())
        .map(|p| parse_mat(p))
        .unwrap_or_default();
    let terrain = m
        .get("TYPE")
        .is_some_and(|s| s.eq_ignore_ascii_case("terrain"));
    let layered = m
        .get("TYPE")
        .is_some_and(|s| s.eq_ignore_ascii_case("layered"));
    let layer = if terrain {
        data as usize + 1
    } else if layered {
        code as usize + 1
    } else {
        1
    };
    let alphakey = m
        .get("TYPE")
        .is_some_and(|s| s.eq_ignore_ascii_case("alphakey"));
    let water = m
        .get("TYPE")
        .is_some_and(|s| s.eq_ignore_ascii_case("water"));
    let color_byte = |key: &str, default: u32| {
        m.get(key)
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(default)
            .min(255)
    };
    let water_color = water.then(|| {
        0xff000000
            | (color_byte("WATERCOLOR_R", 33) << 16)
            | (color_byte("WATERCOLOR_G", 54) << 8)
            | color_byte("WATERCOLOR_B", 56)
    });
    let water_scale = [
        m.get("WORLD SPACE WIDTH")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(300.)
            .max(1.)
            / 100.,
        m.get("WORLD SPACE HEIGHT")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(300.)
            .max(1.)
            / 100.,
    ];
    let texture = m
        .get(&format!("TEXTURE{}_NAME", if water { 2 } else { layer }))
        .and_then(|v| texture_path(g, v));
    let mut scale = [1., 1.];
    if let Some(s) = m.get(&format!("UVEFFECT{layer}")) {
        let a: Vec<_> = s.split_whitespace().collect();
        if a.len() == 3 && a[0].eq_ignore_ascii_case("SCALE") {
            scale = [a[1].parse().unwrap_or(1.), a[2].parse().unwrap_or(1.)]
        }
    }
    Material {
        name: name.to_string(),
        texture,
        transparent: !water && (alphakey || yes(m.get("TRANSPARENT"))),
        filtered: !m
            .get("FILTERING")
            .is_some_and(|s| s.eq_ignore_ascii_case("no")),
        translucent: !water
            && !alphakey
            && (yes(m.get("TRANSLUCENT"))
                || yes(m.get("BLENDING"))
                || ((terrain || layered) && code > 0)),
        two_sided: yes(m.get("TWOSIDED")),
        layer: code,
        vertex_alpha: (terrain || layered) && code == 1,
        mask_texture: if terrain && code == 2 {
            m.get("TEXTUREMASK_NAME").and_then(|v| texture_path(g, v))
        } else {
            None
        },
        mask_index: (layered && code == 2).then_some(data as usize),
        water: water_color,
        water_scale,
        water_reflection: water && yes(m.get("REALREFLECTION")),
        water_opacity: color_byte("WATERCOLOR_A", 128) as u8,
        sunflower: yes(m.get("SUNFLOWER")),
        ignore_light: yes(m.get("IGNORELIGHTING")),
        scale,
    }
}
fn lightmaps(g: &GameRoot, rel: &str) -> Vec<Vec<u8>> {
    let p = g.0.join("CACHE").join(Path::new(rel).with_extension("dat"));
    let Ok(b) = fs::read(p) else { return vec![] };
    if u16(&b, 0).ok() != Some(0x8796) {
        return vec![];
    }
    let mut out = vec![];
    for i in 0..500 {
        let p = 2 + i * 8;
        let Ok(o) = u32(&b, p) else { break };
        let Ok(n) = u32(&b, p + 4) else { break };
        if n == 0 {
            break;
        }
        if let Ok(data) = chunk(&b, o as usize, n as usize).and_then(unpack) {
            out.push(data)
        } else {
            out.push(vec![])
        }
    }
    out
}
/// Decode the native SZ parameter buffer of each placed entity in LV2 section 0x24.
fn entities(raw: &[u8]) -> io::Result<Vec<PlacedEntity>> {
    let o = u32(raw, 0x24)? as usize;
    let n = u32(raw, o)? as usize;
    let d = unpack(chunk(raw, o + 4, n)?)?;
    let count = u32(&d, 0)? as usize;
    if count > 100_000 {
        return Err(bad("LV2 entity count"));
    }
    let mut p = 4;
    let mut result = Vec::with_capacity(count);
    for _ in 0..count {
        let cls = u32(&d, p)?;
        let sz = u32(&d, p + 4)? as usize;
        p += 8;
        let b = chunk(&d, p, sz)?;
        p += sz;
        if b.get(..2) != Some(b"SZ") {
            continue;
        }
        let count = u16(b, 6)? as usize;
        let mut e = PlacedEntity {
            pid: 0,
            smid: 0,
            class: String::from_utf8_lossy(&cls.to_be_bytes()).into_owned(),
            sid: 0,
            lod_sid: 0,
            model: String::new(),
            origin: [0.; 3],
            angles: [0.; 3],
            scale: [1.; 3],
            cell_yaw: 0.,
            layer: 0,
            condition: String::new(),
        };
        let mut has_origin = false;
        let mut fallback_sid = 0;
        for i in 0..count {
            let at = 14 + i * 7;
            let no = u16(b, at)? as usize;
            let off = u16(b, at + 2)? as usize;
            let ty = *b.get(at + 6).ok_or_else(|| bad("SZ field"))?;
            let tail = b.get(no..).ok_or_else(|| bad("SZ name offset"))?;
            let name = cp(&tail[..tail.iter().position(|v| *v == 0).unwrap_or(tail.len())]);
            let vec3 = || -> io::Result<[f32; 3]> {
                Ok([f32(b, off)?, f32(b, off + 4)?, f32(b, off + 8)?])
            };
            let st = || -> io::Result<String> {
                let s = b.get(off..).ok_or_else(|| bad("SZ string offset"))?;
                Ok(cp(&s[..s
                    .iter()
                    .take(256)
                    .position(|v| *v == 0)
                    .unwrap_or(s.len().min(256))]))
            };
            match (name.as_str(), ty) {
                ("pid", 1) => e.pid = u32(b, off)?,
                ("Scenary ID", 1) => e.sid = u32(b, off)?,
                ("sid", 1) => fallback_sid = u32(b, off)?,
                ("Model File", 7) => e.model = st()?,
                ("the origin", 3) => {
                    e.origin = vec3()?.map(|v| v / 100.);
                    has_origin = true
                }
                ("the angles", 3) => e.angles = vec3()?,
                ("Scale", 3) => e.scale = vec3()?,
                ("Layer", 1) => e.layer = u32(b, off)? as i32,
                ("CreateOnCondition" | "CreateOnLocations", 7) => {
                    let text = st()?;
                    if !text.is_empty() {
                        e.condition.push_str(&text);
                    }
                }
                _ => {}
            }
        }
        e.lod_sid = fallback_sid;
        if has_origin
            && e.origin
                .iter()
                .chain(e.angles.iter())
                .chain(e.scale.iter())
                .all(|v| v.is_finite())
        {
            result.push(e)
        }
    }
    if p != d.len() {
        return Err(bad("LV2 entity stream size mismatch"));
    }
    Ok(result)
}
fn masks(raw: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let o = u32(raw, 0x54)? as usize;
    let count = *raw.get(o).ok_or_else(|| bad("LV2 mask offset"))? as usize;
    let mut pos = o + 1;
    let mut out = vec![];
    for _ in 0..count {
        let sz = u32(raw, pos)? as usize;
        pos += 4;
        out.push(unpack(chunk(raw, pos, sz)?)?);
        pos += sz;
    }
    Ok(out)
}
pub fn load_level(g: &GameRoot, rel: &str) -> io::Result<MeshScene> {
    if !safe_relative(rel) || !rel.to_ascii_lowercase().starts_with("lev/") {
        return Err(bad("Only original LV2 under lev/"));
    }
    let raw = fs::read(g.0.join(rel))?;
    if u16(&raw, 0)? != 0x3256 || u16(&raw, 2)? != 19 {
        return Err(bad("Not LV2 v19"));
    }
    let mo = u32(&raw, 0x14)? as usize;
    let mat_end = u32(&raw, 0x18)? as usize;
    let mut pos = mo + 4;
    let n = u32(&raw, mo)? as usize;
    if n > 20000 || mat_end > raw.len() {
        return Err(bad("materials table"));
    }
    let mut names = vec![];
    for _ in 0..n {
        let l = u16(&raw, pos)? as usize;
        pos += 2;
        let b = chunk(&raw, pos, l)?;
        names.push(cp(b).trim_end_matches('\0').to_string());
        pos += l;
    }
    if pos > mat_end {
        return Err(bad("materials beyond section"));
    }
    let o = u32(&raw, 0x48)? as usize;
    let count = *raw.get(o).ok_or_else(|| bad("mesh offset"))? as usize;
    let mut p = o + 2;
    let mut groups = BTreeMap::new();
    for _ in 0..count {
        let sz = u32(&raw, p)? as usize;
        p += 4;
        let blob = chunk(&raw, p, sz)?;
        if u32(blob, 4)? as usize != sz {
            return Err(bad("Mesh compressed length"));
        }
        parse_mesh(&unpack(blob)?, &mut groups)?;
        p += sz;
    }
    let mut idx = HashMap::new();
    index_materials(&g.0, &g.0.join("materials"), &mut idx);
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    let mut vertices = 0;
    let mut triangles = 0;
    let mut missing = 0;
    let mut batches = vec![];
    for (GroupKey(mat, lm, code, data), (mut v, i, time_colors)) in groups {
        let name = if mat >= 0 {
            names
                .get(mat as usize)
                .map(|s| s.as_str())
                .unwrap_or("UNKNOWN")
        } else {
            "UNKNOWN"
        };
        let m = material(g, &idx, name, code, data);
        if m.texture.is_none() {
            missing += 1
        }
        for v in &mut v {
            for k in 0..3 {
                lo[k] = lo[k].min(v.position[k]);
                hi[k] = hi[k].max(v.position[k]);
            }
            v.uv[0] *= m.scale[0];
            v.uv[1] *= m.scale[1];
            // Water textures are reflection/detail maps, not a cutout diffuse surface.
            if let Some(color) = m.water {
                v.color = color;
                v.uv = [
                    v.position[0] / m.water_scale[0],
                    v.position[2] / m.water_scale[1],
                ];
            }
        }
        vertices += v.len();
        triangles += i.len() / 3;
        batches.push(Batch {
            material: m,
            lightmap: (lm != 65535).then_some(lm as usize),
            vertices: v,
            indices: i,
            time_colors,
        });
    }
    if batches.is_empty() {
        return Err(bad("LV2 has no render triangles"));
    }
    Ok(MeshScene {
        name: rel.to_string(),
        batches,
        lightmaps: lightmaps(g, rel),
        masks: masks(&raw)?,
        min: lo,
        max: hi,
        vertices,
        triangles,
        missing_mat: missing,
        cells: 1,
        entities: entities(&raw)?,
        grids: crate::lightgrid::Grid::from_lv2(&raw)
            .ok()
            .map(|grid| crate::lightgrid::CellGrid {
                offset: [0.; 3],
                yaw: 0.,
                grid,
            })
            .into_iter()
            .collect(),
    })
}
/// Assemble the actual nearby WORLD.MAP cells in a local origin centered on the selected cell.
/// The original coordinate system is LH (X is mirrored only for the Godot comparison).
pub fn place_cell(p: [f32; 3], cell: &crate::asset::Cell, center: &crate::asset::Cell) -> [f32; 3] {
    let angle = (cell.rotation % 4) as f32 * std::f32::consts::FRAC_PI_2;
    let (sn, cs) = angle.sin_cos();
    [
        p[0] * cs + p[2] * sn + (cell.col as i32 - center.col as i32) as f32 * 200.,
        p[1] + (cell.height.unwrap_or(0) as i32 - center.height.unwrap_or(0) as i32) as f32 * 73.,
        -p[0] * sn + p[2] * cs + (cell.row as i32 - center.row as i32) as f32 * 200.,
    ]
}
pub fn load_region(
    g: &GameRoot,
    cells: &[crate::asset::Cell],
    smid: u16,
    radius: u16,
) -> io::Result<MeshScene> {
    let center = cells
        .iter()
        .find(|c| c.smid == smid)
        .ok_or_else(|| bad("SMID not found"))?;
    let mut result = MeshScene {
        name: format!("SMID {} | {}:{}", smid, center.col, center.row),
        batches: vec![],
        lightmaps: vec![],
        masks: vec![],
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
        vertices: 0,
        triangles: 0,
        missing_mat: 0,
        cells: 0,
        entities: vec![],
        grids: vec![],
    };
    for cell in cells.iter().filter(|c| {
        c.col.abs_diff(center.col) <= radius.min(1)
            && c.row.abs_diff(center.row) <= radius.min(1)
            && !c.level.is_empty()
    }) {
        let rel = format!("lev/{}", cell.level.replace('\\', "/"));
        let mut mesh = load_level(g, &rel)?;
        let lm_offset = result.lightmaps.len();
        let mask_offset = result.masks.len();
        let mask_count = mesh.masks.len();
        let lm_count = mesh.lightmaps.len();
        for b in &mut mesh.batches {
            b.lightmap = b.lightmap.filter(|i| *i < lm_count).map(|i| i + lm_offset);
            b.material.mask_index = b
                .material
                .mask_index
                .filter(|_| mask_count > 0)
                .map(|i| mask_offset + i.min(mask_count - 1));
            for v in &mut b.vertices {
                v.position = place_cell(v.position, cell, center);
                if b.material.water.is_some() {
                    v.uv = [
                        v.position[0] / b.material.water_scale[0],
                        v.position[2] / b.material.water_scale[1],
                    ];
                }
                for i in 0..3 {
                    result.min[i] = result.min[i].min(v.position[i]);
                    result.max[i] = result.max[i].max(v.position[i]);
                }
            }
        }
        result.vertices += mesh.vertices;
        result.triangles += mesh.triangles;
        result.missing_mat += mesh.missing_mat;
        result.cells += 1;
        result.lightmaps.append(&mut mesh.lightmaps);
        result.masks.append(&mut mesh.masks);
        result.batches.append(&mut mesh.batches);
        for mut grid in mesh.grids {
            grid.offset = place_cell([0.; 3], cell, center);
            grid.yaw = cell.rotation as f32 * std::f32::consts::FRAC_PI_2;
            result.grids.push(grid);
        }
        for mut e in mesh.entities {
            e.origin = place_cell(e.origin, cell, center);
            e.cell_yaw = cell.rotation as f32 * std::f32::consts::FRAC_PI_2;
            e.smid = cell.smid;
            result.entities.push(e);
        }
    }
    if result.cells == 0 {
        return Err(bad("Empty region"));
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_colors_preserve_original_streams_and_alpha() {
        let c = TimeColor::from_streams(Some(0x11aabbcc), Some(0x44010203));
        assert_eq!(c.day, Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(c.night, Some([1, 2, 3]));
        assert_eq!(c.blend([1.; 3], [0.; 3], 0x44aabbcc, true), 0x44aabbcc);
        assert_eq!(c.blend([0.; 3], [1.; 3], 0x44aabbcc, false), 0x44010203);
        assert_eq!(
            TimeColor::from_streams(None, Some(0x77010203))
                .blend([1.; 3], [0.; 3], 0x77ff0000, true),
            0x77000000
        );
        assert_eq!(
            TimeColor::default().blend([1.; 3], [0.; 3], 0x11000000, true),
            0x11000000
        );
        assert_eq!(
            TimeColor::default().blend([0.; 3], [1.; 3], 0x11000000, false),
            0x11ffffff
        );
        assert_eq!(std::mem::size_of::<Vertex>(), 52); // GPU vertex ABI unchanged
    }
    #[test]
    fn merged_lv2_parts_keep_color_pair_per_vertex() {
        let mut d = vec![0u8; 8];
        d[4..6].copy_from_slice(&2u16.to_le_bytes()); // two render parts
        d[6..8].copy_from_slice(&1u16.to_le_bytes()); // LOD0 only
        for both in [true, false] {
            let mut h = [0u8; 34];
            h[4..6].copy_from_slice(&65535u16.to_le_bytes());
            h[11..13].copy_from_slice(&3u16.to_le_bytes());
            h[13..15].copy_from_slice(&1u16.to_le_bytes());
            let mask = if both { 0x61u32 } else { 0x41u32 };
            h[30..34].copy_from_slice(&mask.to_le_bytes());
            d.extend(h);
            for f in [0u16, 1, 2] {
                d.extend(f.to_le_bytes());
            }
            for p in [[0f32, 0., 0.], [100., 0., 0.], [0., 0., 100.]] {
                for x in p {
                    d.extend(x.to_le_bytes());
                }
            }
            if both {
                for _ in 0..3 {
                    d.extend(0x11aabbccu32.to_le_bytes());
                }
            }
            for _ in 0..3 {
                d.extend(0x77010203u32.to_le_bytes());
            }
        }
        let mut groups = BTreeMap::new();
        parse_mesh(&d, &mut groups).unwrap();
        assert_eq!(groups.len(), 1);
        let (vertices, indices, colors) = groups.into_values().next().unwrap();
        assert_eq!(vertices.len(), 6);
        assert_eq!(colors.len(), 6);
        assert_eq!(indices, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(vertices[0].color, 0x77aabbcc);
        assert_eq!(colors[0].day, Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(colors[0].night, Some([1, 2, 3]));
        assert_eq!(vertices[3].color, 0x77010203);
        assert_eq!(colors[3].day, None);
        assert_eq!(colors[3].night, Some([1, 2, 3]));
    }
    #[test]
    fn raw_block() {
        let mut b = 3u32.to_le_bytes().to_vec();
        b.extend(11u32.to_le_bytes());
        b.extend([1, 2, 3]);
        assert_eq!(unpack(&b).unwrap(), [1, 2, 3]);
    }
    #[test]
    fn corrupted() {
        assert!(unpack(&[0; 7]).is_err());
    }
}

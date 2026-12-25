//! Native DETAILOBJECTS: resource.qrc style 13/1, LV2 section 0x44 with 1m cells
//! and its own indexed height triangles in 5m blocks. No new game assets.
use crate::{
    asset::GameRoot,
    model::{self, ActorModel},
    world::{self, Batch, MeshScene, TimeColor},
};
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::PathBuf,
};
fn bad(s: &str) -> io::Error {
    io::Error::other(s)
}
fn bytes(d: &[u8], p: usize, n: usize) -> io::Result<&[u8]> {
    d.get(p..p.checked_add(n).ok_or_else(|| bad("detail overflow"))?)
        .ok_or_else(|| bad("detail truncated"))
}
fn u16at(d: &[u8], p: usize) -> io::Result<u16> {
    Ok(u16::from_le_bytes(bytes(d, p, 2)?.try_into().unwrap()))
}
fn u32at(d: &[u8], p: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(bytes(d, p, 4)?.try_into().unwrap()))
}
fn f32at(d: &[u8], p: usize) -> io::Result<f32> {
    Ok(f32::from_bits(u32at(d, p)?))
}
#[derive(Clone, Debug)]
pub struct Grid {
    pub offset: [f32; 3],
    pub yaw: f32,
    pub origin: [f32; 2],
    pub nx: usize,
    pub nz: usize,
    cells: Vec<u8>,
    colors: Vec<[u16; 2]>,
    blocks: Vec<u16>,
    triangles: Vec<[[f32; 3]; 3]>,
}
impl Grid {
    pub fn from_lv2(raw: &[u8]) -> io::Result<Self> {
        let off = u32at(raw, 0x44)? as usize;
        if off == 0 {
            return Err(bad("no detail grid"));
        }
        let size = u32at(raw, off)? as usize;
        Self::parse(&world::unpack(bytes(raw, off + 4, size)?)?)
    }
    fn parse(d: &[u8]) -> io::Result<Self> {
        let origin = [f32at(d, 0)? / 100., f32at(d, 4)? / 100.];
        let nx = u16at(d, 8)? as usize;
        let nz = u16at(d, 10)? as usize;
        if nx == 0 || nz == 0 || nx > 1024 || nz > 1024 || origin.iter().any(|v| !v.is_finite()) {
            return Err(bad("detail grid dimensions"));
        }
        let n = nx * nz;
        let cells = bytes(d, 12, n)?.to_vec();
        let mut colors = Vec::with_capacity(n);
        for i in 0..n {
            colors.push([u16at(d, 12 + n + i * 4)?, u16at(d, 14 + n + i * 4)?]);
        }
        let start = 12 + n * 5;
        let nb = nx.div_ceil(5) * nz.div_ceil(5);
        let mut blocks = Vec::with_capacity(nb + 1);
        for i in 0..=nb {
            blocks.push(u16at(d, start + i * 2)?)
        }
        if blocks.first() != Some(&0) || blocks.windows(2).any(|p| p[0] > p[1]) {
            return Err(bad("detail height index"));
        }
        let count = *blocks.last().unwrap() as usize;
        let start = start + (nb + 1) * 2;
        bytes(d, start, count * 36)?;
        let mut triangles = Vec::with_capacity(count);
        for i in 0..count {
            let mut tri = [[0.; 3]; 3];
            for j in 0..3 {
                for k in 0..3 {
                    tri[j][k] = f32at(d, start + i * 36 + j * 12 + k * 4)? / 100.;
                }
            }
            if tri.iter().flatten().any(|v| !v.is_finite()) {
                return Err(bad("detail triangle nonfinite"));
            }
            triangles.push(tri);
        }
        Ok(Self {
            offset: [0.; 3],
            yaw: 0.,
            origin,
            nx,
            nz,
            cells,
            colors,
            blocks,
            triangles,
        })
    }
    pub fn nearest_style_position(&self, id: u8, near: [f32; 3]) -> Option<[f32; 3]> {
        let local = self.local(near);
        let mut best = f32::INFINITY;
        let mut result = None;
        for (i, b) in self.cells.iter().enumerate() {
            if b & 31 != id {
                continue;
            }
            let x = self.origin[0] + (i % self.nx) as f32 + 0.5;
            let z = self.origin[1] + (i / self.nx) as f32 + 0.5;
            let dist = (x - local[0]).powi(2) + (z - local[1]).powi(2);
            if dist >= best {
                continue;
            }
            if let Some(y) = self.height(x, z) {
                best = dist;
                result = Some(self.world([x, y, z]));
            }
        }
        result
    }
    pub fn first_style_position(&self, id: u8) -> Option<[f32; 3]> {
        self.cells.iter().enumerate().find_map(|(i, b)| {
            if b & 31 != id {
                return None;
            }
            let x = self.origin[0] + (i % self.nx) as f32 + 0.5;
            let z = self.origin[1] + (i / self.nx) as f32 + 0.5;
            self.height(x, z).map(|y| self.world([x, y, z]))
        })
    }
    pub fn active_cells(&self) -> usize {
        self.cells.iter().filter(|v| **v & 31 != 0).count()
    }
    pub fn height(&self, x: f32, z: f32) -> Option<f32> {
        let ix = (x - self.origin[0]).floor() as isize;
        let iz = (z - self.origin[1]).floor() as isize;
        if ix < 0 || iz < 0 || ix as usize >= self.nx || iz as usize >= self.nz {
            return None;
        }
        let i = (iz as usize / 5) * self.nx.div_ceil(5) + ix as usize / 5;
        let start = self.blocks[i] as usize;
        let end = self.blocks[i + 1] as usize;
        self.triangles[start..end]
            .iter()
            .filter_map(|t| {
                let [a, b, c] = *t;
                let det = (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0]);
                if det.abs() < 1e-8 {
                    return None;
                }
                let u = ((x - a[0]) * (c[2] - a[2]) - (z - a[2]) * (c[0] - a[0])) / det;
                let v = ((b[0] - a[0]) * (z - a[2]) - (b[2] - a[2]) * (x - a[0])) / det;
                (u >= -0.0001 && v >= -0.0001 && u + v <= 1.0001)
                    .then_some(a[1] + u * (b[1] - a[1]) + v * (c[1] - a[1]))
            })
            .max_by(f32::total_cmp)
    }
    fn local(&self, p: [f32; 3]) -> [f32; 2] {
        let (sn, cs) = self.yaw.sin_cos();
        let x = p[0] - self.offset[0];
        let z = p[2] - self.offset[2];
        [x * cs - z * sn, x * sn + z * cs]
    }
    fn world(&self, p: [f32; 3]) -> [f32; 3] {
        let (sn, cs) = self.yaw.sin_cos();
        [
            p[0] * cs + p[2] * sn + self.offset[0],
            p[1] + self.offset[1],
            -p[0] * sn + p[2] * cs + self.offset[2],
        ]
    }
}
#[derive(Clone, Debug)]
struct Variant {
    rf2: String,
    weight: u8,
    min: u8,
    max: u8,
}
#[derive(Clone, Debug)]
struct Style {
    base: u8,
    variants: Vec<Variant>,
    table: [u8; 99],
}
fn styles(game: &GameRoot) -> io::Result<Vec<Option<Style>>> {
    let d = fs::read(game.0.join("resource.qrc"))?;
    let off = u32at(&d, 0x10 + 8 * 13)? as usize;
    let n = u32at(&d, 0x14 + 8 * 13)? as usize;
    if n > 10000 {
        return Err(bad("detail QRC index"));
    }
    let mut raw = None;
    for i in 0..n {
        let p = off
            .checked_add(i * 12)
            .ok_or_else(|| bad("detail QRC offset"))?;
        if u32at(&d, p)? == 1 {
            raw = Some(bytes(
                &d,
                u32at(&d, p + 4)? as usize,
                u32at(&d, p + 8)? as usize,
            )?);
            break;
        }
    }
    let raw = raw.ok_or_else(|| bad("detail style resource missing"))?;
    if raw.first() != Some(&2) {
        return Err(bad("detail style version"));
    }
    let mut res = vec![None];
    for i in 0..32 {
        let s = bytes(raw, 1 + i * 741, 741)?;
        let mut variants = vec![];
        for j in 0..10 {
            let v = bytes(s, 21 + j * 72, 72)?;
            if v[69] == 0 {
                continue;
            }
            let end = v[..69].iter().position(|c| *c == 0).unwrap_or(69);
            let name = encoding_rs::WINDOWS_1251
                .decode(&v[..end])
                .0
                .trim()
                .replace('\\', "/");
            if model::model_string(&name).is_none() {
                continue;
            }
            variants.push(Variant {
                rf2: name,
                weight: v[69],
                min: v[70],
                max: v[71],
            });
        }
        if variants.is_empty() {
            res.push(None);
            continue;
        }
        let total = variants.iter().map(|v| v.weight as u32).sum::<u32>() as f32;
        let mut table = [0u8; 99];
        let mut prev = 0.;
        for (i, v) in variants.iter().enumerate() {
            let next = prev + v.weight as f32 / total * 100.;
            for j in (prev + 0.5).floor() as usize..((next + 0.5).floor() as usize).min(99) {
                table[j] = i as u8
            }
            prev = next;
        }
        res.push(Some(Style {
            base: s[0],
            variants,
            table,
        }));
    }
    Ok(res)
}
fn rand(u: &mut u32) -> f32 {
    *u = u.wrapping_mul(0x15b).wrapping_add(0x337);
    (*u & 65535) as f32 / 65536.
}
fn choices() -> [[[f32; 2]; 25]; 10] {
    let mut u = 12345u32;
    let mut sets = [[[0.; 2]; 25]; 10];
    for set in &mut sets {
        for k in 0..25 {
            let mut best = f32::NEG_INFINITY;
            for _ in 0..10 {
                rand(&mut u);
                let p = [(u & 255) as f32 / 256., ((u >> 8) & 255) as f32 / 256.];
                let mut d = 1000.;
                for q in &set[..k] {
                    let a = (p[0] - q[0]).abs();
                    let b = (p[1] - q[1]).abs();
                    let dist = a.min(1. - a).powi(2) + b.min(1. - b).powi(2);
                    if dist < d {
                        d = dist
                    }
                }
                if d > best {
                    best = d;
                    set[k] = p;
                }
            }
        }
    }
    sets
}
fn rgb565(c: u16) -> [u8; 3] {
    [
        (((c >> 11) & 31) as u32 * 255 / 31) as u8,
        (((c >> 5) & 63) as u32 * 255 / 63) as u8,
        ((c & 31) as u32 * 255 / 31) as u8,
    ]
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub density: f32,
    pub radius: f32,
    pub disable_popup: bool,
}
impl Settings {
    // SDK GAME.INI [Game]: GrassDensity=1, GrassRadius=1 (60 m), popup enabled.
    pub const SDK_FULL: Self = Self {
        density: 1.,
        radius: 60.,
        disable_popup: false,
    };
    fn load(game: &GameRoot) -> Self {
        let mut cfg = Self {
            density: 0.25,
            radius: 15.,
            disable_popup: false,
        };
        if let Ok(d) = fs::read(game.0.join("GAME.INI")) {
            let t = encoding_rs::WINDOWS_1251.decode(&d).0;
            let mut game = false;
            for l in t.lines() {
                let l = l.trim();
                if l.starts_with('[') {
                    game = l.eq_ignore_ascii_case("[Game]");
                    continue;
                }
                if !game {
                    continue;
                }
                if let Some((a, b)) = l.split_once('=') {
                    if let Ok(v) = b.trim().parse::<f32>() {
                        if !v.is_finite() {
                            continue;
                        }
                        match a.trim().to_ascii_lowercase().as_str() {
                            "grassdensity" => cfg.density = v.clamp(0., 1.),
                            "grassradius" => cfg.radius = (v.clamp(0., 1.) * 60.).round(),
                            "detail_objects_disable_popup" => cfg.disable_popup = v != 0.,
                            _ => {}
                        }
                    }
                }
            }
        }
        cfg
    }
}
pub struct Runtime {
    grids: Vec<Grid>,
    styles: Vec<Option<Style>>,
    models: HashMap<String, MeshScene>,
    points: [[[f32; 2]; 25]; 10],
    pub settings: Settings,
    installed_settings: Settings,
    last: Option<([f32; 2], [f32; 3], [f32; 3])>,
    pub instances: usize,
    pub triangles: usize,
    pub capped: bool,
}
const MAX_VERTICES: usize = 350_000; // bounded GPU rebuild on low-end hardware; nearest detail cells first
impl Runtime {
    pub fn new(
        game: &GameRoot,
        grids: Vec<Grid>,
        index: &HashMap<String, PathBuf>,
    ) -> io::Result<Self> {
        let styles = styles(game)?;
        let mut models = HashMap::new();
        for style in styles.iter().flatten() {
            for v in &style.variants {
                let key = v.rf2.to_ascii_lowercase();
                if models.contains_key(&key) {
                    continue;
                }
                if let Some(source) = model::model_string(&v.rf2) {
                    if let Ok(m) = ActorModel::load_indexed(game, source, index) {
                        models.insert(key, m.mesh);
                    }
                }
            }
        }
        let installed_settings = Settings::load(game);
        Ok(Self {
            grids,
            styles,
            models,
            points: choices(),
            settings: installed_settings,
            installed_settings,
            last: None,
            instances: 0,
            triangles: 0,
            capped: false,
        })
    }
    /// Change the visible native cell set while keeping decoded detail styles and RF2 models.
    /// A rebuild is required even if the camera remains at exactly the same position.
    pub fn replace_grids(&mut self, grids: Vec<Grid>) {
        self.grids = grids;
        self.last = None;
        self.instances = 0;
        self.triangles = 0;
        self.capped = false;
    }
    pub fn full_quality(&mut self, full: bool) {
        let settings = if full {
            Settings::SDK_FULL
        } else {
            Settings {
                density: self.installed_settings.density.min(0.25),
                radius: self.installed_settings.radius.min(15.),
                disable_popup: self.installed_settings.disable_popup,
            }
        };
        if self.settings != settings {
            self.settings = settings;
            self.last = None;
        }
    }
    pub fn build(&mut self, eye: [f32; 3], day: [f32; 3], night: [f32; 3]) -> Option<MeshScene> {
        if let Some((p, d, n)) = self.last {
            if (eye[0] - p[0]).hypot(eye[2] - p[1]) < 0.7 && day == d && night == n {
                return None;
            }
        }
        self.last = Some(([eye[0], eye[2]], day, night));
        self.instances = 0;
        self.triangles = 0;
        self.capped = false;
        let radius = self.settings.radius;
        let mut candidates = vec![];
        if radius > 0. && self.settings.density > 0. {
            for (gi, g) in self.grids.iter().enumerate() {
                let [x, z] = g.local(eye);
                let cx = (x - g.origin[0]).floor() as isize;
                let cz = (z - g.origin[1]).floor() as isize;
                let r = radius.ceil() as isize;
                for iz in (cz - r).max(0)..(cz + r + 1).min(g.nz as isize) {
                    for ix in (cx - r).max(0)..(cx + r + 1).min(g.nx as isize) {
                        let i = iz as usize * g.nx + ix as usize;
                        let style = (g.cells[i] & 31) as usize;
                        if self.styles.get(style).and_then(|v| v.as_ref()).is_none() {
                            continue;
                        }
                        let dist = (g.origin[0] + ix as f32 - x).hypot(g.origin[1] + iz as f32 - z);
                        if dist <= radius {
                            candidates.push((dist, gi, ix as usize, iz as usize));
                        }
                    }
                }
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut batches: BTreeMap<(String, Option<PathBuf>), Batch> = BTreeMap::new();
        let mut vertices = 0usize;
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        'cells: for (dist, gi, ix, iz) in candidates {
            let g = &self.grids[gi];
            let i = iz * g.nx + ix;
            let raw = g.cells[i];
            let style = self.styles[(raw & 31) as usize].as_ref().unwrap();
            let [dc, nc] = g.colors[i];
            let tc = TimeColor {
                day: Some(rgb565(dc)),
                night: Some(rgb565(nc)),
            };
            let color = tc.blend(day, night, 0xff000000, false);
            let countfade = if self.settings.disable_popup {
                1.
            } else {
                (1. - ((dist - radius * 2. / 3.) / (radius / 3.).max(0.01)).max(0.)).clamp(0., 1.)
            };
            let scalefade = if self.settings.disable_popup {
                1.
            } else {
                (1. - ((dist - radius * 0.4) / (radius * 0.6).max(0.01)).max(0.)).clamp(0., 1.)
            };
            let mut u = ((ix as u32 + 1).wrapping_mul(iz as u32 + 1))
                .wrapping_mul(0xc33)
                .wrapping_add(0x337);
            let want = style.base as f32
                * ((raw >> 5) + 1) as f32
                * self.settings.density
                * 0.125
                * countfade;
            let count =
                want.floor() as usize + usize::from(((u & 65535) as f32 / 65536.) < want.fract());
            let mut counts = vec![0usize; style.variants.len()];
            for _ in 0..count {
                let pick = (rand(&mut u) * 99.).round().min(98.) as usize;
                counts[style.table[pick] as usize] += 1;
            }
            let pset = (rand(&mut u) * 9.).round() as usize;
            let mut k = 0;
            for (j, v) in style.variants.iter().enumerate() {
                for _ in 0..counts[j] {
                    let yaw = (rand(&mut u) * 9.).round() * std::f32::consts::TAU / 10. + g.yaw;
                    let ss = (v.min as f32 + (v.max as f32 - v.min as f32) * rand(&mut u))
                        * 0.01
                        * scalefade;
                    let p = self.points[pset][k % 25];
                    k += 1;
                    let x = g.origin[0] + ix as f32 + p[0];
                    let z = g.origin[1] + iz as f32 + p[1];
                    let Some(y) = g.height(x, z) else { continue };
                    let origin = g.world([x, y, z]);
                    let Some(model) = self.models.get(&v.rf2.to_ascii_lowercase()) else {
                        continue;
                    };
                    if vertices + model.vertices > MAX_VERTICES {
                        self.capped = true;
                        break 'cells;
                    }
                    let (sn, cs) = yaw.sin_cos();
                    for src in &model.batches {
                        let key = (src.material.name.clone(), src.material.texture.clone());
                        let dest = batches.entry(key).or_insert_with(|| Batch {
                            material: src.material.clone(),
                            lightmap: None,
                            vertices: vec![],
                            indices: vec![],
                            time_colors: vec![],
                        });
                        let base = dest.vertices.len() as u32;
                        for vertex in &src.vertices {
                            let mut w = *vertex;
                            let [x, y, z] = w.position;
                            let [nx, ny, nz] = w.normal;
                            w.position = [
                                origin[0] + (x * cs + z * sn) * ss,
                                origin[1] + y * ss,
                                origin[2] + (-x * sn + z * cs) * ss,
                            ];
                            w.normal = [nx * cs + nz * sn, ny, -nx * sn + nz * cs];
                            w.color = color;
                            w.mask_uv = [
                                if v.rf2.to_ascii_lowercase().starts_with("nature/grass/sts_") {
                                    (y - model.min[1]).max(0.) * ss
                                } else {
                                    0.
                                },
                                0.,
                            ];
                            for j in 0..3 {
                                low[j] = low[j].min(w.position[j]);
                                high[j] = high[j].max(w.position[j]);
                            }
                            dest.vertices.push(w);
                            dest.time_colors.push(tc);
                        }
                        dest.indices.extend(src.indices.iter().map(|i| i + base));
                        vertices += src.vertices.len();
                        self.triangles += src.indices.len() / 3;
                    }
                    self.instances += 1;
                }
            }
        }
        if vertices == 0 {
            low = [0.; 3];
            high = [0.; 3];
        }
        Some(MeshScene {
            name: "Original DETAILOBJECTS".into(),
            batches: batches.into_values().collect(),
            lightmaps: vec![],
            masks: vec![],
            min: low,
            max: high,
            vertices,
            triangles: self.triangles,
            missing_mat: 0,
            cells: 0,
            entities: vec![],
            grids: vec![],
            detail_grids: vec![],
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexed_native_height() {
        let mut d = vec![];
        for v in [0f32, 0f32] {
            d.extend(v.to_le_bytes());
        }
        d.extend(1u16.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.push(1);
        d.extend(0xffffu16.to_le_bytes());
        d.extend(0u16.to_le_bytes());
        d.extend(0u16.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        for v in [0., 100., 0., 100., 200., 0., 0., 100., 100.] {
            d.extend((v as f32).to_le_bytes());
        }
        let g = Grid::parse(&d).unwrap();
        assert_eq!(g.active_cells(), 1);
        assert!((g.height(0.2, 0.3).unwrap() - 1.2).abs() < 0.00001);
        assert!(g.height(0.9, 0.9).is_none());
        assert!(Grid::parse(&d[..d.len() - 1]).is_err());
    }
    #[test]
    fn deterministic_native_points() {
        let a = choices();
        assert_eq!(a, choices());
        assert!(a.iter().flatten().flatten().all(|v| *v >= 0. && *v < 1.));
    }
}

//! Original Vital LV2 local light-grid samples, section 0x60; day/night interpolation.
use std::io;
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn u16(b: &[u8], p: usize) -> io::Result<u16> {
    b.get(p..p + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("lightgrid u16"))
}
fn u32(b: &[u8], p: usize) -> io::Result<u32> {
    b.get(p..p + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("lightgrid u32"))
}
fn f(b: &[u8], p: usize) -> io::Result<f32> {
    Ok(f32::from_bits(u32(b, p)?))
}
fn rgb(v: u16) -> [f32; 3] {
    [
        ((v >> 11) as u32 * 255 + 15) as f32 / 31.,
        (((v >> 5) & 63) as u32 * 255 + 31) as f32 / 63.,
        ((v & 31) as u32 * 255 + 15) as f32 / 31.,
    ]
    .map(|v| v.floor() / 255.)
}
fn direction(phi: u8, th: u8) -> [f32; 3] {
    let p = phi as f32 * 0.024639942 - 3.1415925;
    let t = th as f32 * 0.012319971;
    [p.cos() * t.sin(), p.sin() * t.sin(), t.cos()]
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub ambient: [f32; 3],
    pub direct: [f32; 3],
    pub direction: [f32; 3],
}
impl Sample {
    fn lerp(self, b: Self, t: f32) -> Self {
        let lerp = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] * (1. - t) + b[i] * t);
        Self {
            ambient: lerp(self.ambient, b.ambient),
            direct: lerp(self.direct, b.direct),
            direction: lerp(self.direction, b.direction),
        }
    }
    pub fn contrast(self, k: f32) -> Self {
        let k = k.clamp(0., 1.);
        Self {
            ambient: self.ambient.map(|v| v * (1. - k)),
            direct: std::array::from_fn(|i| (self.direct[i] + self.ambient[i] * k).min(1.)),
            direction: self.direction,
        }
    }
}
/// The two baked light records, before time-of-day modulation and contrast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightPair {
    pub day: Sample,
    pub night: Sample,
}
impl LightPair {
    fn lerp(self, b: Self, t: f32) -> Self {
        Self {
            day: self.day.lerp(b.day, t),
            night: self.night.lerp(b.night, t),
        }
    }
    /// DX8RENDER/vital light-grid formula (ref. bp-lua/tools/lv2/lightgrid.py):
    /// both baked samples multiplied by their own original RGB modulation, then
    /// direction weighted by modulated ambient and direct luminance, normalized.
    pub fn blend(self, day_mod: [f32; 3], night_mod: [f32; 3]) -> Sample {
        let scale = |rgb: [f32; 3], m: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|i| rgb[i] * m[i].clamp(0., 1.))
        };
        let da = scale(self.day.ambient, day_mod);
        let dd = scale(self.day.direct, day_mod);
        let na = scale(self.night.ambient, night_mod);
        let nd = scale(self.night.direct, night_mod);
        let weight = |a: [f32; 3], d: [f32; 3]| {
            a[0] * 0.3 + a[1] * 0.6 + a[2] * 0.1 + d[0] * 0.225 + d[1] * 0.45 + d[2] * 0.075
        };
        let wd = weight(da, dd);
        let wn = weight(na, nd);
        let direction: [f32; 3] =
            std::array::from_fn(|i| self.day.direction[i] * wd + self.night.direction[i] * wn);
        let length = direction.iter().map(|x| x * x).sum::<f32>().sqrt();
        let direction = if length.is_finite() && length > 1e-8 {
            direction.map(|v| v / length)
        } else {
            // Documented game fallback outside the grid / when the light is absent.
            let i = 1.0 / 3.0f32.sqrt();
            [i, -i, i]
        };
        Sample {
            ambient: std::array::from_fn(|i| (da[i] + na[i]).clamp(0., 1.)),
            direct: std::array::from_fn(|i| (dd[i] + nd[i]).clamp(0., 1.)),
            direction,
        }
        .contrast(0.2)
    }
}
#[derive(Clone, Debug)]
struct Record {
    x: u16,
    z: u16,
    w: u8,
    d: u8,
    y0: u8,
    y1: u8,
    pair: LightPair,
}
#[derive(Clone, Debug)]
pub struct Grid {
    x0: f32,
    z0: f32,
    nx: u16,
    nz: u16,
    ymin: f32,
    yrange: f32,
    cell: f32,
    records: Vec<Record>,
    bw: u16,
    bh: u16,
    block: u8,
    starts: Vec<u16>,
    refs: Vec<u16>,
}
impl Grid {
    pub fn read(data: &[u8]) -> io::Result<Self> {
        if data.first() != Some(&2) {
            return Err(bad("lightgrid version"));
        }
        let x0 = f(data, 1)?;
        let z0 = f(data, 5)?;
        let nx = u16(data, 9)?;
        let nz = u16(data, 11)?;
        let ymin = f(data, 13)?;
        let yrange = f(data, 17)?;
        let cell = f(data, 21)?;
        let count = u32(data, 25)? as usize;
        if count > 65535 || cell <= 0. || yrange <= 0. {
            return Err(bad("lightgrid bounds"));
        }
        let mut records = Vec::with_capacity(count);
        let mut p = 29;
        for _ in 0..count {
            let d = data.get(p..p + 20).ok_or_else(|| bad("lightgrid record"))?;
            records.push(Record {
                x: u16(d, 0)?,
                z: u16(d, 2)?,
                w: d[4],
                d: d[5],
                y0: d[6],
                y1: d[7],
                pair: LightPair {
                    day: Sample {
                        ambient: rgb(u16(d, 8)?),
                        direct: rgb(u16(d, 10)?),
                        direction: direction(d[12], d[13]),
                    },
                    night: Sample {
                        ambient: rgb(u16(d, 14)?),
                        direct: rgb(u16(d, 16)?),
                        direction: direction(d[18], d[19]),
                    },
                },
            });
            p += 20;
        }
        let bw = u16(data, p)?;
        let bh = u16(data, p + 2)?;
        let block = *data.get(p + 4).ok_or_else(|| bad("lightgrid block"))?;
        p += 5;
        if block == 0 || bw == 0 || bh == 0 || bw as usize * bh as usize > 65536 {
            return Err(bad("lightgrid blocks"));
        }
        let starts = (0..bw as usize * bh as usize + 1)
            .map(|i| u16(data, p + i * 2))
            .collect::<io::Result<Vec<_>>>()?;
        p += starts.len() * 2;
        if starts.windows(2).any(|s| s[1] < s[0]) {
            return Err(bad("lightgrid ref start"));
        }
        let refs = (0..*starts.last().unwrap() as usize)
            .map(|i| u16(data, p + i * 2))
            .collect::<io::Result<Vec<_>>>()?;
        if refs.iter().any(|i| *i as usize >= records.len()) {
            return Err(bad("lightgrid ref"));
        }
        Ok(Self {
            x0,
            z0,
            nx,
            nz,
            ymin,
            yrange,
            cell,
            records,
            bw,
            bh,
            block,
            starts,
            refs,
        })
    }
    pub fn from_lv2(raw: &[u8]) -> io::Result<Self> {
        let p = u32(raw, 0x60)? as usize;
        let n = u32(raw, p)? as usize;
        let b = raw
            .get(p + 4..p + 4 + n)
            .ok_or_else(|| bad("lightgrid packed section"))?;
        Self::read(&crate::world::unpack(b)?)
    }
    fn find(&self, mut cx: i32, mut cz: i32, mut h: i32) -> Option<LightPair> {
        if cx < 0 || cz < 0 || cx >= self.nx as i32 || cz >= self.nz as i32 {
            return None;
        }
        if h > 255 {
            cx = 0;
            cz = 0;
            h = 512;
        }
        let bx = cx as usize / self.block as usize;
        let bz = cz as usize / self.block as usize;
        if bx >= self.bw as usize || bz >= self.bh as usize {
            return None;
        }
        let i = bx + bz * self.bw as usize;
        let mut up: Option<(i32, LightPair)> = None;
        let mut down: Option<(i32, LightPair)> = None;
        for &j in &self.refs[self.starts[i] as usize..self.starts[i + 1] as usize] {
            let r = &self.records[j as usize];
            if cx < r.x as i32
                || cx >= r.x as i32 + r.w as i32
                || cz < r.z as i32
                || cz >= r.z as i32 + r.d as i32
            {
                continue;
            }
            if h >= r.y0 as i32 && h <= r.y1 as i32 {
                return Some(r.pair);
            }
            let a = h - r.y1 as i32;
            let b = r.y0 as i32 - h;
            if a >= 0 && up.is_none_or(|(d, _)| a < d) {
                up = Some((a, r.pair));
            }
            if b >= 0 && down.is_none_or(|(d, _)| b < d) {
                down = Some((b, r.pair));
            }
        }
        up.or(down).map(|(_, s)| s)
    }
    pub fn sample_pair(&self, p: [f32; 3]) -> Option<LightPair> {
        let h = ((p[1] - self.ymin) / self.yrange * 255. + 0.5) as i32;
        let fx = (p[0] - self.x0) / self.cell;
        let fz = (p[2] - self.z0) / self.cell;
        let ix = fx as i32;
        let iz = fz as i32;
        let (tx, tz) = (fx - ix as f32, fz - iz as f32);
        let a = self.find(ix, iz, h)?;
        let b = self.find(ix + 1, iz, h);
        let row0 = b.map(|b| a.lerp(b, tx)).unwrap_or(a);
        let c = self.find(ix, iz + 1, h);
        let d = self.find(ix + 1, iz + 1, h);
        let row1 = match (c, d) {
            (Some(c), Some(d)) => Some(c.lerp(d, tx)),
            (a, b) => a.or(b),
        };
        Some(row1.map(|v| row0.lerp(v, tz)).unwrap_or(row0))
    }
    /// Original day-only call retained for compatibility.
    pub fn sample(&self, p: [f32; 3]) -> Option<Sample> {
        self.sample_pair(p).map(|p| p.day)
    }
}
#[derive(Clone, Debug)]
pub struct CellGrid {
    pub offset: [f32; 3],
    pub yaw: f32,
    pub grid: Grid,
}
pub fn sample_world_pair(grids: &[CellGrid], p: [f32; 3]) -> Option<LightPair> {
    let cell = grids
        .iter()
        .find(|c| (p[0] - c.offset[0]).abs() <= 100.001 && (p[2] - c.offset[2]).abs() <= 100.001)?;
    let (sn, cs) = cell.yaw.sin_cos();
    let x = p[0] - cell.offset[0];
    let z = p[2] - cell.offset[2];
    let mut s = cell.grid.sample_pair([
        (x * cs - z * sn) * 100.,
        (p[1] - cell.offset[1]) * 100.,
        (x * sn + z * cs) * 100.,
    ])?;
    let rotate = |[x, y, z]: [f32; 3]| [x * cs + z * sn, y, -x * sn + z * cs];
    s.day.direction = rotate(s.day.direction);
    s.night.direction = rotate(s.night.direction);
    Some(s)
}
pub fn sample_world(grids: &[CellGrid], p: [f32; 3]) -> Option<Sample> {
    sample_world_pair(grids, p).map(|s| s.day.contrast(0.2))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: [f32; 3], b: [f32; 3]) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() < 0.00001, "{a:?} != {b:?}");
        }
    }
    fn synthetic_grid() -> Grid {
        let mut d = vec![2u8];
        for v in [0f32, 0f32] {
            d.extend(v.to_le_bytes());
        }
        d.extend(2u16.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        for v in [0f32, 100f32, 100f32] {
            d.extend(v.to_le_bytes());
        }
        d.extend(2u32.to_le_bytes());
        for (x, a, n) in [(0u16, 0xf800u16, 0x001fu16), (1u16, 0x07e0u16, 0xffffu16)] {
            d.extend(x.to_le_bytes());
            d.extend(0u16.to_le_bytes());
            d.extend([1, 1, 0, 255]);
            d.extend(a.to_le_bytes());
            d.extend(0u16.to_le_bytes());
            d.extend([128, 128]);
            d.extend(n.to_le_bytes());
            d.extend(0x001fu16.to_le_bytes());
            d.extend([128, 0]);
        }
        d.extend(2u16.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.push(1);
        for v in [0u16, 1, 2, 0, 1] {
            d.extend(v.to_le_bytes());
        }
        Grid::read(&d).unwrap()
    }
    #[test]
    fn decode_interpolate_and_rotate_both_light_samples() {
        let g = synthetic_grid();
        let p = g.sample_pair([50., 0., 0.]).unwrap();
        near(p.day.ambient, [0.5, 0.5, 0.]);
        near(p.night.ambient, [0.5, 0.5, 1.]);
        near(p.night.direct, [0., 0., 1.]);
        assert_eq!(g.sample([50., 0., 0.]), Some(p.day));
        let world = sample_world_pair(
            &[CellGrid {
                offset: [0.; 3],
                yaw: std::f32::consts::FRAC_PI_2,
                grid: g,
            }],
            [0., 0., -0.5],
        )
        .unwrap();
        near(world.day.ambient, p.day.ambient);
        near(world.night.ambient, p.night.ambient);
        near(
            world.day.direction,
            [p.day.direction[2], p.day.direction[1], -p.day.direction[0]],
        );
        near(
            world.night.direction,
            [
                p.night.direction[2],
                p.night.direction[1],
                -p.night.direction[0],
            ],
        );
    }
    #[test]
    fn blend_modulated_light_direction_and_contrast() {
        let p = LightPair {
            day: Sample {
                ambient: [1., 0.5, 0.],
                direct: [0., 0.2, 0.],
                direction: [1., 0., 0.],
            },
            night: Sample {
                ambient: [0., 0., 0.5],
                direct: [0., 0., 0.4],
                direction: [0., 0., 1.],
            },
        };
        let day = p.blend([1.; 3], [0.; 3]);
        near(day.ambient, [0.8, 0.4, 0.]);
        near(day.direct, [0.2, 0.3, 0.]);
        near(day.direction, [1., 0., 0.]);
        let night = p.blend([0.; 3], [1.; 3]);
        near(night.ambient, [0., 0., 0.4]);
        near(night.direct, [0., 0., 0.5]);
        near(night.direction, [0., 0., 1.]);
        let d = [0.2, 0.4, 0.5];
        let n = [0.6, 0.7, 0.8];
        let mixed = p.blend(d, n);
        near(mixed.ambient, [0.16, 0.16, 0.32]);
        near(mixed.direct, [0.04, 0.12, 0.4]);
        let wd: f32 = 0.2 * 0.3 + 0.2 * 0.6 + 0.08 * 0.45;
        let wn: f32 = 0.4 * 0.1 + 0.32 * 0.075;
        let norm = (wd * wd + wn * wn).sqrt();
        near(mixed.direction, [wd / norm, 0., wn / norm]);
        assert!(p
            .blend([0.; 3], [0.; 3])
            .direction
            .iter()
            .all(|v| v.is_finite()));
    }
}

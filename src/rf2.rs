//! Bounded Rust reader for the original RF2 skeleton and camera ports.
//! Based on bp-lua's documented format (rf2-format.md); no asset conversion.
use crate::{project::CameraKey, rig::BoneEdit};
use std::io;
type M = [[f64; 4]; 4];
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn get16(b: &[u8], p: usize) -> io::Result<u16> {
    b.get(p..p + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("RF2 u16"))
}
fn get32(b: &[u8], p: usize) -> io::Result<u32> {
    b.get(p..p + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("RF2 u32"))
}
struct Bits {
    count: usize,
    width: usize,
    words: Vec<u32>,
    end: usize,
}
impl Bits {
    fn read(b: &[u8], o: usize) -> io::Result<Self> {
        let count = get16(b, o)? as usize;
        let width = *b.get(o + 2).ok_or_else(|| bad("RF2 bit width"))? as usize;
        if width > 32 {
            return Err(bad("RF2 bad bit width"));
        }
        let n = (count * width + 31) / 32;
        let end = o + 3 + n * 4;
        if end > b.len() {
            return Err(bad("RF2 bitstream outside track"));
        }
        let words = (0..n)
            .map(|i| get32(b, o + 3 + i * 4))
            .collect::<io::Result<_>>()?;
        Ok(Self {
            count,
            width,
            words,
            end,
        })
    }
    fn bit(&self, i: usize) -> io::Result<u32> {
        if i >= self.count {
            return Err(bad("RF2 bit index"));
        }
        if self.width == 0 {
            return Ok(0);
        }
        let p = i * self.width;
        let j = p / 32;
        let sh = p % 32;
        let mut v = (*self.words.get(j).ok_or_else(|| bad("RF2 bit word"))? as u64) >> sh;
        if sh + self.width > 32 {
            v |= (*self.words.get(j + 1).ok_or_else(|| bad("RF2 bit word 2"))? as u64) << (32 - sh)
        }
        Ok((v & ((1u64 << self.width) - 1)) as u32)
    }
}
struct Track {
    keys: Vec<[u16; 3]>,
    a: Bits,
    b: Bits,
    end: usize,
}
impl Track {
    fn read(d: &[u8], o: usize) -> io::Result<Self> {
        let n = get32(d, o)? as usize;
        if n == 0 || n > 65536 {
            return Err(bad("RF2 key count"));
        }
        let p = o + 4;
        let tail = p + n * 6;
        if tail > d.len() {
            return Err(bad("RF2 keys truncated"));
        }
        let keys = (0..n)
            .map(|i| {
                Ok([
                    get16(d, p + i * 6)?,
                    get16(d, p + i * 6 + 2)?,
                    get16(d, p + i * 6 + 4)?,
                ])
            })
            .collect::<io::Result<_>>()?;
        let a = Bits::read(d, tail)?;
        let b = Bits::read(d, a.end)?;
        let _frames = get16(d, b.end)?;
        let end = b.end + 2;
        Ok(Self { keys, a, b, end })
    }
    fn lookup(&self, f: usize) -> io::Result<(usize, usize, f64)> {
        let v = self.a.bit(f >> 3)?;
        let (mut i, mut m) = ((v & 0xfff) as usize, (v >> 12) & 0x7f);
        for _ in 0..f & 7 {
            i += (m & 1) as usize;
            m >>= 1
        }
        if i >= self.keys.len() {
            return Err(bad("key index"));
        }
        let k0 = self.b.bit(i)? as usize;
        if f == k0 || i + 1 >= self.keys.len() {
            return Ok((i, i, 0.));
        }
        let k1 = self.b.bit(i + 1)? as usize;
        let t = if k1 == k0 {
            0.
        } else {
            (f as f64 - k0 as f64) / (k1 as f64 - k0 as f64)
        };
        Ok((i, i + 1, t.clamp(0., 1.)))
    }
    fn pos(&self, f: usize) -> io::Result<[f64; 3]> {
        let (a, b, t) = self.lookup(f)?;
        let x = self.keys[a].map(half);
        let y = self.keys[b].map(half);
        Ok(std::array::from_fn(|i| x[i] + (y[i] - x[i]) * t))
    }
    fn quat(&self, f: usize) -> io::Result<[f64; 4]> {
        let (a, b, t) = self.lookup(f)?;
        let x = quat(self.keys[a]);
        let y = quat(self.keys[b]);
        Ok(slerp(x, y, t))
    }
}
fn half(u: u16) -> f64 {
    let e = ((u >> 10) & 31) as i32;
    let sh = 10 - e;
    let mut m = if sh >= 1 {
        (u as u64 & 1023) >> sh
    } else {
        (u as u64 & 1023) << (-sh)
    };
    if e != 0 {
        m |= 1u64 << e
    }
    m as f64 * if u & 0x8000 != 0 { -0.001 } else { 0.001 }
}
fn quat(k: [u16; 3]) -> [f64; 4] {
    let [x, y, z] = k.map(|u| u as i16 as f64 * 3.051851e-5);
    [x, y, z, (1. - x * x - y * y - z * z).max(0.).sqrt()]
}
fn slerp(a: [f64; 4], mut b: [f64; 4], t: f64) -> [f64; 4] {
    let mut d = a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    if d < 0. {
        d = -d;
        b = b.map(|v| -v)
    }
    let r = if d > 0.9995 {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    } else {
        let th = d.clamp(-1., 1.).acos();
        let s = th.sin();
        std::array::from_fn(|i| (a[i] * ((1. - t) * th).sin() + b[i] * (t * th).sin()) / s)
    };
    let n = r.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    r.map(|x| x / n)
}
fn mat(q: [f64; 4], p: [f64; 3]) -> M {
    let [x, y, z, w] = q;
    [
        [
            1. - 2. * (y * y + z * z),
            2. * (x * y - z * w),
            2. * (x * z + y * w),
            0.,
        ],
        [
            2. * (x * y + z * w),
            1. - 2. * (x * x + z * z),
            2. * (y * z - x * w),
            0.,
        ],
        [
            2. * (x * z - y * w),
            2. * (y * z + x * w),
            1. - 2. * (x * x + y * y),
            0.,
        ],
        [p[0], p[1], p[2], 1.],
    ]
}
fn mul(a: M, b: M) -> M {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}
struct Bone {
    name: String,
    parent: Option<usize>,
    position: Track,
    rotation: Track,
    bind: M,
    a: M,
}
struct Skeleton {
    frames: u16,
    bones: Vec<Bone>,
}
impl Skeleton {
    fn read(d: &[u8]) -> io::Result<Self> {
        if d.len() < 0x5a || !matches!(get16(d, 0)?, 0x4568 | 0x4569) {
            return Err(bad("RF2 header"));
        }
        let frames = get16(d, 4)?;
        let mut o = get32(d, 10)? as usize;
        let nb = *d.get(o).ok_or_else(|| bad("RF2 skeleton offset"))? as usize;
        o += 1;
        if nb == 0 || nb > 200 {
            return Err(bad("RF2 skeleton size"));
        }
        let mut raw = Vec::new();
        for i in 0..nb {
            let h = d.get(o..o + 27).ok_or_else(|| bad("RF2 bone header"))?;
            let n = h[..20].iter().position(|v| *v == 0).unwrap_or(20);
            let name = String::from_utf8_lossy(&h[..n]).into_owned();
            let parent = if h[20] == 255 {
                None
            } else {
                let p = h[20] as usize;
                if p >= i {
                    return Err(bad("RF2 bad parent"));
                }
                Some(p)
            };
            let sz = get32(h, 23)? as usize;
            let anim = d
                .get(o + 27..o + 27usize.checked_add(sz).ok_or_else(|| bad("RF2 overflow"))?)
                .ok_or_else(|| bad("RF2 bone animation"))?;
            let tp = Track::read(anim, 0)?;
            let tr = Track::read(anim, tp.end)?;
            raw.push((name, parent, tp, tr));
            o += 27 + sz;
        }
        if o + nb * 128 > d.len() {
            return Err(bad("RF2 bind matrices"));
        }
        let mut bones = Vec::new();
        for (i, (name, parent, position, rotation)) in raw.into_iter().enumerate() {
            let mut bind = [[0.; 4]; 4];
            let mut a = [[0.; 4]; 4];
            for r in 0..4 {
                for c in 0..4 {
                    a[r][c] = f32::from_bits(get32(d, o + i * 128 + (r * 4 + c) * 4)?) as f64;
                    bind[r][c] =
                        f32::from_bits(get32(d, o + i * 128 + 64 + (r * 4 + c) * 4)?) as f64
                }
            }
            bones.push(Bone {
                name,
                parent,
                position,
                rotation,
                bind,
                a,
            })
        }
        Ok(Self { frames, bones })
    }
    fn pose(&self, f: usize) -> io::Result<Vec<M>> {
        self.edited_pose(f, false, &[])
    }
    fn edited_pose(&self, f: usize, rest: bool, edits: &[BoneEdit]) -> io::Result<Vec<M>> {
        let mut out = Vec::with_capacity(self.bones.len());
        for (i, b) in self.bones.iter().enumerate() {
            let mut local = if rest {
                b.bind
            } else {
                mul(mat(b.rotation.quat(f)?, b.position.pos(f)?), b.bind)
            };
            if let Some(e) = edits.get(i).filter(|e| **e != BoneEdit::default()) {
                let axis = |a: usize, v: f32| -> M {
                    let (sn, cs) = (v as f64).to_radians().sin_cos();
                    match a {
                        0 => [
                            [1., 0., 0., 0.],
                            [0., cs, sn, 0.],
                            [0., -sn, cs, 0.],
                            [0., 0., 0., 1.],
                        ],
                        1 => [
                            [cs, 0., -sn, 0.],
                            [0., 1., 0., 0.],
                            [sn, 0., cs, 0.],
                            [0., 0., 0., 1.],
                        ],
                        _ => [
                            [cs, sn, 0., 0.],
                            [-sn, cs, 0., 0.],
                            [0., 0., 1., 0.],
                            [0., 0., 0., 1.],
                        ],
                    }
                };
                let rot = mul(
                    mul(axis(0, e.rotation[0]), axis(1, e.rotation[1])),
                    axis(2, e.rotation[2]),
                );
                local = mul(rot, local);
                for k in 0..3 {
                    local[3][k] += e.translation[k] as f64 * 100.;
                }
            }
            out.push(if let Some(p) = b.parent {
                mul(local, out[p])
            } else {
                local
            });
        }
        Ok(out)
    }
}
/// Native model tape, evaluated with the documented skinning matrix A * W(frame).
pub struct PoseTape(Skeleton);
impl PoseTape {
    pub fn read(data: &[u8]) -> io::Result<Self> {
        Ok(Self(Skeleton::read(data)?))
    }
    pub fn frames(&self) -> u16 {
        self.0.frames
    }
    pub fn bones(&self) -> usize {
        self.0.bones.len()
    }
    pub fn bone_info(&self) -> Vec<(String, Option<usize>)> {
        self.0
            .bones
            .iter()
            .map(|b| (b.name.clone(), b.parent))
            .collect()
    }
    /// Returns skinning matrices in original cm and unskinned bone global transforms in metres.
    pub fn evaluate(
        &self,
        frame: u16,
        rest: bool,
        edits: &[BoneEdit],
    ) -> io::Result<(Vec<[[f32; 4]; 4]>, Vec<[[f32; 4]; 4]>)> {
        if !rest && frame >= self.0.frames {
            return Err(bad("RF2 frame outside tape"));
        }
        let pose = self.0.edited_pose(frame as usize, rest, edits)?;
        let skin = self
            .0
            .bones
            .iter()
            .zip(&pose)
            .map(|(b, w)| mul(b.a, *w).map(|r| r.map(|v| v as f32)))
            .collect();
        let world = pose
            .into_iter()
            .map(|w| {
                let mut m = w.map(|r| r.map(|v| v as f32));
                for k in 0..3 {
                    m[3][k] /= 100.;
                }
                m
            })
            .collect();
        Ok((skin, world))
    }
    pub fn matrices(&self, frame: u16) -> io::Result<Vec<[[f32; 4]; 4]>> {
        if frame >= self.0.frames {
            return Err(bad("RF2 frame outside tape"));
        }
        let p = self.0.pose(frame as usize)?;
        Ok(self
            .0
            .bones
            .iter()
            .zip(p)
            .map(|(b, w)| mul(b.a, w).map(|r| r.map(|v| v as f32)))
            .collect())
    }
}
pub fn camera_keys(d: &[u8], first: u16, last: u16, fps: u32) -> io::Result<Vec<CameraKey>> {
    let s = Skeleton::read(d)?;
    let ci = s
        .bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case("PORT_CAMERA"))
        .ok_or_else(|| bad("No PORT_CAMERA"))?;
    let fi = s
        .bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case("PORT_CAMERAFOV"));
    if fps == 0 || last < first || last >= s.frames {
        return Err(bad("Camera frame range exceeds RF2 tape"));
    }
    let mut out = Vec::new();
    for f in first..=last {
        let p = s.pose(f as usize)?;
        let c = p[ci];
        let fov = fi
            .map(|i| p[i][1][2].atan2(p[i][1][1]).to_degrees() as f32)
            .unwrap_or(60.);
        out.push(CameraKey {
            t: (f - first) as f32 / fps as f32,
            position: [c[3][0] as f32, c[3][1] as f32, c[3][2] as f32],
            forward: [c[2][0] as f32, c[2][1] as f32, c[2][2] as f32],
            hfov_deg: fov,
            up: Some([-c[1][0] as f32, -c[1][1] as f32, -c[1][2] as f32]),
            interpolation: crate::project::CameraInterpolation::Linear,
        });
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid() {
        assert!(camera_keys(&[0; 100], 0, 1, 30).is_err());
    }
    #[test]
    fn unit_quat() {
        assert_eq!(quat([0, 0, 0]), [0., 0., 0., 1.]);
    }
}

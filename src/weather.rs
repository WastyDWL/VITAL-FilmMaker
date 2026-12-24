/*! Camera-local weather preview using the installed Vital rain resources.
rain2.ppr (Rain=2, Scale=15): both RAIN emitters, original ARGB, size,
velocity, gravity, lifetime and UVs come from PPR. Original RAIN.MAT
texture is kept intact. Camera weather volume, wind vector, streak
placement/density and culling are deterministic editor approximations;
native rainNewFrame / terrain-splash [Rules] are not executed. */
use crate::particle::ParticleLibrary;
use encoding_rs::WINDOWS_1251;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const RADIUS: f32 = 18.;
const CELL: f64 = 1.15;
const MAX_DROPS: usize = 1600;
const WIND: [f64; 2] = [0.9, 0.22];
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn hash(mut v: u64) -> u64 {
    v = v.wrapping_add(0x9E3779B97F4A7C15);
    v = (v ^ (v >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94D049BB133111EB);
    v ^ (v >> 31)
}
fn rnd(s: u64, k: u64) -> f64 {
    (hash(s.wrapping_add(k)) >> 11) as f64 * (1. / 9007199254740992.)
}
fn mul(a: [f32; 3], s: f32) -> [f32; 3] {
    a.map(|x| x * s)
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn unit(a: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let n = dot(a, a).sqrt();
    if n > 1e-5 {
        mul(a, 1. / n)
    } else {
        fallback
    }
}
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn lerp(a: f64, b: f64, k: f64) -> f64 {
    a + (b - a) * k
}
fn color_lerp(a: u32, b: u32, k: f64, opacity: f32) -> u32 {
    let mut c = 0;
    for shift in [0, 8, 16, 24] {
        let mut v = lerp(((a >> shift) & 255) as f64, ((b >> shift) & 255) as f64, k);
        if shift == 24 {
            v *= opacity as f64;
        }
        c |= (v.round().clamp(0., 255.) as u32) << shift;
    }
    c
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RainVertex {
    pub p: [f32; 3],
    pub color: u32,
    pub uv: [f32; 2],
}

#[derive(Clone, Debug)]
struct DropSpec {
    speed: f64,
    speed_delta: f64,
    gravity: f64,
    gravity_delta: f64,
    life: f64,
    life_delta: f64,
    size: [f64; 2],
    scale_x: [f64; 2],
    scale_y: [f64; 2],
    color_start: u32,
    color_end: u32,
    opacity: f32,
    uv: [f32; 4],
}
#[derive(Clone, Debug)]
pub struct Rain {
    /// Original game TEXTURES/HAX/RAIN.tga, resolved by RAIN.MAT.
    pub texture: PathBuf,
    /// Original source PPR path.
    pub source: String,
    pub source_scale: f32,
    emitters: Vec<DropSpec>,
}
impl Rain {
    /// Load only when rain is enabled; never touches game files.
    pub fn load(root: &Path) -> io::Result<Self> {
        let library = ParticleLibrary::new(root)?;
        Self::from_library(root, &library)
    }
    pub fn from_library(root: &Path, library: &ParticleLibrary) -> io::Result<Self> {
        let source = "particles/rain2.ppr";
        let e = library.load(source)?;
        let ppr = root.join(source);
        if fs::metadata(&ppr)?.len() > 1024 * 1024 {
            return Err(bad("rain PPR too large"));
        }
        let data = fs::read(ppr)?;
        let (s, _, _) = WINDOWS_1251.decode(&data);
        let mut flags = false;
        let mut scale = 1.;
        for line in s.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                flags = l.eq_ignore_ascii_case("[Flags]");
            }
            if flags {
                if let Some((k, v)) = l.split_once('=') {
                    if k.trim().eq_ignore_ascii_case("Scale") {
                        scale = v
                            .trim()
                            .replace(',', ".")
                            .parse::<f32>()
                            .unwrap_or(1.)
                            .clamp(0.1, 100.);
                    }
                }
            }
        }
        let mut texture = None;
        let mut emitters = Vec::new();
        for em in e
            .emitters
            .iter()
            .filter(|v| v.material.eq_ignore_ascii_case("RAIN"))
        {
            let Some(t) = em.textures.first() else {
                continue;
            };
            if texture.as_ref().is_some_and(|p: &PathBuf| p != t) {
                continue;
            }
            texture = Some(t.clone());
            let p = &em.params;
            emitters.push(DropSpec {
                speed: (p[17] * 0.01).clamp(0.1, 100.),
                speed_delta: (p[18] * 0.01).clamp(-100., 100.),
                gravity: (p[39] * 0.01).clamp(0., 100.),
                gravity_delta: (p[50] * 0.01).clamp(-100., 100.),
                life: (p[27] * 0.001).clamp(0.1, 10.),
                life_delta: (p[28] * 0.001).clamp(-9., 9.),
                size: [
                    (p[19] * 0.01).clamp(0.001, 10.),
                    (p[21] * 0.01).clamp(0.001, 10.),
                ],
                scale_x: [p[60].clamp(0.1, 100.), p[61].clamp(0.1, 100.)],
                scale_y: [p[62].clamp(0.1, 100.), p[63].clamp(0.1, 100.)],
                color_start: p[5] as u32,
                color_end: p[6] as u32,
                opacity: em.opacity,
                uv: [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32],
            });
        }
        let texture = texture.ok_or_else(|| bad("Original rain RAIN.MAT texture not found"))?;
        if emitters.is_empty() {
            return Err(bad("Original rain2.ppr contains no RAIN emitter"));
        }
        Ok(Self {
            texture,
            source: source.into(),
            source_scale: scale,
            emitters,
        })
    }
    /// Generate one batched triangle-list in world coordinates, same frame for
    /// same camera/time/intensity. World-anchored cell IDs keep the rain stable
    /// across camera motion; only frustum and distance selection are local.
    /// GPU: FVF XYZ|DIFFUSE|TEX1; alpha blend SRCALPHA/INVSRCALPHA, Z-test on,
    /// Z-write off, no lighting, no reflection pass. One texture and draw call.
    pub fn vertices(
        &self,
        eye: [f32; 3],
        camera_right: [f32; 3],
        camera_forward: [f32; 3],
        t: f32,
        intensity: f32,
    ) -> Vec<RainVertex> {
        if !intensity.is_finite()
            || intensity <= 0.
            || !t.is_finite()
            || !eye.iter().all(|v| v.is_finite())
            || self.emitters.is_empty()
        {
            return Vec::new();
        }
        let intensity = intensity.clamp(0., 1.);
        let time = t as f64;
        let right = unit(camera_right, [1., 0., 0.]);
        let forward = unit(camera_forward, [0., 0., 1.]);
        let drift = [time * WIND[0], time * WIND[1]];
        let ix = ((eye[0] as f64 - drift[0]) / CELL).floor() as i64;
        let iz = ((eye[2] as f64 - drift[1]) / CELL).floor() as i64;
        let radius = (RADIUS as f64 / CELL).ceil() as i64 + 1;
        let mut drops = Vec::<(f32, [RainVertex; 6])>::with_capacity(768);
        for x in ix.saturating_sub(radius)..=ix.saturating_add(radius) {
            for z in iz.saturating_sub(radius)..=iz.saturating_add(radius) {
                if drops.len() >= MAX_DROPS {
                    break;
                }
                let seed =
                    hash((x as u64).wrapping_mul(0xD6E8FEB86659FD93) ^ (z as u64).rotate_left(29));
                if rnd(seed, 0) > intensity as f64 {
                    continue;
                }
                let wx = (x as f64 + rnd(seed, 1)) * CELL + drift[0];
                let wz = (z as f64 + rnd(seed, 2)) * CELL + drift[1];
                let dx = wx - eye[0] as f64;
                let dz = wz - eye[2] as f64;
                let horizontal = (dx * dx + dz * dz).sqrt() as f32;
                if horizontal > RADIUS {
                    continue;
                }
                let em = &self.emitters[(hash(seed ^ 33) as usize) % self.emitters.len()];
                let speed = (em.speed + em.speed_delta * rnd(seed, 3)).clamp(0.1, 100.);
                let gravity = (em.gravity + em.gravity_delta * rnd(seed, 4)).clamp(0., 100.);
                let life = (em.life + em.life_delta * rnd(seed, 5)).clamp(0.1, 10.);
                let age = (time + rnd(seed, 6) * life).rem_euclid(life);
                let fallen = speed * age + 0.5 * gravity * age * age;
                let spacing = (speed * life + 0.5 * gravity * life * life).max(0.25);
                // The native Rain flag keeps rain in a camera region. Repeat
                // the falling phase vertically into the closest such region.
                let base = rnd(seed, 7) * spacing - fallen;
                let wy = base + ((eye[1] as f64 - base) / spacing).round() * spacing;
                let pos = [wx as f32, wy as f32, wz as f32];
                let rel = sub(pos, eye);
                let depth = dot(rel, forward);
                let d = dot(rel, rel).sqrt();
                if depth < 0.7 || d > RADIUS + 2. || d < 1.25 {
                    continue;
                }
                let fade = smooth(1.25, 2.7, d) * (1. - smooth(RADIUS - 4., RADIUS + 2., d));
                if fade <= 0. {
                    continue;
                }
                let k = age / life;
                let size = lerp(em.size[0], em.size[1], k) * self.source_scale as f64;
                let width = (size * lerp(em.scale_x[0], em.scale_x[1], k)).clamp(0.004, 0.4) as f32;
                let length = (size * lerp(em.scale_y[0], em.scale_y[1], k)).clamp(0.03, 3.) as f32;
                let alpha = em.opacity * fade * (0.6 + 0.4 * intensity);
                let color = color_lerp(em.color_start, em.color_end, k, alpha);
                if color >> 24 == 0 {
                    continue;
                }
                let down = unit(
                    [
                        WIND[0] as f32,
                        -(speed + gravity * age) as f32,
                        WIND[1] as f32,
                    ],
                    [0., -1., 0.],
                );
                // Project the camera's right vector off the drop's flight axis;
                // streaks face the camera without turning away from gravity.
                let r = unit(sub(right, mul(down, dot(right, down))), [1., 0., 0.]);
                let side = mul(r, width * 0.5);
                let up = mul(down, -length * 0.5);
                let [a, b, c, f] = em.uv;
                let v0 = RainVertex {
                    p: sub(sub(pos, side), up),
                    color,
                    uv: [a, f],
                };
                let v1 = RainVertex {
                    p: add(sub(pos, side), up),
                    color,
                    uv: [a, b],
                };
                let v2 = RainVertex {
                    p: add(add(pos, side), up),
                    color,
                    uv: [c, b],
                };
                let v3 = RainVertex {
                    p: sub(add(pos, side), up),
                    color,
                    uv: [c, f],
                };
                drops.push((depth, [v0, v1, v2, v0, v2, v3]));
            }
        }
        // Back-to-front alpha quads; bounded and one batch.
        drops.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out = Vec::with_capacity(drops.len() * 6);
        for (_, v) in drops {
            out.extend(v);
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn preset() -> Rain {
        Rain {
            texture: "RAIN.tga".into(),
            source: "particles/rain2.ppr".into(),
            source_scale: 15.,
            emitters: vec![DropSpec {
                speed: 15.,
                speed_delta: 5.,
                gravity: 10.,
                gravity_delta: 1.,
                life: 1.,
                life_delta: 0.,
                size: [0.01, 0.01],
                scale_x: [1., 1.],
                scale_y: [10., 10.],
                color_start: 0x80C0C0C0,
                color_end: 0x80C0C0C0,
                opacity: 1.,
                uv: [0., 0., 1., 1.],
            }],
        }
    }
    #[test]
    fn rain_is_bounded_and_seek_deterministic() {
        let r = preset();
        let a = r.vertices([3., 10., 5.], [1., 0., 0.], [0., 0., 1.], 1.25, 1.);
        assert!(!a.is_empty() && a.len() <= MAX_DROPS * 6 && a.len() % 6 == 0);
        assert!(a
            .iter()
            .all(|v| v.p.iter().all(|p| p.is_finite()) && v.color >> 24 != 0));
        assert_eq!(
            a,
            r.vertices([3., 10., 5.], [1., 0., 0.], [0., 0., 1.], 1.25, 1.)
        );
        assert_ne!(
            a,
            r.vertices([3., 10., 5.], [1., 0., 0.], [0., 0., 1.], 1.4, 1.)
        );
        assert!(r
            .vertices([3., 10., 5.], [1., 0., 0.], [0., 0., 1.], 1.25, 0.)
            .is_empty());
        assert!(
            r.vertices([3., 10., 5.], [1., 0., 0.], [0., 0., 1.], 1.25, 0.3)
                .len()
                < a.len()
        );
    }

    #[test]
    #[ignore = "requires installed Steam Xenus"]
    fn original_rain_assets_and_geometry() {
        let g = crate::asset::GameRoot::detect().unwrap();
        let r = Rain::load(&g.0).unwrap();
        assert_eq!(r.emitters.len(), 2);
        assert_eq!(r.source_scale, 15.);
        assert!(r
            .texture
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("textures\\hax\\rain.tga"));
        let tex = crate::texture::load(&r.texture).unwrap();
        assert_eq!((tex.w, tex.h), (32, 32));
        let opaque = tex.bgra.chunks_exact(4).filter(|p| p[3] > 0).count();
        assert_eq!(opaque, 122);
        let eye = [5., 6., 7.];
        let right = [1., 0., 0.];
        let forward = [0., 0., 1.];
        let a = r.vertices(eye, right, forward, 2.1, 1.);
        let b = r.vertices(eye, right, forward, 2.2, 1.);
        assert!(!a.is_empty() && a != b);
        assert_eq!(a, r.vertices(eye, right, forward, 2.1, 1.));
        let t = std::time::Instant::now();
        for i in 0..120 {
            std::hint::black_box(r.vertices(eye, right, forward, i as f32 / 60., 1.));
        }
        println!("Native rain QA: {} emitters, original {}x{} alpha streak ({} nonzero alpha), {} triangles; CPU geometry mean {:.3}ms/frame",r.emitters.len(),tex.w,tex.h,opaque,a.len()/3,t.elapsed().as_secs_f64()*1000./120.);
    }
}

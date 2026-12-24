/*! Native Vital PPR visual resource reader and deterministic editor preview.
Field order and render rules are from bp-lua/tools/lv2/ppr.py and
docs/reverse/PLAN-godot-remake.md (Particles_SetParameters / Particles_Render).
Decodes installed PPR and MAT resources; does not execute game code.
Birth/flight dynamics approximate the original parameters; inter-emitter
[Rules], collision, morph, wind and force flags are not simulated. */
use crate::{asset::safe_relative, world::index_materials};
use encoding_rs::WINDOWS_1251;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

const MAX_SPRITES: usize = 4096;
const MAX_EMITTERS: usize = 64;
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_FRAMES: usize = 32;
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn read_small(p: &Path) -> io::Result<String> {
    if fs::metadata(p)?.len() > MAX_BYTES {
        return Err(bad("PPR/MAT resource too large"));
    }
    Ok(WINDOWS_1251.decode(&fs::read(p)?).0.into_owned())
}
/// Native fields are semicolon-separated; game atof/atoi accepts numeric prefix.
fn num(s: &str) -> f64 {
    let s = s.trim_start();
    let end = s.char_indices().nth(64).map(|(i, _)| i).unwrap_or(s.len());
    let s = &s[..end];
    for (i, _) in s
        .char_indices()
        .chain(std::iter::once((s.len(), ' ')))
        .rev()
    {
        if let Ok(v) = s[..i].parse::<f64>() {
            if v.is_finite() {
                return v.clamp(-4294967295., 4294967295.);
            }
        }
    }
    0.
}
fn lerp(a: f32, b: f32, x: f32) -> f32 {
    a + (b - a) * x
}
fn hash(mut v: u64) -> u64 {
    v = v.wrapping_add(0x9E3779B97F4A7C15);
    v = (v ^ (v >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94D049BB133111EB);
    v ^ (v >> 31)
}
fn rnd(seed: u64, which: u64) -> f32 {
    ((hash(seed.wrapping_add(which)) >> 40) as f32) / 16777216.
}
fn argb(x: u32) -> [f32; 4] {
    [
        (x >> 16 & 255) as f32,
        (x >> 8 & 255) as f32,
        (x & 255) as f32,
        (x >> 24 & 255) as f32,
    ]
}
fn pack(col: [f32; 4]) -> u32 {
    let b = col.map(|v| v.round().clamp(0., 255.) as u32);
    (b[3] << 24) | (b[0] << 16) | (b[1] << 8) | b[2]
}
fn direction(phi: f32, theta: f32) -> [f32; 3] {
    let (p, q) = phi.to_radians().sin_cos();
    let (t, u) = theta.to_radians().sin_cos();
    [q * u, t, p * u]
}

#[derive(Clone, Debug)]
pub struct Emitter {
    pub name: String,
    pub material: String,
    /// Real texture files under game/TEXTURES in playback frame order.
    pub textures: Vec<PathBuf>,
    /// Original MAT BLENDING: OVERLAY = SRCALPHA/ONE.
    pub additive: bool,
    pub opacity: f32,
    pub horizontal: bool,
    pub orientation: bool,
    pub params: [f64; 72],
}
impl Emitter {
    fn f(&self, i: usize) -> f32 {
        self.params[i] as f32
    }
    fn delta(&self, i: usize, s: u64) -> f32 {
        self.f(i) + self.f(i + 1) * rnd(s, i as u64)
    }
    fn once(&self) -> bool {
        self.f(41) != 0.
    }
    fn interval(&self) -> f32 {
        (self.f(25) * 0.001).clamp(0.016, 100.)
    }
    fn max_life(&self) -> f32 {
        if self.f(27) < 0. {
            60.
        } else {
            (self.f(27) + self.f(28).max(0.)) * 0.001
        }
    }
    fn source_end(&self) -> Option<f32> {
        if self.once() {
            Some(0.)
        } else if self.f(54) > 0. {
            Some((self.f(54) + self.f(55).max(0.)) * 0.001)
        } else {
            None
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    pub emitter: usize,
    /// Position relative to placed effect origin in metres (Y up).
    pub position: [f32; 3],
    /// Full camera-facing quad dimensions, metres.
    pub size: [f32; 2],
    /// Native ARGB color, including MAT opacity and end-of-life fade.
    pub rgba: u32,
    pub rotation: f32,
    pub uv: [f32; 4],
    /// Index into Effect::emitters[emitter].textures.
    pub frame: usize,
}
#[derive(Clone, Debug)]
pub struct Effect {
    pub relative: String,
    pub emitters: Vec<Emitter>,
    /// Suggested timeline clip length; continuous emitters may be extended.
    pub duration: f32,
    pub continuous: bool,
    pub warnings: Vec<String>,
}
impl Effect {
    /// Stateless deterministic sampling: seeking and reverse scrubbing are stable.
    pub fn sample(&self, elapsed: f32, seed: u64) -> Vec<Sprite> {
        if !elapsed.is_finite() || elapsed < 0. || elapsed > 36000. {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (i, e) in self.emitters.iter().enumerate() {
            if e.textures.is_empty() || e.max_life() <= 0. {
                continue;
            }
            let cap = e.f(4).round().clamp(1., 1000.) as usize;
            let pause = (e.f(52) * 0.001).max(0.);
            let clock = elapsed - pause;
            if clock < 0. {
                continue;
            }
            let interval = e.interval();
            let last = if e.once() {
                0
            } else {
                (clock / interval).floor().min(2_250_000.) as u64
            };
            let first = if e.once() {
                0
            } else {
                ((clock - e.max_life()) / interval).floor().max(0.) as u64
            };
            let mut n_emitter = 0;
            'bursts: for b in (first..=last).rev().take(4096) {
                let bs = hash(seed ^ ((i as u64) << 48) ^ b.wrapping_mul(257));
                let birth = if b == 0 { 0. } else { (b as f32) * interval };
                if e.source_end().is_some_and(|end| birth > end + 0.001) {
                    continue;
                }
                let age = clock - birth;
                if age < 0. {
                    continue;
                }
                let count = e.delta(23, bs).round().clamp(0., 1000.) as usize;
                for particle in 0..count {
                    if n_emitter >= cap || out.len() >= MAX_SPRITES {
                        break 'bursts;
                    }
                    let s = hash(bs ^ particle as u64);
                    let life = if e.f(27) < 0. {
                        60.
                    } else {
                        e.delta(27, s) * 0.001
                    };
                    if life <= 0. || age >= life {
                        continue;
                    }
                    let k = (age / life).clamp(0., 1.);
                    let origin = direction(e.delta(7, s), e.delta(9, s));
                    let velocity = direction(e.delta(13, s), e.delta(15, s));
                    // Native distance units are centimetres; dynamics are a deterministic
                    // preview approximation, not the original collision/force integrator.
                    let radius = e.delta(11, s) * 0.01;
                    let travel = (e.delta(17, s).max(0.) * age
                        - 0.5 * (e.f(40) + e.f(51) * rnd(s, 51)).max(0.) * age * age)
                        .max(0.)
                        * 0.01;
                    let gravity = (e.f(39) + e.f(50) * rnd(s, 50)) * 0.01;
                    let pos = std::array::from_fn(|j| {
                        origin[j] * radius
                            + velocity[j] * travel
                            + if j == 1 {
                                -0.5 * gravity * age * age
                            } else {
                                0.
                            }
                    });
                    let size = (lerp(e.delta(19, s), e.delta(21, s), k) * 0.01).clamp(0., 300.);
                    if size <= 0. {
                        continue;
                    }
                    let sx = lerp(e.f(60), e.f(61), k).max(0.);
                    let sy = lerp(e.f(62), e.f(63), k).max(0.);
                    let mut a = argb(e.params[5] as u32);
                    let mut z = argb(e.params[6] as u32);
                    for j in 0..4 {
                        a[j] = (a[j] + e.f(42 + j) * rnd(s, 42 + j as u64)).clamp(0., 255.);
                        z[j] = (z[j] + e.f(46 + j) * rnd(s, 46 + j as u64)).clamp(0., 255.);
                    }
                    let mut col = std::array::from_fn(|j| lerp(a[j], z[j], k));
                    if k > 0.75 {
                        col[3] *= (1. - k) * 4.;
                    }
                    col[3] *= e.opacity;
                    if col[3] < 0.5 {
                        continue;
                    }
                    let frame = if e.textures.len() <= 1 {
                        0
                    } else if e.f(66) != 0. {
                        (rnd(s, 100) * e.textures.len() as f32) as usize
                    } else if e.f(59) != 0. {
                        ((age * e.f(58).max(1.)) as usize) % e.textures.len()
                    } else {
                        ((k * e.textures.len() as f32) as usize).min(e.textures.len() - 1)
                    };
                    out.push(Sprite {
                        emitter: i,
                        position: pos,
                        size: [size * sx, size * sy],
                        rgba: pack(col),
                        rotation: (e.delta(35, s) + e.delta(37, s) * age).to_radians(),
                        uv: [e.f(0), e.f(1), e.f(2), e.f(3)],
                        frame,
                    });
                    n_emitter += 1;
                }
            }
        }
        out
    }
}
pub struct ParticleLibrary {
    root: PathBuf,
    materials: HashMap<String, PathBuf>,
}
impl ParticleLibrary {
    pub fn new(game_root: &Path) -> io::Result<Self> {
        let root = game_root.canonicalize()?;
        if !root.join("particles").is_dir() || !root.join("materials").is_dir() {
            return Err(bad("Installed particle/material directory not found"));
        }
        let mut materials = HashMap::new();
        index_materials(&root, &root.join("materials"), &mut materials);
        Ok(Self { root, materials })
    }
    fn material(&self, name: &str) -> Option<(PathBuf, bool, f32)> {
        let path = self.materials.get(&name.to_ascii_uppercase())?;
        let data = read_small(path).ok()?;
        let kv: HashMap<_, _> = data
            .lines()
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim()))
            .collect();
        let texture = kv.get("TEXTURE1_NAME")?.replace('\\', "/");
        if !safe_relative(&texture) || texture.eq_ignore_ascii_case("none") {
            return None;
        }
        let mut p = self.root.join("TEXTURES").join(texture);
        if !p.is_file() {
            p = ["tga", "dds", "bmp", "jpg", "png"]
                .iter()
                .map(|x| p.with_extension(x))
                .find(|x| x.is_file())?;
        }
        let p = p.canonicalize().ok()?;
        if !p.starts_with(&self.root) {
            return None;
        }
        let additive = kv
            .get("BLENDING")
            .is_some_and(|s| s.eq_ignore_ascii_case("OVERLAY"));
        let opacity = kv
            .get("TEXTURE1_OPACITY")
            .map(|v| num(v) as f32 / 255.)
            .unwrap_or(1.)
            .clamp(0., 1.);
        Some((p, additive, opacity))
    }
    pub fn load(&self, relative: &str) -> io::Result<Effect> {
        let rel = relative.replace('\\', "/");
        let low = rel.to_ascii_lowercase();
        if !safe_relative(&rel) || !low.starts_with("particles/") || !low.ends_with(".ppr") {
            return Err(bad("Only installed particles/*.ppr resources allowed"));
        }
        let p = self.root.join(&rel).canonicalize()?;
        if !p.starts_with(&self.root) {
            return Err(bad("PPR outside game directory"));
        }
        let text = read_small(&p)?;
        let mut section = String::new();
        let mut names = HashMap::new();
        let mut records = Vec::new();
        let mut warnings = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with('[') && l.ends_with(']') {
                section = l[1..l.len() - 1].to_ascii_lowercase();
                continue;
            }
            let Some((key, value)) = l.split_once('=') else {
                continue;
            };
            match section.as_str() {
                "particles" => {
                    let mut fields = value.split(';');
                    if !fields
                        .next()
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("PARTICLES"))
                    {
                        continue;
                    }
                    let name = fields.next().unwrap_or("").trim().to_ascii_uppercase();
                    let mut params = [0.; 72];
                    // Legacy PPRs may end after LifeSourceTimeDelta. Omitted scales are neutral.
                    params[60..64].fill(1.);
                    let mut n = 0;
                    for (i, v) in fields.take(72).enumerate() {
                        params[i] = num(v);
                        n = i + 1;
                    }
                    if n < 42 || name.is_empty() {
                        warnings.push(format!("Malformed emitter {}", key.trim()));
                        continue;
                    }
                    if records.len() >= MAX_EMITTERS {
                        return Err(bad("Too many PPR emitters"));
                    }
                    let id = key
                        .trim()
                        .get(8..)
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(records.len() + 1);
                    records.push((id, name, params));
                }
                "names" => {
                    if let Some(id) = key.trim().get(4..).and_then(|v| v.parse::<usize>().ok()) {
                        names.insert(id, value.trim().to_owned());
                    }
                }
                "rules" => {
                    if value.trim() != "0;0" {
                        warnings.push(format!(
                            "Unsupported emitter rule {}={}",
                            key.trim(),
                            value.trim()
                        ));
                    }
                }
                "flags" => {
                    if num(value) != 0. {
                        warnings.push(format!("Global PPR flag {} not simulated", key.trim()));
                    }
                }
                _ => {}
            }
        }
        let mut emitters = Vec::new();
        for (id, material, params) in records {
            let Some((path, additive, opacity)) = self.material(&material) else {
                warnings.push(format!("Original MAT/texture missing: {material}"));
                continue;
            };
            let mut textures = vec![path];
            let first = params[56].round().clamp(0., 9999.) as usize;
            let last = params[57].round().clamp(0., 9999.) as usize;
            if let Some(base) = material
                .get(..material.len().saturating_sub(2))
                .filter(|_| first < last && material.len() >= 2)
            {
                let mut animation = Vec::new();
                for j in first..=last.min(first + MAX_FRAMES - 1) {
                    let name = format!("{base}{j:02}");
                    if let Some((t, _, _)) = self.material(&name) {
                        animation.push(t)
                    } else {
                        warnings.push(format!("Missing animation MAT {name}"));
                    }
                }
                if !animation.is_empty() {
                    textures = animation;
                }
            }
            emitters.push(Emitter {
                name: names
                    .remove(&id)
                    .unwrap_or_else(|| format!("{material} #{id}")),
                material,
                textures,
                additive,
                opacity,
                horizontal: params[65] != 0.,
                orientation: params[64] != 0.,
                params,
            });
        }
        if emitters.is_empty() {
            return Err(bad("PPR contains no renderable original emitters"));
        }
        let continuous = emitters.iter().any(|e| e.source_end().is_none());
        let duration = emitters
            .iter()
            .map(|e| {
                e.source_end().unwrap_or(5.) + e.max_life() + (e.f(52) + e.f(53).max(0.)) * 0.001
            })
            .fold(0.05, f32::max)
            .clamp(0.05, 120.);
        Ok(Effect {
            relative: rel,
            emitters,
            duration,
            continuous,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deterministic_lifetime() {
        let mut params = [0.; 72];
        // Legacy PPRs may end after LifeSourceTimeDelta. Omitted scales are neutral.
        params[60..64].fill(1.);
        params[2] = 1.;
        params[3] = 1.;
        params[4] = 10.;
        params[5] = u32::MAX as f64;
        params[6] = u32::MAX as f64;
        params[19] = 10.;
        params[21] = 20.;
        params[23] = 2.;
        params[25] = 100.;
        params[27] = 1000.;
        params[41] = 1.;
        params[60] = 1.;
        params[61] = 1.;
        params[62] = 1.;
        params[63] = 1.;
        let e = Effect {
            relative: "test".into(),
            duration: 1.,
            continuous: false,
            warnings: vec![],
            emitters: vec![Emitter {
                name: "x".into(),
                material: "x".into(),
                textures: vec![PathBuf::from("a")],
                additive: false,
                opacity: 1.,
                horizontal: false,
                orientation: false,
                params,
            }],
        };
        assert_eq!(e.sample(0.5, 1).len(), 2);
        assert!((e.sample(0.5, 1)[0].size[0] - 0.15).abs() < 1e-6);
        assert!(e.sample(1., 1).is_empty());
        assert_eq!(e.sample(0.5, 1)[0].rgba, e.sample(0.5, 1)[0].rgba);
    }
}

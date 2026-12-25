//! Bounded Rust reader for the original RF2 skeleton and camera ports.
//! Based on bp-lua's documented format (rf2-format.md); no asset conversion.
use crate::{
    project::CameraKey,
    rig::{anatomical_kind, BoneEdit, ConstraintTarget, LimbKind, LookAt, PoseSample, TwoBoneIk},
};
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
// Native model matrices use row vectors. For an authored rigid attachment,
// preserve the prop-to-hand transform, including the original prop animation.
fn inverse_rigid(m: M) -> M {
    let mut inv = [[0.; 4]; 4];
    for i in 0..3 {
        for j in 0..3 {
            inv[i][j] = m[j][i];
        }
    }
    inv[3][3] = 1.;
    for j in 0..3 {
        inv[3][j] = -(0..3).map(|i| m[3][i] * inv[i][j]).sum::<f64>();
    }
    inv
}
fn attached_prop(original_prop: M, original_hand: M, edited_hand: M) -> M {
    mul(
        mul(original_prop, inverse_rigid(original_hand)),
        edited_hand,
    )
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
        self.sampled_pose(PoseSample::frame(f as u16), rest, edits)
    }
    fn sampled_pose(
        &self,
        sample: PoseSample,
        rest: bool,
        edits: &[BoneEdit],
    ) -> io::Result<Vec<M>> {
        let mut out = Vec::with_capacity(self.bones.len());
        let read = |b: &Bone, f: f32| -> io::Result<([f64; 4], [f64; 3])> {
            if !f.is_finite() || f < 0. || f > (self.frames.saturating_sub(1)) as f32 {
                return Err(bad("RF2 sample frame outside tape"));
            }
            let lo = f.floor() as usize;
            let hi = (lo + 1).min(self.frames.saturating_sub(1) as usize);
            let u = (f - f.floor()) as f64;
            let q0 = b.rotation.quat(lo)?;
            let p0 = b.position.pos(lo)?;
            if u == 0. || hi == lo {
                return Ok((q0, p0));
            }
            let q = slerp(q0, b.rotation.quat(hi)?, u);
            let p1 = b.position.pos(hi)?;
            Ok((q, std::array::from_fn(|k| p0[k] + (p1[k] - p0[k]) * u)))
        };
        for (i, b) in self.bones.iter().enumerate() {
            let mut local = if rest {
                b.bind
            } else {
                let (mut q, mut p) = read(b, sample.frame)?;
                if let Some(previous) = sample.previous {
                    let (old_q, old_p) = read(b, previous)?;
                    let u = if sample.weight.is_finite() {
                        sample.weight.clamp(0., 1.) as f64
                    } else {
                        1.
                    };
                    if u == 0. {
                        q = old_q;
                        p = old_p;
                    } else if u < 1. {
                        q = slerp(old_q, q, u);
                        p = std::array::from_fn(|k| old_p[k] + (p[k] - old_p[k]) * u);
                    }
                }
                mul(mat(q, p), b.bind)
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
type V = [f64; 3];
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: V, s: f64) -> V {
    a.map(|v| v * s)
}
fn dot(a: V, b: V) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V) -> Option<V> {
    let len = norm(a);
    (len.is_finite() && len > 1e-8).then(|| scale(a, 1. / len))
}
fn position(m: M) -> V {
    [m[3][0], m[3][1], m[3][2]]
}
fn direction(v: V, m: M) -> V {
    std::array::from_fn(|k| (0..3).map(|j| v[j] * m[j][k]).sum())
}
fn point(t: &ConstraintTarget) -> Option<V> {
    match t {
        ConstraintTarget::Point(v) if v.iter().all(|x| x.is_finite() && x.abs() < 100000.) => {
            Some(v.map(|x| x as f64 * 100.))
        }
        _ => None,
    }
}
fn perpendicular(v: V) -> V {
    let i = (0..3)
        .min_by(|&a, &b| v[a].abs().total_cmp(&v[b].abs()))
        .unwrap_or(0);
    let mut basis = [0.; 3];
    basis[i] = 1.;
    unit(cross(v, basis)).unwrap_or([1., 0., 0.])
}
/// Rotation mapping native model-space vector `from` to `to`, row-vector convention.
fn rotation_between(from: V, to: V, weight: f64, limit: f64) -> Option<M> {
    let a = unit(from)?;
    let b = unit(to)?;
    if !weight.is_finite() || weight <= 0. || !limit.is_finite() || limit <= 0. {
        return None;
    }
    let angle = dot(a, b).clamp(-1., 1.).acos();
    let angle = angle.min(limit) * weight.clamp(0., 1.);
    if angle < 1e-8 {
        return None;
    }
    let axis = unit(cross(a, b)).unwrap_or_else(|| perpendicular(a));
    let (sn, cs) = (angle * 0.5).sin_cos();
    let q = [axis[0] * sn, axis[1] * sn, axis[2] * sn, cs];
    let m = mat(q, [0.; 3]);
    Some(std::array::from_fn(|i| std::array::from_fn(|j| m[j][i])))
}
/// World-space pivot transform for one native hierarchy subtree. Bone lengths and skin matrices
/// are preserved because this is rigid, unlike interpolation of final skinning matrices.
fn rotate_subtree(pose: &mut [M], parents: &[Option<usize>], id: usize, r: M) {
    let pivot = position(pose[id]);
    let mut change = r;
    let delta = sub(pivot, direction(pivot, r));
    change[3][..3].copy_from_slice(&delta);
    let mut selected = vec![false; pose.len()];
    selected[id] = true;
    for i in id..pose.len() {
        if i != id {
            selected[i] = parents[i].is_some_and(|p| selected[p]);
        }
        if selected[i] {
            pose[i] = mul(pose[i], change);
        }
    }
}
fn aim(
    pose: &mut [M],
    parents: &[Option<usize>],
    id: usize,
    axis: V,
    target: V,
    weight: f64,
    limit: f64,
) {
    let p = position(pose[id]);
    let current = direction(axis, pose[id]);
    if let Some(r) = rotation_between(current, sub(target, p), weight, limit) {
        rotate_subtree(pose, parents, id, r);
    }
}
fn basis(m: M) -> Option<M> {
    let x = unit([m[0][0], m[0][1], m[0][2]])?;
    let b = [m[1][0], m[1][1], m[1][2]];
    let y = unit(sub(b, scale(x, dot(b, x))))?;
    let z = unit(cross(x, y))?;
    if dot(z, [m[2][0], m[2][1], m[2][2]]) <= 0. {
        return None;
    }
    Some([
        [x[0], x[1], x[2], 0.],
        [y[0], y[1], y[2], 0.],
        [z[0], z[1], z[2], 0.],
        [0., 0., 0., 1.],
    ])
}
fn transpose(m: M) -> M {
    std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]))
}
/// Inverse of native `mat` quaternion rotation. Basis passed here is orthonormal.
fn matrix_quat(m: M) -> [f64; 4] {
    let r = m;
    let trace = r[0][0] + r[1][1] + r[2][2];
    if trace > 0. {
        let s = (trace + 1.).sqrt() * 2.;
        [
            (r[2][1] - r[1][2]) / s,
            (r[0][2] - r[2][0]) / s,
            (r[1][0] - r[0][1]) / s,
            s * 0.25,
        ]
    } else if r[0][0] > r[1][1] && r[0][0] > r[2][2] {
        let s = (1. + r[0][0] - r[1][1] - r[2][2]).max(0.).sqrt() * 2.;
        [
            s * 0.25,
            (r[0][1] + r[1][0]) / s,
            (r[0][2] + r[2][0]) / s,
            (r[2][1] - r[1][2]) / s,
        ]
    } else if r[1][1] > r[2][2] {
        let s = (1. + r[1][1] - r[0][0] - r[2][2]).max(0.).sqrt() * 2.;
        [
            (r[0][1] + r[1][0]) / s,
            s * 0.25,
            (r[1][2] + r[2][1]) / s,
            (r[0][2] - r[2][0]) / s,
        ]
    } else {
        let s = (1. + r[2][2] - r[0][0] - r[1][1]).max(0.).sqrt() * 2.;
        [
            (r[0][2] + r[2][0]) / s,
            (r[1][2] + r[2][1]) / s,
            s * 0.25,
            (r[1][0] - r[0][1]) / s,
        ]
    }
}
fn oriented_end(
    pose: &mut [M],
    parents: &[Option<usize>],
    end: usize,
    native: M,
    locked: Option<[[f32; 3]; 3]>,
    weight: f64,
) {
    let (Some(current), Some(original)) = (basis(pose[end]), basis(native)) else {
        return;
    };
    let goal = locked
        .and_then(|rows| {
            basis(std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    if i < 3 && j < 3 {
                        rows[i][j] as f64
                    } else if i == 3 && j == 3 {
                        1.
                    } else {
                        0.
                    }
                })
            }))
        })
        .map(|desired| {
            let delta = mul(transpose(original), desired);
            let q = slerp([0., 0., 0., 1.], matrix_quat(delta), weight.clamp(0., 1.));
            mul(original, mat(q, [0.; 3]))
        })
        .unwrap_or(original);
    // Undo positional solver's wrist/ankle twist, preserving original orientation unless
    // explicitly locked. A pinned basis blends with the *current* native basis by weight.
    let delta = mul(transpose(current), goal);
    rotate_subtree(pose, parents, end, delta);
}
fn project_plane(v: V, axis: V) -> V {
    sub(v, scale(axis, dot(v, axis)))
}
fn mix_side(a: V, b: V, axis: V, weight: f64) -> V {
    // Angular interpolation in the plane. Linear lerp is unstable at antipodal poles.
    let angle = dot(axis, cross(a, b)).atan2(dot(a, b).clamp(-1., 1.));
    let (sn, cs) = (angle * weight.clamp(0., 1.)).sin_cos();
    unit(add(scale(a, cs), scale(cross(axis, a), sn))).unwrap_or(a)
}
/// Analytic anatomical two-segment IK in original model space. Native bone lengths are never
/// stretched; elbows/knees use captured pole or anatomical fallback rather than changing sides
/// near straight poses. Pin weights blend both endpoint and bend plane, plus wrist/ankle basis.
fn solve_two(
    pose: &mut [M],
    parents: &[Option<usize>],
    ids: [usize; 3],
    target: V,
    pole: Option<V>,
    orientation: Option<[[f32; 3]; 3]>,
    weight: f64,
    kind: LimbKind,
) {
    if !weight.is_finite() || weight <= 0. {
        return;
    }
    let weight = weight.clamp(0., 1.);
    let [a, b, c] = ids;
    let saved_end = pose[c];
    let root = position(pose[a]);
    let mid = position(pose[b]);
    let tip = position(pose[c]);
    let l = norm(sub(mid, root));
    let m = norm(sub(tip, mid));
    if !l.is_finite() || !m.is_finite() || l < 1e-5 || m < 1e-5 {
        return;
    }
    let total = l + m;
    let target = add(tip, scale(sub(target, tip), weight));
    let ray = sub(target, root);
    let Some(axis) = unit(ray)
        .or_else(|| unit(sub(tip, root)))
        .or_else(|| unit(sub(mid, root)))
    else {
        return;
    };
    let native_d = norm(sub(tip, root));
    // Prevent new extreme fold-back: a normal human joint has roughly 155 degrees max flexion.
    // Preserve native animation if it was already folded further, or exactly straight.
    let fold = (l * l + m * m + 2. * l * m * (155_f64.to_radians()).cos())
        .max(0.)
        .sqrt();
    let min_d = fold.min(native_d).max((l - m).abs() + 1e-6);
    let max_d = (total - 1e-6).max(native_d.min(total)).max(min_d);
    let d = norm(ray).clamp(min_d, max_d);
    let native_bend = project_plane(sub(mid, root), axis);
    let preferred = project_plane(kind.fallback().map(|x| x as f64), axis);
    let pole_side = pole
        .map(|p| project_plane(sub(p, root), axis))
        .filter(|v| norm(*v) > total * 0.015)
        .and_then(unit);
    let default_side = unit(preferred)
        .or(pole_side)
        .or_else(|| unit(native_bend))
        .unwrap_or_else(|| perpendicular(axis));
    // SDK idle/step frames really contain bent-side magnitudes < 1mm. Their tiny numerical
    // sign has no anatomical meaning; use the pre-captured stable pole or native fallback.
    let native_side = if norm(native_bend) > total * 0.035 {
        unit(native_bend).unwrap_or(default_side)
    } else {
        pole_side.unwrap_or(default_side)
    };
    let side = mix_side(native_side, pole_side.unwrap_or(native_side), axis, weight);
    let x = (l * l - m * m + d * d) / (2. * d);
    let h = (l * l - x * x).max(0.).sqrt();
    let elbow = add(root, add(scale(axis, x), scale(side, h)));
    let end = add(root, scale(axis, d));
    if let Some(r) = rotation_between(sub(mid, root), sub(elbow, root), 1., std::f64::consts::PI) {
        rotate_subtree(pose, parents, a, r);
    }
    let mid = position(pose[b]);
    let tip = position(pose[c]);
    if let Some(r) = rotation_between(sub(tip, mid), sub(end, mid), 1., std::f64::consts::PI) {
        rotate_subtree(pose, parents, b, r);
    }
    oriented_end(pose, parents, c, saved_end, orientation, weight);
}
/// Native model tape, evaluated with the documented skinning matrix A * W(frame).
pub struct PoseTape(Skeleton, std::sync::OnceLock<Option<(usize, V, V)>>);
impl PoseTape {
    pub fn read(data: &[u8]) -> io::Result<Self> {
        Ok(Self(Skeleton::read(data)?, std::sync::OnceLock::new()))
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
        self.evaluate_sample(PoseSample::frame(frame), rest, edits, &[], &[])
    }
    /// A native local frame blend followed by FK edits, look-at, then two-bone IK.
    /// All constraint point targets are in model-local metres; remote Actor targets must first
    /// be resolved by the scene renderer. Names guard against skeleton reassignment.
    pub fn evaluate_sample(
        &self,
        sample: PoseSample,
        rest: bool,
        edits: &[BoneEdit],
        look_at: &[LookAt],
        ik: &[TwoBoneIk],
    ) -> io::Result<(Vec<[[f32; 4]; 4]>, Vec<[[f32; 4]; 4]>)> {
        if !rest && self.0.frames == 0 {
            return Err(bad("RF2 animation tape empty"));
        }
        let mut pose = self.0.sampled_pose(sample, rest, edits)?;
        let parents = self.0.bones.iter().map(|b| b.parent).collect::<Vec<_>>();
        for c in look_at.iter().take(128) {
            if !self.0.bones.get(c.bone).is_some_and(|b| b.name == c.name) {
                continue;
            }
            if let Some(target) = point(&c.target) {
                aim(
                    &mut pose,
                    &parents,
                    c.bone,
                    self.look_axis(c),
                    target,
                    c.weight as f64,
                    (c.max_angle as f64).to_radians(),
                );
            }
        }
        for c in ik.iter().take(128) {
            let Some(kind) = anatomical_kind(&c.names) else {
                continue;
            };
            let ids = [c.root, c.middle, c.end];
            if !ids
                .iter()
                .zip(&c.names)
                .all(|(&i, n)| self.0.bones.get(i).is_some_and(|b| b.name == *n))
                || parents[c.middle] != Some(c.root)
                || parents[c.end] != Some(c.middle)
            {
                continue;
            }
            if let Some(target) = point(&c.target) {
                let pole = c
                    .pole
                    .filter(|p| p.iter().all(|v| v.is_finite()))
                    .map(|p| p.map(|v| v as f64 * 100.));
                solve_two(
                    &mut pose,
                    &parents,
                    ids,
                    target,
                    pole,
                    c.orientation,
                    c.weight as f64,
                    kind,
                );
            }
        }
        // The SDK doctor model has an independently animated folder root
        // ("papka"), originally held in Bip01 L Hand. When a hand/body pose
        // changes, preserve its original animated relative transformation.
        // Do not override an explicitly edited prop or authored constraint.
        if !rest
            && (edits.iter().any(|e| *e != BoneEdit::default())
                || !look_at.is_empty()
                || !ik.is_empty())
        {
            let prop = self
                .0
                .bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case("papka") && b.parent.is_none());
            let hand = self
                .0
                .bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case("Bip01 L Hand"));
            if let (Some(prop), Some(hand)) = (prop, hand) {
                let authored = edits.get(prop).is_some_and(|e| *e != BoneEdit::default())
                    || look_at.iter().any(|c| c.bone == prop)
                    || ik.iter().any(|c| [c.root, c.middle, c.end].contains(&prop));
                if !authored && !self.0.bones.iter().any(|b| b.parent == Some(prop)) {
                    let original = self.0.sampled_pose(sample, false, &[])?;
                    // Only the known held prop, not an arbitrary independent object.
                    if norm(sub(position(original[prop]), position(original[hand]))) < 35. {
                        pose[prop] = attached_prop(original[prop], original[hand], pose[hand]);
                    }
                }
            }
        }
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
    fn look_axis(&self, c: &LookAt) -> V {
        let stored = c.axis.map(|v| v as f64);
        // Previous releases automatically stored +Z converted using the raw bind
        // sequence. Only replace this exact legacy head direction, not user axes.
        if let Some((head, legacy, native)) = *self.1.get_or_init(|| {
            let (head, _) = crate::rig::head_bone(&self.bone_info())?;
            let rest = self.0.edited_pose(0, true, &[]).ok()?;
            let actual = self.0.edited_pose(0, self.0.frames == 0, &[]).ok()?;
            let convert = |m: M| unit([m[0][2], m[1][2], m[2][2]]);
            Some((head, convert(rest[head])?, convert(actual[head])?))
        }) {
            if c.bone == head && unit(stored).is_some_and(|s| dot(s, legacy) > 0.99999) {
                return native;
            }
        }
        stored
    }
    /// Convert a model-space direction in the original decoded RF2 frame zero into local bone
    /// coordinates. The SDK's stored bind matrices alone do NOT orient faces in model space:
    /// e.g. kir_cia bind +Z transforms near local -X, actual frame zero +Z near local -Y.
    /// All inspected native gameplay actors face model +Z at frame zero.
    pub fn local_axis_for_direction(&self, bone: usize, model_dir: [f32; 3]) -> Option<[f32; 3]> {
        let pose = self.0.edited_pose(0, self.0.frames == 0, &[]).ok()?;
        let m = *pose.get(bone)?;
        let d = unit(model_dir.map(|v| v as f64))?;
        let local: V = std::array::from_fn(|i| dot(d, [m[i][0], m[i][1], m[i][2]]));
        unit(local).map(|v| v.map(|x| x as f32))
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
    fn at(p: V) -> M {
        mat([0., 0., 0., 1.], p)
    }
    fn near(a: V, b: V) -> bool {
        norm(sub(a, b)) < 1e-5
    }
    #[test]
    fn native_prop_preserves_relative_transform_after_hand_edit() {
        let p = at([20., 25., 30.]);
        let h = at([10., 20., 25.]);
        let changed = mat(
            [0., 0., 0.7071067811865475, 0.7071067811865475],
            [500., 200., 100.],
        );
        let moved = attached_prop(p, h, changed);
        let before = mul(p, inverse_rigid(h));
        let after = mul(moved, inverse_rigid(changed));
        for i in 0..4 {
            for j in 0..4 {
                assert!((before[i][j] - after[i][j]).abs() < 1e-8);
            }
        }
    }
    #[test]
    #[ignore = "requires original SDK DOCTOR.RF2"]
    fn sdk_doctor_folder_follows_edited_hand_but_respects_prop_edit() {
        let game = crate::asset::GameRoot::detect().unwrap();
        let data = std::fs::read(game.0.join("RF2/cutscenes/SCENE-12/DOCTOR.RF2")).unwrap();
        let tape = PoseTape::read(&data).unwrap();
        let names = tape.bone_info();
        let prop = names
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case("papka"))
            .unwrap();
        let hand = names
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case("Bip01 L Hand"))
            .unwrap();
        let mut edits = vec![BoneEdit::default(); names.len()];
        // Move the hand explicitly; folder must retain the original relation.
        edits[hand].translation = [0.6, 0.3, 0.2];
        let (_, before) = tape.evaluate(494, false, &[]).unwrap();
        let (_, after) = tape.evaluate(494, false, &edits).unwrap();
        let m = |x: [[f32; 4]; 4]| x.map(|r| r.map(|v| v as f64));
        let a = mul(m(before[prop]), inverse_rigid(m(before[hand])));
        let b = mul(m(after[prop]), inverse_rigid(m(after[hand])));
        assert!(near(position(a), position(b)));
        edits[prop].translation = [0.2, 0., 0.];
        let (_, explicit) = tape.evaluate(494, false, &edits).unwrap();
        assert!(!near(position(m(explicit[prop])), position(m(after[prop]))));
    }
    #[test]
    fn native_row_rotation_and_look_at_subtree() {
        let parents = [None, Some(0), None];
        let mut pose = [at([1., 0., 0.]), at([2., 0., 0.]), at([3., 4., 5.])];
        aim(
            &mut pose,
            &parents,
            0,
            [1., 0., 0.],
            [1., 1., 0.],
            1.,
            std::f64::consts::PI,
        );
        assert!(near(direction([1., 0., 0.], pose[0]), [0., 1., 0.]));
        assert!(near(position(pose[0]), [1., 0., 0.]));
        assert!(near(position(pose[1]), [1., 1., 0.]));
        assert_eq!(pose[2], at([3., 4., 5.]));
        let r = rotation_between([1., 0., 0.], [-1., 0., 0.], 1., std::f64::consts::PI).unwrap();
        assert!(near(direction([1., 0., 0.], r), [-1., 0., 0.]));
    }
    #[test]
    fn analytic_ik_keeps_lengths_and_limits_unreachable_target() {
        let parents = [None, Some(0), Some(1), None];
        let base = [
            at([0., 0., 0.]),
            at([1., 0., 0.]),
            at([1., 1., 0.]),
            at([0., 0., 5.]),
        ];
        let mut pose = base;
        let target = [0.1, 1.2, 0.4];
        solve_two(
            &mut pose,
            &parents,
            [0, 1, 2],
            target,
            None,
            None,
            1.,
            LimbKind::RightArm,
        );
        assert!(near(position(pose[2]), target));
        assert!((norm(sub(position(pose[1]), position(pose[0]))) - 1.).abs() < 1e-6);
        assert!((norm(sub(position(pose[2]), position(pose[1]))) - 1.).abs() < 1e-6);
        assert_eq!(pose[3], base[3]);
        solve_two(
            &mut pose,
            &parents,
            [0, 1, 2],
            [5., 0., 0.],
            None,
            None,
            1.,
            LimbKind::RightArm,
        );
        assert!(near(position(pose[2]), [2., 0., 0.]));
        let prev = pose;
        solve_two(
            &mut pose,
            &parents,
            [0, 1, 2],
            [0., 0., 0.],
            None,
            None,
            0.,
            LimbKind::RightArm,
        );
        assert_eq!(pose, prev);
    }
    #[test]
    fn partial_weight_blends_pole_and_preserves_end_orientation() {
        let parents = [None, Some(0), Some(1), Some(2)];
        let original = [
            at([0., 0., 0.]),
            at([1., 0., 0.]),
            at([1., 1., 0.]),
            at([1., 1.4, 0.]),
        ];
        let mut pose = original;
        let target = [1., 1., 0.];
        let pole = Some([-1., 2., 0.]);
        solve_two(
            &mut pose,
            &parents,
            [0, 1, 2],
            target,
            pole,
            None,
            0.01,
            LimbKind::RightArm,
        );
        assert!(
            norm(sub(position(pose[1]), position(original[1]))) < 0.05,
            "small IK weight must not force full pole switch"
        );
        assert!(near(position(pose[2]), target));
        assert!(near(direction([1., 0., 0.], pose[2]), [1., 0., 0.]));
        assert!(near(
            sub(position(pose[3]), position(pose[2])),
            [0., 0.4, 0.]
        ));
        let locked = [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]];
        let mut pose = original;
        solve_two(
            &mut pose,
            &parents,
            [0, 1, 2],
            target,
            None,
            Some(locked),
            0.5,
            LimbKind::RightArm,
        );
        let q = direction([1., 0., 0.], pose[2]);
        assert!((q[0] - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        assert!((q[1] - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-5);
    }
    #[test]
    #[ignore = "requires original SDK RF2 resources"]
    fn sdk_pelvis_rotation_keeps_pinned_hand_and_stable_orientation() {
        let game = crate::asset::GameRoot::detect().unwrap();
        let tape =
            PoseTape::read(&std::fs::read(game.0.join("RF2/actors/kir_cia.rf2")).unwrap()).unwrap();
        let info = tape.bone_info();
        let selected = info
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case("Bip01 R Forearm"))
            .unwrap();
        let ([root, middle, end], names) = crate::rig::limb_chain(&info, selected).unwrap();
        let kind = crate::rig::anatomical_kind(&names).unwrap();
        let pelvis = info
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().contains("pelvis"))
            .unwrap();
        let p = |m: [[f32; 4]; 4]| [m[3][0], m[3][1], m[3][2]];
        let frame = 100;
        let base = tape.evaluate(frame, false, &[]).unwrap().1;
        let point = p(base[end]);
        let pole = crate::rig::initial_pole(p(base[root]), p(base[middle]), point, kind).unwrap();
        let orientation = crate::rig::orientation_rows(std::array::from_fn(|i| {
            std::array::from_fn(|j| base[end][i][j])
        }))
        .unwrap();
        let constraint = TwoBoneIk {
            root,
            middle,
            end,
            names,
            target: ConstraintTarget::Point(point),
            pole: Some(pole),
            orientation: Some(orientation),
            weight: 1.,
        };
        let mut n_reached = 0;
        let mut n_limited = 0;
        let mut worst = 0_f64;
        let mut prev_elbow = None;
        // Changing the pelvis local rotation is equivalent to editing that native skeleton bone
        // while the hand's world pin remains fixed (the actor matrix itself is unchanged here).
        for yaw in [-25., -20., -15., -10., -5., 0., 5., 10., 15., 20., 25.] {
            let mut edits = vec![BoneEdit::default(); info.len()];
            edits[pelvis].rotation = [0., yaw, 0.];
            let native = tape.evaluate(frame, false, &edits).unwrap().1;
            let got = tape
                .evaluate_sample(
                    PoseSample::frame(frame),
                    false,
                    &edits,
                    &[],
                    &[constraint.clone()],
                )
                .unwrap()
                .1;
            let x = p(got[root]).map(|v| v as f64);
            let y = p(got[middle]).map(|v| v as f64);
            let z = p(got[end]).map(|v| v as f64);
            let rx = p(native[root]).map(|v| v as f64);
            let ry = p(native[middle]).map(|v| v as f64);
            let rz = p(native[end]).map(|v| v as f64);
            let l = norm(sub(ry, rx));
            let m = norm(sub(rz, ry));
            let desired = point.map(|v| v as f64);
            let dist = norm(sub(desired, x));
            let residual = norm(sub(z, desired));
            assert!((norm(sub(y, x)) - l).abs() < 1e-5 && (norm(sub(z, y)) - m).abs() < 1e-5);
            let fold = (l * l + m * m + 2. * l * m * (155_f64.to_radians()).cos())
                .max(0.)
                .sqrt()
                .min(norm(sub(rz, rx)));
            if dist <= l + m && dist >= fold {
                n_reached += 1;
                worst = worst.max(residual);
                assert!(
                    residual < 0.001,
                    "reachable pin moved {residual} m at pelvis {yaw}"
                );
            } else {
                n_limited += 1;
                assert!(
                    (residual - (dist - (l + m)).max(fold - dist).max(0.)).abs() < 0.001,
                    "unreachable pin must clamp to length"
                );
            }
            let rows = crate::rig::orientation_rows(std::array::from_fn(|i| {
                std::array::from_fn(|j| got[end][i][j])
            }))
            .unwrap();
            for i in 0..3 {
                assert!(
                    norm(sub(
                        rows[i].map(|v| v as f64),
                        orientation[i].map(|v| v as f64)
                    )) < 0.002,
                    "pinned wrist twisted"
                );
            }
            if let Some(prev) = prev_elbow {
                assert!(
                    norm(sub(y, prev)) < 0.25,
                    "elbow jumped between adjacent pelvis keys"
                );
            }
            prev_elbow = Some(y);
        }
        println!("SDK pelvis pin: {n_reached} reachable, {n_limited} reach-limited, worst reachable {worst:.6}m; wrist orientation preserved");
        assert!(n_reached >= 5);
    }
    #[test]
    #[ignore = "requires original SDK RF2 resources"]
    fn sdk_head_axis_uses_real_original_frame_not_bind_pose() {
        let game = crate::asset::GameRoot::detect().unwrap();
        for file in ["kir_cia.rf2", "act_guntrader.rf2", "kir_driver.rf2"] {
            let t = PoseTape::read(&std::fs::read(game.0.join("RF2/actors").join(file)).unwrap())
                .unwrap();
            let (head, name) = crate::rig::head_bone(&t.bone_info()).unwrap();
            assert!(name.eq_ignore_ascii_case("GR_01_HEAD"));
            let axis = t.local_axis_for_direction(head, [0., 0., 1.]).unwrap();
            let pose = t.0.pose(0).unwrap();
            let forward = unit(direction(axis.map(|v| v as f64), pose[head])).unwrap();
            assert!(
                dot(forward, [0., 0., 1.]) > 0.9999,
                "{file}: wrong face axis"
            );
            let target = add(position(pose[head]), [100., 15., 120.]);
            let look = LookAt {
                bone: head,
                name,
                target: ConstraintTarget::Point(target.map(|v| v as f32 / 100.)),
                axis,
                weight: 1.,
                max_angle: 80.,
            };
            let mut legacy = look.clone();
            let old = t.0.edited_pose(0, true, &[]).unwrap()[head];
            legacy.axis = unit([old[0][2], old[1][2], old[2][2]])
                .unwrap()
                .map(|x| x as f32);
            let (_, bones) = t
                .evaluate_sample(PoseSample::frame(0), false, &[], &[look], &[])
                .unwrap();
            let (_, legacy_bones) = t
                .evaluate_sample(PoseSample::frame(0), false, &[], &[legacy], &[])
                .unwrap();
            for i in 0..3 {
                assert!(
                    norm(sub(
                        [bones[head][i][0], bones[head][i][1], bones[head][i][2]].map(|v| v as f64),
                        [
                            legacy_bones[head][i][0],
                            legacy_bones[head][i][1],
                            legacy_bones[head][i][2]
                        ]
                        .map(|v| v as f64)
                    )) < 0.0001,
                    "{file}: legacy head axis was not repaired"
                );
            }
            let m = bones[head].map(|r| r.map(|v| v as f64));
            let a = unit(direction(axis.map(|v| v as f64), m)).unwrap();
            let b = unit(sub(scale(target, 0.01), position(m))).unwrap();
            assert!(dot(a, b) > 0.9999, "{file}: native look-at failed");
        }
    }
    #[test]
    #[ignore = "requires native installed RF2 resources"]
    fn native_sdk_pose_blend_and_ik() {
        let game = crate::asset::GameRoot::detect().unwrap();
        let tape =
            PoseTape::read(&std::fs::read(game.0.join("RF2/actors/kir_cia.rf2")).unwrap()).unwrap();
        assert!(tape.frames() > 20);
        let a = tape.evaluate(0, false, &[]).unwrap();
        let b = tape.evaluate(20, false, &[]).unwrap();
        let sample = |weight| PoseSample {
            frame: 20.,
            previous: Some(0.),
            weight,
        };
        assert_eq!(
            a,
            tape.evaluate_sample(sample(0.), false, &[], &[], &[])
                .unwrap()
        );
        assert_eq!(
            b,
            tape.evaluate_sample(sample(1.), false, &[], &[], &[])
                .unwrap()
        );
        let mixed = tape
            .evaluate_sample(sample(0.5), false, &[], &[], &[])
            .unwrap();
        assert_ne!(mixed.0, a.0);
        assert_ne!(mixed.0, b.0);
        let info = tape.bone_info();
        let end = info
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().replace(' ', "").ends_with("rhand"))
            .expect("native right hand");
        let ([root, middle, end], names) = crate::rig::limb_chain(&info, end).unwrap();
        let tip = position(mixed.1[end].map(|r| r.map(|f| f as f64)));
        let origin = position(mixed.1[root].map(|r| r.map(|f| f as f64)));
        let target = add(origin, scale(sub(tip, origin), 0.8));
        let constraint = TwoBoneIk {
            root,
            middle,
            end,
            names,
            target: ConstraintTarget::Point(target.map(|f| f as f32)),
            pole: None,
            orientation: None,
            weight: 1.,
        };
        let ik = tape
            .evaluate_sample(sample(0.5), false, &[], &[], &[constraint])
            .unwrap();
        let new_tip = position(ik.1[end].map(|r| r.map(|f| f as f64)));
        assert!(
            norm(sub(new_tip, target)) < 0.005,
            "native end effector didn't follow target: {new_tip:?} vs {target:?}"
        );
    }
    #[test]
    fn invalid() {
        assert!(camera_keys(&[0; 100], 0, 1, 30).is_err());
    }
    #[test]
    fn unit_quat() {
        assert_eq!(quat([0, 0, 0]), [0., 0., 0., 1.]);
    }
}

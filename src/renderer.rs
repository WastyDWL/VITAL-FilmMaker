//! Standalone hardware viewport; the game executable is never opened.
use crate::{
    asset::{Catalog, ClipInfo, GameRoot, Kind},
    lightgrid::{self, CellGrid, Sample},
    material_shader::{Blend, Fx, Surface},
    model::{self, ActorModel, ModelRef},
    project::{ActorTransform, AnimationSegment, CameraKey, Track},
    rig::{ConstraintTarget, LookAt, PoseSample, TwoBoneIk},
    texture::{self, Texels},
    world::{MeshScene, Vertex},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows::{
    core::{Interface, Result},
    Win32::{Foundation::HWND, Graphics::Direct3D9::*},
};
use windows_numerics::Matrix4x4;
const FVF: u32 = D3DFVF_XYZ | D3DFVF_NORMAL | D3DFVF_DIFFUSE | D3DFVF_TEX3;
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: [f32; 3]) -> [f32; 3] {
    mul(a, 1. / dot(a, a).sqrt().max(0.00001))
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn mat(r: [[f32; 4]; 4]) -> Matrix4x4 {
    Matrix4x4 {
        M11: r[0][0],
        M12: r[0][1],
        M13: r[0][2],
        M14: r[0][3],
        M21: r[1][0],
        M22: r[1][1],
        M23: r[1][2],
        M24: r[1][3],
        M31: r[2][0],
        M32: r[2][1],
        M33: r[2][2],
        M34: r[2][3],
        M41: r[3][0],
        M42: r[3][1],
        M43: r[3][2],
        M44: r[3][3],
    }
}
#[derive(Clone, Debug)]
pub struct Camera {
    pub target: [f32; 3],
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub hfov: f32,
    /// Roll about the optical axis, radians (native RF2 camera up).
    pub roll: f32,
}
impl Camera {
    pub fn fit(s: &MeshScene) -> Self {
        let c = mul(add(s.min, s.max), 0.5);
        let d = sub(s.max, s.min);
        Self {
            target: c,
            distance: d[0].max(d[2]).max(d[1]).max(5.) * 0.78,
            yaw: 0.65,
            pitch: 0.55,
            hfov: 75.,
            roll: 0.,
        }
    }
    pub fn position(&self) -> [f32; 3] {
        add(
            self.target,
            mul(
                [
                    self.yaw.sin() * self.pitch.cos(),
                    self.pitch.sin(),
                    self.yaw.cos() * self.pitch.cos(),
                ],
                self.distance,
            ),
        )
    }
    pub fn key(&self, t: f32) -> CameraKey {
        let p = self.position();
        CameraKey {
            t,
            position: p,
            forward: unit(sub(self.target, p)),
            hfov_deg: self.hfov,
            up: Some(self.basis().1),
            interpolation: Default::default(),
        }
    }
    pub fn apply(&mut self, k: &CameraKey) {
        let f = unit(k.forward);
        self.target = add(k.position, mul(f, self.distance));
        self.yaw = (-f[0]).atan2(-f[2]);
        self.pitch = (-f[1]).clamp(-1., 1.).asin();
        self.hfov = k.hfov_deg.clamp(10., 160.);
        self.roll = 0.;
        let (right, up, _) = self.basis();
        if let Some(authored_up) = k.up.filter(|v| v.iter().all(|x| x.is_finite())) {
            let projected = sub(authored_up, mul(f, dot(authored_up, f)));
            if dot(projected, projected) > 1e-8 {
                self.roll = dot(projected, right).atan2(dot(projected, up));
            }
        }
    }
    /// Right/up/forward basis shared by projection, picking and camera keys.
    /// The yaw-derived unrolled right stays well defined at vertical shots.
    fn basis(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let f = unit(sub(self.target, self.position()));
        let r = [-self.yaw.cos(), 0., self.yaw.sin()];
        let u = unit(cross(f, r));
        let (sn, cs) = self.roll.sin_cos();
        (sub(mul(r, cs), mul(u, sn)), add(mul(u, cs), mul(r, sn)), f)
    }
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw += dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.5, 1.5)
    }
    /// Free camera look: turn around the eye, not around the scene target.
    pub fn look(&mut self, dx: f32, dy: f32) {
        let eye = self.position();
        self.yaw += dx * 0.004;
        self.pitch = (self.pitch + dy * 0.004).clamp(-1.54, 1.54);
        let offset = mul(
            [
                self.yaw.sin() * self.pitch.cos(),
                self.pitch.sin(),
                self.yaw.cos() * self.pitch.cos(),
            ],
            self.distance,
        );
        self.target = sub(eye, offset);
    }
    pub fn zoom(&mut self, d: f32) {
        self.distance = (self.distance * (-d * 0.0015).exp()).clamp(0.4, 40000.)
    }
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let (r, u, _) = self.basis();
        self.target = add(
            self.target,
            add(
                mul(r, -dx * self.distance * 0.0015),
                mul(u, dy * self.distance * 0.0015),
            ),
        );
    }
    fn view(&self) -> Matrix4x4 {
        let p = self.position();
        let (x, y, z) = self.basis();
        mat([
            [x[0], y[0], z[0], 0.],
            [x[1], y[1], z[1], 0.],
            [x[2], y[2], z[2], 0.],
            [-dot(x, p), -dot(y, p), -dot(z, p), 1.],
        ])
    }
    fn projection(&self, aspect: f32) -> Matrix4x4 {
        let x = 1. / (self.hfov.to_radians() * 0.5).tan();
        let y = x * aspect;
        let n = 0.1;
        let f = 50000.;
        let q = f / (f - n);
        mat([
            [x, 0., 0., 0.],
            [0., y, 0., 0.],
            [0., 0., q, 1.],
            [0., 0., -n * q, 0.],
        ])
    }
}
#[derive(Clone, Copy, Debug)]
pub enum GizmoHandle {
    Axis(usize, [f32; 2]),
    Plane(usize, usize, [f32; 2], [f32; 2]),
    Rotation(usize, [f32; 2]),
}
impl GizmoHandle {
    pub fn movement(self, dx: f32, dy: f32) -> [f32; 3] {
        let mut out = [0.; 3];
        match self {
            Self::Rotation(a, v) => {
                out[a] = (dx * v[0] + dy * v[1]) / (v[0] * v[0] + v[1] * v[1]).max(0.01)
            }
            Self::Axis(a, v) => {
                out[a] = (dx * v[0] + dy * v[1]) / (v[0] * v[0] + v[1] * v[1]).max(0.01)
            }
            Self::Plane(a, b, u, v) => {
                let det = u[0] * v[1] - u[1] * v[0];
                if det.abs() > 0.01 {
                    out[a] = (dx * v[1] - dy * v[0]) / det;
                    out[b] = (u[0] * dy - u[1] * dx) / det;
                }
            }
        };
        out
    }
}
fn inside_quad(p: [f32; 2], q: [[f32; 2]; 4]) -> bool {
    let mut signs = [0.; 4];
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        signs[i] = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    }
    signs.iter().all(|v| *v >= -0.01) || signs.iter().all(|v| *v <= 0.01)
}
#[derive(Clone, Copy, Debug)]
struct Bounds {
    center: [f32; 3],
    extent: [f32; 3],
}
impl Bounds {
    fn new(min: [f32; 3], max: [f32; 3]) -> Self {
        Self {
            center: mul(add(min, max), 0.5),
            extent: mul(sub(max, min), 0.5),
        }
    }
    fn vertices(v: &[Vertex]) -> Self {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for v in v {
            for k in 0..3 {
                min[k] = min[k].min(v.position[k]);
                max[k] = max[k].max(v.position[k]);
            }
        }
        Self::new(min, max)
    }
    fn transform(self, m: Matrix4x4) -> Self {
        let [x, y, z] = self.center;
        let [a, b, c] = self.extent;
        Self {
            center: [
                x * m.M11 + y * m.M21 + z * m.M31 + m.M41,
                x * m.M12 + y * m.M22 + z * m.M32 + m.M42,
                x * m.M13 + y * m.M23 + z * m.M33 + m.M43,
            ],
            extent: [
                a * m.M11.abs() + b * m.M21.abs() + c * m.M31.abs(),
                a * m.M12.abs() + b * m.M22.abs() + c * m.M32.abs(),
                a * m.M13.abs() + b * m.M23.abs() + c * m.M33.abs(),
            ],
        }
    }
}
/// Conservative AABB culling in the actual pass's D3D clip space, including reflected camera.
struct Frustum([[f32; 4]; 6]);
impl Frustum {
    fn new(view: Matrix4x4, projection: Matrix4x4) -> Self {
        let m = matrix_mul(view, projection);
        let x = [m.M11, m.M21, m.M31, m.M41];
        let y = [m.M12, m.M22, m.M32, m.M42];
        let z = [m.M13, m.M23, m.M33, m.M43];
        let w = [m.M14, m.M24, m.M34, m.M44];
        let plus = |a: [f32; 4], b: [f32; 4]| std::array::from_fn(|i| a[i] + b[i]);
        let minus = |a: [f32; 4], b: [f32; 4]| std::array::from_fn(|i| a[i] - b[i]);
        Self([
            plus(w, x),
            minus(w, x),
            plus(w, y),
            minus(w, y),
            z,
            minus(w, z),
        ])
    }
    fn visible(&self, b: Bounds, clip: Option<f32>) -> bool {
        if clip.is_some_and(|h| b.center[1] + b.extent[1] < h - 0.05) {
            return false;
        }
        self.0.iter().all(|p| {
            let n = [p[0], p[1], p[2]];
            let radius = dot(n.map(f32::abs), b.extent);
            dot(n, b.center) + p[3] + radius >= -0.05 * dot(n, n).sqrt()
        })
    }
}
#[derive(Clone)]
struct GpuBatch {
    detail: bool,
    sky_cap: bool,
    timed_color: bool,
    bounds: Bounds,
    source_index: usize,
    vb: IDirect3DVertexBuffer9,
    ib: IDirect3DIndexBuffer9,
    base: IDirect3DBaseTexture9,
    base_missing: bool,
    secondary: Option<IDirect3DBaseTexture9>,
    fx: Fx,
    layer: u8,
    light: IDirect3DBaseTexture9,
    has_lm: bool,
    n: u32,
    tri: u32,
    alpha: bool,
    filtered: bool,
    sunflower: bool,
    ignore_light: bool,
    blend: bool,
    vertex_alpha: bool,
    water: bool,
    water_tint: [f32; 4],
    water_plane: Option<f32>,
    mask: Option<IDirect3DBaseTexture9>,
}
struct GpuActor {
    id: usize,
    model: ActorModel,
    batches: Vec<GpuBatch>,
    transform: ActorTransform,
    start: f32,
    end: f32,
    animation: Option<ClipInfo>,
    segments: Vec<AnimationSegment>,
    last_sample: Option<PoseSample>,
    last_look_at: Vec<LookAt>,
    last_ik: Vec<TwoBoneIk>,
    last_parts: Option<u32>,
    ground_offset: f32,
    rig: crate::rig::Rig,
    bone_info: Vec<(String, Option<usize>)>,
    bone_names: Vec<String>,
    bone_world: Vec<Matrix4x4>,
    last_edits: Vec<crate::rig::BoneEdit>,
    resolved: Option<Matrix4x4>,
    parent_frame: Option<Matrix4x4>,
}
impl GpuActor {
    fn local_matrix(&self) -> Matrix4x4 {
        let t = &self.transform;
        let s = t.scale;
        let rot = actor_rotation(t);
        let mut m = rot;
        m.M11 *= s;
        m.M12 *= s;
        m.M13 *= s;
        m.M21 *= s;
        m.M22 *= s;
        m.M23 *= s;
        m.M31 *= s;
        m.M32 *= s;
        m.M33 *= s;
        m.M41 = t.position[0];
        m.M42 = t.position[1];
        m.M43 = t.position[2];
        // Rotate the model around its ground-adjusted pivot rather than around the RF2 origin.
        if self.rig.binding.is_none() {
            m.M41 += self.ground_offset * s * rot.M21;
            m.M42 += self.ground_offset * s * rot.M22;
            m.M43 += self.ground_offset * s * rot.M23;
        }
        m
    }
    fn matrix(&self) -> Matrix4x4 {
        self.resolved.unwrap_or_else(|| self.local_matrix())
    }
    fn visible(&self, t: f32) -> bool {
        self.active(t) && (self.rig.binding.is_none() || self.resolved.is_some())
    }
    fn gizmo_point(&self, p: [f32; 3]) -> [f32; 3] {
        self.parent_frame.map(|m| matrix_point(p, m)).unwrap_or(p)
    }
    fn gizmo_scale(&self) -> f32 {
        self.parent_frame.map(matrix_scale).unwrap_or(1.).max(0.001)
    }
    fn active(&self, t: f32) -> bool {
        t >= self.start - 0.001 && t <= self.end + 0.001
    }
    fn center(&self) -> [f32; 3] {
        matrix_point(
            mul(add(self.model.mesh.min, self.model.mesh.max), 0.5),
            self.matrix(),
        )
    }
    /// Update the original per-model/clip part mask only when it changes. Index
    /// buffers retain their full allocated capacity, so restored groups need no upload
    /// of geometry or textures; mixed triangles are filtered without deforming vertices.
    unsafe fn update_parts(&mut self, t: f32) -> Result<bool> {
        let clip = if self.rig.rest {
            None
        } else if !self.segments.is_empty() {
            self.segments
                .iter()
                .rev()
                .find(|s| s.start <= t)
                .map(|s| &s.clip)
        } else {
            self.animation.as_ref()
        };
        let parts = self.model.visible_parts(clip);
        if self.last_parts == Some(parts) {
            return Ok(false);
        }
        for b in &mut self.batches {
            let ix = self.model.visible_indices(b.source_index, parts);
            let count = ix.len() as u32;
            let original_count = self.model.mesh.batches[b.source_index].indices.len() as u32;
            if count > 0 && !(count == original_count && b.tri * 3 == original_count) {
                let mut ptr = null_mut();
                b.ib.Lock(0, count * 4, &mut ptr, 0)?;
                std::ptr::copy_nonoverlapping(
                    ix.as_ptr() as *const u8,
                    ptr as *mut u8,
                    count as usize * 4,
                );
                b.ib.Unlock()?;
            }
            b.tri = count / 3;
        }
        self.last_parts = Some(parts);
        Ok(true)
    }
    fn pose_sample(&self, t: f32) -> PoseSample {
        if self.rig.rest {
            return PoseSample::frame(0);
        }
        if !self.segments.is_empty() {
            return self.rig.pose_sample(&self.segments, 0, t);
        }
        if let Some(c) = &self.animation {
            let count = c.first.abs_diff(c.last) as f32 + 1.;
            let step = ((t - self.start).max(0.) * c.fps.max(1) as f32)
                .rem_euclid(count)
                .min(count - 1.);
            let frame = if c.last >= c.first {
                c.first as f32 + step
            } else {
                c.first as f32 - step
            };
            return PoseSample {
                frame,
                previous: None,
                weight: 1.,
            };
        }
        PoseSample::frame(0)
    }
    fn needs_world_targets(&self) -> bool {
        self.rig
            .look_at
            .iter()
            .any(|c| !matches!(c.target, ConstraintTarget::Point(_)))
            || self
                .rig
                .ik
                .iter()
                .any(|c| !matches!(c.target, ConstraintTarget::Point(_)))
    }
    fn resolved_constraints(
        &self,
        origins: &HashMap<u64, [f32; 3]>,
        target_bones: &HashMap<(u64, usize), (String, [f32; 3])>,
    ) -> (Vec<LookAt>, Vec<TwoBoneIk>) {
        let inv = inverse_affine(self.matrix());
        let resolve = |target: &ConstraintTarget| -> Option<ConstraintTarget> {
            let p = match target {
                ConstraintTarget::Point(p) => return Some(ConstraintTarget::Point(*p)),
                ConstraintTarget::World(p) => *p,
                ConstraintTarget::Actor { uid, offset } => {
                    if *uid == self.rig.uid {
                        return None;
                    }
                    add(*origins.get(uid)?, *offset)
                }
                ConstraintTarget::ActorBone {
                    uid,
                    bone,
                    bone_name,
                    offset,
                } => {
                    if *uid == self.rig.uid {
                        return None;
                    }
                    let (name, pos) = target_bones.get(&(*uid, *bone))?;
                    if name != bone_name {
                        return None;
                    }
                    add(*pos, *offset)
                }
            };
            if !p.iter().all(|v| v.is_finite()) {
                return None;
            }
            Some(ConstraintTarget::Point(matrix_point(p, inv?)))
        };
        let look_at = self
            .rig
            .look_at
            .iter()
            .filter_map(|c| {
                let mut c = c.clone();
                c.target = resolve(&c.target)?;
                Some(c)
            })
            .collect();
        let ik = self
            .rig
            .ik
            .iter()
            .filter_map(|c| {
                let mut c = c.clone();
                if !matches!(c.target, ConstraintTarget::Point(_)) {
                    if let Some(rows) = c.orientation {
                        let m = inv?;
                        c.orientation =
                            crate::rig::orientation_rows(rows.map(|v| rotate_vector(v, m)));
                    }
                }
                c.target = resolve(&c.target)?;
                Some(c)
            })
            .collect();
        (look_at, ik)
    }
    /// Evaluate only bones for an attachment/constraint snapshot; no duplicate GPU skin upload.
    fn base_pose(&mut self, sample: PoseSample, t: f32) -> std::io::Result<()> {
        let Some(tape) = self.model.tape.as_ref() else {
            return Ok(());
        };
        let edits = self.rig.samples(t, &self.bone_names);
        // Nonlocal targets deliberately remain unresolved in this pass. Point targets apply normally.
        let (_, bones) = tape.evaluate_sample(
            sample,
            self.rig.rest,
            &edits,
            &self.rig.look_at,
            &self.rig.ik,
        )?;
        self.bone_world = bones.into_iter().map(mat).collect();
        Ok(())
    }
    unsafe fn frame(
        &mut self,
        sample: PoseSample,
        t: f32,
        look_at: &[LookAt],
        ik: &[TwoBoneIk],
        force: bool,
    ) -> std::io::Result<()> {
        let changed = self.update_parts(t).map_err(std::io::Error::other)?;
        let edits = self.rig.samples(t, &self.bone_names);
        if !force
            && !changed
            && self.last_sample == Some(sample)
            && self.last_edits == edits
            && self.last_look_at == look_at
            && self.last_ik == ik
        {
            return Ok(());
        }
        let Some(tape) = self.model.tape.as_ref() else {
            return Ok(());
        };
        let (skin, bones) = tape.evaluate_sample(sample, self.rig.rest, &edits, look_at, ik)?;
        let verts = self.model.skin_with_matrices(&skin)?;
        self.bone_world = bones.into_iter().map(mat).collect();
        self.last_edits = edits;
        for b in self.batches.iter().filter(|b| b.tri > 0) {
            let v = verts
                .get(b.source_index)
                .ok_or_else(|| std::io::Error::other("RF2 batch mismatch"))?;
            let mut ptr = null_mut();
            let n = (v.len() * std::mem::size_of::<Vertex>()) as u32;
            b.vb.Lock(0, n, &mut ptr, 0)
                .map_err(std::io::Error::other)?;
            std::ptr::copy_nonoverlapping(v.as_ptr() as *const u8, ptr as *mut u8, n as usize);
            b.vb.Unlock().map_err(std::io::Error::other)?;
        }
        self.last_sample = Some(sample);
        self.last_look_at = look_at.to_vec();
        self.last_ik = ik.to_vec();
        Ok(())
    }
}
struct StaticInstance {
    bounds: Bounds,
    matrix: Matrix4x4,
    position: [f32; 3],
    radius: f32,
    light: Option<lightgrid::LightPair>,
}
struct StaticGroup {
    key: (String, String),
    model_bounds: Bounds,
    model_radius: f32,
    texture_paths: Vec<PathBuf>,
    batches: Vec<GpuBatch>,
    instances: Vec<StaticInstance>,
}
struct PreparedPlaced {
    groups: Vec<StaticGroup>,
    count: usize,
    missing: usize,
    hidden: usize,
}
fn matrix_mul(a: Matrix4x4, b: Matrix4x4) -> Matrix4x4 {
    let a = [
        [a.M11, a.M12, a.M13, a.M14],
        [a.M21, a.M22, a.M23, a.M24],
        [a.M31, a.M32, a.M33, a.M34],
        [a.M41, a.M42, a.M43, a.M44],
    ];
    let b = [
        [b.M11, b.M12, b.M13, b.M14],
        [b.M21, b.M22, b.M23, b.M24],
        [b.M31, b.M32, b.M33, b.M34],
        [b.M41, b.M42, b.M43, b.M44],
    ];
    mat(std::array::from_fn(|i| {
        std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum())
    }))
}
fn axis_rotation(axis: usize, angle: f32) -> Matrix4x4 {
    let (a, b) = angle.to_radians().sin_cos();
    match axis {
        0 => mat([
            [1., 0., 0., 0.],
            [0., b, a, 0.],
            [0., -a, b, 0.],
            [0., 0., 0., 1.],
        ]),
        1 => mat([
            [b, 0., -a, 0.],
            [0., 1., 0., 0.],
            [a, 0., b, 0.],
            [0., 0., 0., 1.],
        ]),
        _ => mat([
            [b, a, 0., 0.],
            [-a, b, 0., 0.],
            [0., 0., 1., 0.],
            [0., 0., 0., 1.],
        ]),
    }
}
pub fn transform_direction(t: &ActorTransform, dir: [f32; 3]) -> [f32; 3] {
    rotate_vector(dir, actor_rotation(t))
}
fn actor_rotation(t: &ActorTransform) -> Matrix4x4 {
    matrix_mul(
        matrix_mul(axis_rotation(0, t.pitch), axis_rotation(1, t.yaw)),
        axis_rotation(2, t.roll),
    )
}
fn rotate_vector(v: [f32; 3], m: Matrix4x4) -> [f32; 3] {
    [
        v[0] * m.M11 + v[1] * m.M21 + v[2] * m.M31,
        v[0] * m.M12 + v[1] * m.M22 + v[2] * m.M32,
        v[0] * m.M13 + v[1] * m.M23 + v[2] * m.M33,
    ]
}
fn rotation_point(t: &ActorTransform, axis: usize, theta: f32, radius: f32) -> [f32; 3] {
    let (sn, cs) = theta.sin_cos();
    let local = match axis {
        0 => [0., cs, sn],
        1 => [sn, 0., cs],
        _ => [cs, sn, 0.],
    };
    let world = match axis {
        0 => rotate_vector(
            local,
            matrix_mul(axis_rotation(1, t.yaw), axis_rotation(2, t.roll)),
        ),
        1 => rotate_vector(local, axis_rotation(2, t.roll)),
        _ => local,
    };
    add(t.position, mul(world, radius))
}
const RING_STEPS: usize = 64;
fn matrix_point(p: [f32; 3], m: Matrix4x4) -> [f32; 3] {
    add(rotate_vector(p, m), [m.M41, m.M42, m.M43])
}
fn matrix_scale(m: Matrix4x4) -> f32 {
    (m.M11 * m.M11 + m.M12 * m.M12 + m.M13 * m.M13).sqrt()
}
fn inverse_affine(m: Matrix4x4) -> Option<Matrix4x4> {
    let a = [m.M11, m.M12, m.M13];
    let b = [m.M21, m.M22, m.M23];
    let c = [m.M31, m.M32, m.M33];
    let u = cross(b, c);
    let v = cross(c, a);
    let w = cross(a, b);
    let det = dot(a, u);
    if !det.is_finite() || det.abs() < 1e-8 {
        return None;
    }
    let mut inv = mat([
        [u[0] / det, v[0] / det, w[0] / det, 0.],
        [u[1] / det, v[1] / det, w[1] / det, 0.],
        [u[2] / det, v[2] / det, w[2] / det, 0.],
        [0., 0., 0., 1.],
    ]);
    let t = rotate_vector([-m.M41, -m.M42, -m.M43], inv);
    inv.M41 = t[0];
    inv.M42 = t[1];
    inv.M43 = t[2];
    Some(inv)
}
fn matrix_transform(m: Matrix4x4, ground: f32) -> ActorTransform {
    let s = matrix_scale(m).max(0.0001);
    let yaw = (-m.M13 / s).clamp(-1., 1.).asin();
    let (pitch, roll) = if yaw.cos().abs() > 0.0001 {
        (m.M23.atan2(m.M33), m.M12.atan2(m.M11))
    } else {
        ((-m.M32).atan2(m.M22), 0.)
    };
    ActorTransform {
        position: [
            m.M41 - ground * m.M21,
            m.M42 - ground * m.M22,
            m.M43 - ground * m.M23,
        ],
        yaw: yaw.to_degrees(),
        pitch: pitch.to_degrees(),
        roll: roll.to_degrees(),
        scale: s,
    }
}
fn placed_matrix(e: &crate::world::PlacedEntity) -> Matrix4x4 {
    let [x, y, z] = e.angles;
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    let (sc, cc) = e.cell_yaw.sin_cos();
    let a = mat([
        [e.scale[0], 0., 0., 0.],
        [0., e.scale[1], 0., 0.],
        [0., 0., e.scale[2], 0.],
        [0., 0., 0., 1.],
    ]);
    let rz = mat([
        [cz, sz, 0., 0.],
        [-sz, cz, 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ]);
    let rx = mat([
        [1., 0., 0., 0.],
        [0., cx, sx, 0.],
        [0., -sx, cx, 0.],
        [0., 0., 0., 1.],
    ]);
    let ry = mat([
        [cy, 0., -sy, 0.],
        [0., 1., 0., 0.],
        [sy, 0., cy, 0.],
        [0., 0., 0., 1.],
    ]);
    let cell = mat([
        [cc, 0., -sc, 0.],
        [0., 1., 0., 0.],
        [sc, 0., cc, 0.],
        [e.origin[0], e.origin[1], e.origin[2], 1.],
    ]);
    matrix_mul(matrix_mul(matrix_mul(matrix_mul(a, rz), rx), ry), cell)
}
struct GpuEffect {
    id: usize,
    effect: crate::particle::Effect,
    textures: Vec<Vec<Option<IDirect3DBaseTexture9>>>,
    transform: ActorTransform,
    start: f32,
    end: f32,
}
struct BloomTargets {
    dims: (u32, u32),
    textures: [IDirect3DBaseTexture9; 2],
    surfaces: [IDirect3DSurface9; 2],
}
struct DofTargets {
    dims: (u32, u32),
    color: IDirect3DBaseTexture9,
    color_surface: IDirect3DSurface9,
    depth: IDirect3DBaseTexture9,
    depth_surface: IDirect3DSurface9,
    z: IDirect3DSurface9,
}
struct Reflection {
    texture: IDirect3DBaseTexture9,
    surface: IDirect3DSurface9,
    depth: IDirect3DSurface9,
}
/// Reusable GPU target for the offline movie renderer. Main viewport resources remain untouched.
pub struct FrameTarget {
    width: u32,
    height: u32,
    color: IDirect3DSurface9,
    depth: IDirect3DSurface9,
    readback: IDirect3DSurface9,
    reflection: Option<Reflection>,
}
pub struct Renderer {
    device: IDirect3DDevice9,
    subtitle_painter: crate::dialogue::SubtitlePainter,
    subtitle_texture: Option<(u64, IDirect3DBaseTexture9)>,
    surface_shaders: Vec<IDirect3DPixelShader9>,
    surface_vertex_shader: IDirect3DVertexShader9,
    shadow_vertex_shader: IDirect3DVertexShader9,
    shadow_pixel_shader: IDirect3DPixelShader9,
    shadow_target: Option<Reflection>,
    shadow_key: Option<u64>,
    shadow_matrix: Matrix4x4,
    shadow_strength: f32,
    pub shadows_enabled: bool,
    native_shadow: Option<crate::native_shadow::NativeShadowConfig>,
    native_water_bump: IDirect3DBaseTexture9,
    pub shadow_active: bool,
    pub bloom_enabled: bool,
    pub bloom_active: std::cell::Cell<bool>,
    bloom_targets: std::cell::RefCell<Option<BloomTargets>>,
    post_vertex_shader: IDirect3DVertexShader9,
    bloom_shaders: Vec<IDirect3DPixelShader9>,
    pub camera_lens: crate::camera_shots::CameraLens,
    pub dof_active: std::cell::Cell<bool>,
    dof_targets: std::cell::RefCell<Option<DofTargets>>,
    dof_depth_shader: Option<IDirect3DPixelShader9>,
    dof_shader: Option<IDirect3DPixelShader9>,
    pub preview_effects: bool,
    pub show_water: bool,
    pub show_details: bool,
    pub flares_enabled: bool,
    flare_texture: Option<IDirect3DBaseTexture9>,
    flare_occlusion: std::cell::Cell<Option<([f32; 3], [f32; 3], bool)>>,
    pub flare_visible: std::cell::Cell<bool>,
    native_lights: Vec<([f32; 3], crate::world::NativeLight)>,
    batches: Vec<GpuBatch>,
    pub camera: Camera,
    pub width: u32,
    pub height: u32,
    pub triangles: usize,
    pub vertices: usize,
    pub textures: usize,
    pub missing: usize,
    pub lightmaps: usize,
    pub name: String,
    pub cells: usize,
    pp: D3DPRESENT_PARAMETERS,
    reflection: Option<Reflection>,
    reflection_plane: Option<f32>,
    pub reflection_active: bool,
    pub draw_calls: u32,
    pass_calls: std::cell::Cell<u32>,
    actors: Vec<GpuActor>,
    effects: Vec<GpuEffect>,
    props: Vec<StaticGroup>,
    detail_runtime: Option<crate::grass::Runtime>,
    detail_batches: Vec<GpuBatch>,
    pub detail_instances: usize,
    pub detail_triangles: usize,
    pub detail_capped: bool,
    sky: Vec<GpuBatch>,
    skies: Vec<[IDirect3DBaseTexture9; 2]>,
    sun_batches: Vec<GpuBatch>,
    sun_texture: Option<IDirect3DBaseTexture9>,
    env_game: Option<GameRoot>,
    env_bank: Option<crate::environment::NativeEnvironment>,
    pub environment: crate::environment::Environment,
    pub atmosphere: crate::environment::Atmosphere,
    terrain_sources: TerrainSources,
    terrain_lit: bool,
    region_layout: Option<crate::world::RegionLayout>,
    region_game: Option<PathBuf>,
    placed_index: Option<(PathBuf, std::sync::Arc<HashMap<String, PathBuf>>)>,
    pub streamed_reused_batches: usize,
    pub streamed_uploaded_batches: usize,
    rain: Option<(crate::weather::Rain, IDirect3DBaseTexture9)>,
    pub sky_active: bool,
    grids: Vec<CellGrid>,
    pub lightgrid_count: usize,
    pub use_game_light: bool,
    pub background: u32,
    pub placed_count: usize,
    pub placed_missing: usize,
    pub hidden_gameplay: usize,
    native_hidden_pids: std::collections::HashSet<u32>,
    pub entity_count: usize,
    shared_textures: HashMap<PathBuf, Option<IDirect3DBaseTexture9>>,
    terrain: Vec<[[f32; 3]; 3]>,
    pub selected: Option<usize>,
    pub rotate_gizmo: bool,
    time: f32,
    pub bone_mode: bool,
    pub bone_filter: crate::rig::BoneFilter,
    pub selected_bone: Option<usize>,
}
unsafe fn tex(d: &IDirect3DDevice9, t: &Texels) -> Result<IDirect3DBaseTexture9> {
    let mut o = None;
    d.CreateTexture(
        t.w,
        t.h,
        0,
        0,
        D3DFMT_A8R8G8B8,
        D3DPOOL_MANAGED,
        &mut o,
        null_mut(),
    )?;
    let t0 = o.unwrap();
    let mut mip = t.clone();
    for level in 0..t0.GetLevelCount() {
        let mut r = D3DLOCKED_RECT::default();
        t0.LockRect(level, &mut r, null(), 0)?;
        for y in 0..mip.h as usize {
            std::ptr::copy_nonoverlapping(
                mip.bgra.as_ptr().add(y * mip.w as usize * 4),
                (r.pBits as *mut u8).offset(y as isize * r.Pitch as isize),
                mip.w as usize * 4,
            )
        }
        t0.UnlockRect(level)?;
        if level + 1 < t0.GetLevelCount() {
            mip = texture::downsample(&mip);
        }
    }
    t0.cast()
}
unsafe fn upload(
    d: &IDirect3DDevice9,
    s: &MeshScene,
    textures: &mut HashMap<PathBuf, Option<IDirect3DBaseTexture9>>,
) -> Result<(Vec<GpuBatch>, usize, usize, usize)> {
    let (batches, count, missing, lightmaps, _) = upload_reusing(d, s, textures, None)?;
    Ok((batches, count, missing, lightmaps))
}
/// Use valid old source ordinals from region provenance. Common cells keep
/// exactly their old GPU buffers/maps; untouched resources never go through
/// texture decode, VB/IB allocation, or lock/copy again on a cell crossing.
unsafe fn upload_reusing(
    d: &IDirect3DDevice9,
    s: &MeshScene,
    textures: &mut HashMap<PathBuf, Option<IDirect3DBaseTexture9>>,
    previous: Option<(&[GpuBatch], &[Option<usize>])>,
) -> Result<(Vec<GpuBatch>, usize, usize, usize, Vec<bool>)> {
    let white = tex(d, &texture::white())?;
    let old: HashMap<usize, &GpuBatch> = previous
        .map(|(bs, _)| bs.iter().map(|b| (b.source_index, b)).collect())
        .unwrap_or_default();
    // None = not attempted; Some(None) = a real decode/texture failure.
    let mut maps: Vec<Option<Option<IDirect3DBaseTexture9>>> = vec![None; s.lightmaps.len()];
    let mut masks: Vec<Option<Option<IDirect3DBaseTexture9>>> = vec![None; s.masks.len()];
    if previous.is_none() {
        // Initial standalone loading retains its existing lightmap diagnostics.
        for (i, raw) in s.lightmaps.iter().enumerate() {
            maps[i] = Some(texture::dds(raw).ok().and_then(|t| tex(d, &t).ok()));
        }
        for (i, raw) in s.masks.iter().enumerate() {
            masks[i] = Some(texture::layer_mask(raw).ok().and_then(|t| tex(d, &t).ok()));
        }
    }
    let mut reused = vec![false; s.batches.len()];
    let mut missing = 0;
    let mut out = vec![];
    for (source_index, b) in s.batches.iter().enumerate() {
        if b.vertices.is_empty() || b.indices.is_empty() {
            continue;
        }
        if let Some(old) = previous
            .and_then(|(_, mapping)| mapping.get(source_index).copied().flatten())
            .and_then(|i| old.get(&i).copied())
            .filter(|old| {
                old.n as usize == b.vertices.len() && old.tri as usize == b.indices.len() / 3
            })
        {
            let mut retained = old.clone();
            retained.source_index = source_index;
            missing += usize::from(retained.base_missing);
            if let Some(i) = b.lightmap.filter(|i| *i < maps.len()) {
                if maps[i].is_none() {
                    maps[i] = Some(retained.has_lm.then(|| retained.light.clone()));
                }
            }
            reused[source_index] = true;
            out.push(retained);
            continue;
        }
        let base = b.material.texture.as_ref().and_then(|p| {
            textures
                .entry(p.clone())
                .or_insert_with(|| texture::load(p).ok().and_then(|t| tex(d, &t).ok()))
                .clone()
        });
        if base.is_none() {
            missing += 1;
        }
        let lm = b.lightmap.and_then(|i| {
            let raw = s.lightmaps.get(i)?;
            maps.get_mut(i)?
                .get_or_insert_with(|| texture::dds(raw).ok().and_then(|t| tex(d, &t).ok()))
                .clone()
        });
        let secondary = if b.material.water.is_some()
            || matches!(
                b.material.fx.surface,
                Surface::Env | Surface::Glass | Surface::HighTiled | Surface::Bump
            ) {
            b.material.secondary.as_ref().and_then(|p| {
                textures
                    .entry(p.clone())
                    .or_insert_with(|| texture::load(p).ok().and_then(|t| tex(d, &t).ok()))
                    .clone()
            })
        } else {
            None
        };
        let vb_size = (b.vertices.len() * std::mem::size_of::<Vertex>()) as u32;
        let ib_size = (b.indices.len() * 4) as u32;
        let mut vb = None;
        let mut ib = None;
        d.CreateVertexBuffer(
            vb_size,
            D3DUSAGE_WRITEONLY as u32,
            FVF,
            D3DPOOL_MANAGED,
            &mut vb,
            null_mut(),
        )?;
        d.CreateIndexBuffer(
            ib_size,
            D3DUSAGE_WRITEONLY as u32,
            D3DFMT_INDEX32,
            D3DPOOL_MANAGED,
            &mut ib,
            null_mut(),
        )?;
        let vb = vb.unwrap();
        let ib = ib.unwrap();
        let mut p = null_mut();
        vb.Lock(0, vb_size, &mut p, 0)?;
        std::ptr::copy_nonoverlapping(
            b.vertices.as_ptr() as *const u8,
            p as *mut u8,
            vb_size as usize,
        );
        vb.Unlock()?;
        ib.Lock(0, ib_size, &mut p, 0)?;
        std::ptr::copy_nonoverlapping(
            b.indices.as_ptr() as *const u8,
            p as *mut u8,
            ib_size as usize,
        );
        ib.Unlock()?;
        out.push(GpuBatch {
            detail: false,
            sky_cap: b.material.name.eq_ignore_ascii_case("SKY_2"),
            timed_color: !b.time_colors.is_empty() && !b.material.ignore_light,
            bounds: Bounds::vertices(&b.vertices),
            source_index,
            vb,
            ib,
            base_missing: base.is_none(),
            base: base.unwrap_or_else(|| white.clone()),
            secondary,
            fx: b.material.fx,
            layer: b.material.layer,
            light: lm.clone().unwrap_or_else(|| white.clone()),
            has_lm: lm.is_some(),
            n: b.vertices.len() as u32,
            tri: (b.indices.len() / 3) as u32,
            alpha: b.material.transparent,
            filtered: b.material.filtered,
            sunflower: b.material.sunflower,
            ignore_light: b.material.ignore_light,
            blend: b.material.translucent,
            vertex_alpha: b.material.vertex_alpha,
            water: b.material.water.is_some(),
            water_tint: {
                let c = b.material.water.unwrap_or(0xffffffff);
                [
                    (c >> 16) as u8 as f32 / 255.,
                    (c >> 8) as u8 as f32 / 255.,
                    c as u8 as f32 / 255.,
                    b.material.water_opacity as f32 / 255.,
                ]
            },
            water_plane: if b.material.water_reflection {
                b.vertices.first().map(|v| v.position[1])
            } else {
                None
            },
            mask: b
                .material
                .mask_index
                .and_then(|i| {
                    let i = i.min(masks.len().saturating_sub(1));
                    let raw = s.masks.get(i)?;
                    masks
                        .get_mut(i)?
                        .get_or_insert_with(|| {
                            texture::layer_mask(raw).ok().and_then(|t| tex(d, &t).ok())
                        })
                        .clone()
                })
                .or_else(|| {
                    b.material.mask_texture.as_ref().and_then(|p| {
                        textures
                            .entry(p.clone())
                            .or_insert_with(|| texture::load(p).ok().and_then(|t| tex(d, &t).ok()))
                            .clone()
                    })
                }),
        })
    }
    out.sort_by_key(|b| {
        if b.water {
            1
        } else if b.blend {
            2
        } else {
            0
        }
    });
    Ok((
        out,
        textures.values().filter(|v| v.is_some()).count(),
        missing,
        maps.iter().filter(|m| matches!(m, Some(Some(_)))).count(),
        reused,
    ))
}
/// Retain only textures referenced by the replacement region and models. GPU
/// handles for actors, sky, effects stay alive in their own batches.
fn mesh_texture_paths(mesh: &MeshScene) -> Vec<PathBuf> {
    let mut keys = std::collections::BTreeSet::new();
    for b in &mesh.batches {
        keys.extend(b.material.texture.iter().cloned());
        keys.extend(b.material.secondary.iter().cloned());
        keys.extend(b.material.mask_texture.iter().cloned());
    }
    keys.into_iter().collect()
}
fn reuse_textures(
    keys: &[PathBuf],
    source: &HashMap<PathBuf, Option<IDirect3DBaseTexture9>>,
    next: &mut HashMap<PathBuf, Option<IDirect3DBaseTexture9>>,
) {
    for key in keys {
        if let Some(Some(t)) = source.get(key) {
            next.entry(key.clone()).or_insert_with(|| Some(t.clone()));
        }
    }
}
fn native_reflection_plane(batches: &[GpuBatch]) -> Option<f32> {
    let mut planes = std::collections::BTreeMap::<i32, u32>::new();
    for b in batches {
        if let Some(y) = b.water_plane {
            let n = planes.entry((y * 100.).round() as i32).or_default();
            *n = n.saturating_add(b.tri);
        }
    }
    // Equal-area planes resolve consistently across seeks and export runs.
    planes
        .into_iter()
        .max_by_key(|(y, n)| (*n, -(*y as i64)))
        .map(|(y, _)| y as f32 / 100.)
}
type TerrainSource = std::sync::Arc<(Vec<Vertex>, Vec<crate::world::TimeColor>)>;
type TerrainSources = Vec<Option<TerrainSource>>;
fn batch_terrain_source(b: &crate::world::Batch) -> Option<TerrainSource> {
    (!b.time_colors.is_empty() && !b.material.ignore_light)
        .then(|| std::sync::Arc::new((b.vertices.clone(), b.time_colors.clone())))
}
fn terrain_sources(scene: &MeshScene) -> TerrainSources {
    scene.batches.iter().map(batch_terrain_source).collect()
}
fn reused_terrain_sources(
    scene: &MeshScene,
    previous: &TerrainSources,
    mapping: &[Option<usize>],
    reused: &[bool],
) -> TerrainSources {
    scene
        .batches
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if reused.get(i) == Some(&true) {
                if let Some(source) = mapping
                    .get(i)
                    .copied()
                    .flatten()
                    .and_then(|i| previous.get(i))
                {
                    return source.clone();
                }
            }
            batch_terrain_source(b)
        })
        .collect()
}
fn terrain_triangles(scene: &MeshScene) -> Vec<[[f32; 3]; 3]> {
    scene
        .batches
        .iter()
        .filter(|b| !b.material.translucent && !b.material.transparent && b.material.layer == 0)
        .flat_map(|b| {
            b.indices.chunks_exact(3).filter_map(|i| {
                Some([
                    b.vertices.get(i[0] as usize)?.position,
                    b.vertices.get(i[1] as usize)?.position,
                    b.vertices.get(i[2] as usize)?.position,
                ])
            })
        })
        .collect()
}
unsafe fn update_terrain_lighting(
    batches: &[GpuBatch],
    sources: &TerrainSources,
    day: [f32; 3],
    night: [f32; 3],
) -> Result<()> {
    update_terrain_lighting_new(batches, sources, day, night, &[])
}
unsafe fn update_terrain_lighting_new(
    batches: &[GpuBatch],
    sources: &TerrainSources,
    day: [f32; 3],
    night: [f32; 3],
    reused: &[bool],
) -> Result<()> {
    for b in batches {
        if reused.get(b.source_index) == Some(&true) {
            continue;
        }
        if let Some((vertices, colors)) = sources.get(b.source_index).and_then(|x| x.as_deref()) {
            let mut v = vertices.clone();
            for (vertex, color) in v.iter_mut().zip(colors) {
                vertex.color = color.blend(day, night, vertex.color, b.has_lm);
            }
            let bytes = (v.len() * std::mem::size_of::<Vertex>()) as u32;
            let mut ptr = null_mut();
            b.vb.Lock(0, bytes, &mut ptr, 0)?;
            std::ptr::copy_nonoverlapping(v.as_ptr() as *const u8, ptr as *mut u8, bytes as usize);
            b.vb.Unlock()?;
        }
    }
    Ok(())
}
impl Renderer {
    pub unsafe fn new(hwnd: HWND, w: u32, h: u32, scene: &MeshScene) -> Result<Self> {
        let api = Direct3DCreate9(D3D_SDK_VERSION).ok_or_else(windows::core::Error::from_thread)?;
        let mut pp = D3DPRESENT_PARAMETERS {
            BackBufferWidth: w.max(1),
            BackBufferHeight: h.max(1),
            BackBufferFormat: D3DFMT_UNKNOWN,
            BackBufferCount: 1,
            MultiSampleType: D3DMULTISAMPLE_NONE,
            SwapEffect: D3DSWAPEFFECT_DISCARD,
            hDeviceWindow: hwnd,
            Windowed: true.into(),
            EnableAutoDepthStencil: true.into(),
            AutoDepthStencilFormat: D3DFMT_D24S8,
            PresentationInterval: D3DPRESENT_INTERVAL_IMMEDIATE as u32,
            ..Default::default()
        };
        let mut d = None;
        let v = api.CreateDevice(
            0,
            D3DDEVTYPE_HAL,
            hwnd,
            D3DCREATE_HARDWARE_VERTEXPROCESSING as u32,
            &mut pp,
            &mut d,
        );
        if v.is_err() {
            pp.AutoDepthStencilFormat = D3DFMT_D16;
            api.CreateDevice(
                0,
                D3DDEVTYPE_HAL,
                hwnd,
                D3DCREATE_SOFTWARE_VERTEXPROCESSING as u32,
                &mut pp,
                &mut d,
            )?;
        }
        let device = d.unwrap();
        // FXC bytecode is embedded, with aligned u32 storage for CreatePixelShader.
        let bytecodes: [&[u8]; 9] = [
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_0.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_1.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_2.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_3.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_4.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_5.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_6.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_7.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_8.fxo")),
        ];
        let surface_shaders = bytecodes
            .iter()
            .map(|bytecode| {
                let words: Vec<u32> = bytecode
                    .chunks_exact(4)
                    .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
                    .collect();
                device.CreatePixelShader(words.as_ptr())
            })
            .collect::<Result<Vec<_>>>()?;
        let vertex_code = include_bytes!(concat!(env!("OUT_DIR"), "/vital_surface_vs.fxo"));
        let words: Vec<u32> = vertex_code
            .chunks_exact(4)
            .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
            .collect();
        let surface_vertex_shader = device.CreateVertexShader(words.as_ptr())?;
        let words = |b: &[u8]| {
            b.chunks_exact(4)
                .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
                .collect::<Vec<_>>()
        };
        let shadow_vertex_shader = device.CreateVertexShader(
            words(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/vital_shadow_vs.fxo"
            )))
            .as_ptr(),
        )?;
        let shadow_pixel_shader = device.CreatePixelShader(
            words(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/vital_shadow_ps.fxo"
            )))
            .as_ptr(),
        )?;

        let post_vertex_shader = device.CreateVertexShader(
            words(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/vital_post_vs.fxo"
            )))
            .as_ptr(),
        )?;
        let bloom_code: [&[u8]; 3] = [
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_bloom_0.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_bloom_1.fxo")),
            include_bytes!(concat!(env!("OUT_DIR"), "/vital_bloom_2.fxo")),
        ];
        let bloom_shaders = bloom_code
            .iter()
            .map(|b| device.CreatePixelShader(words(b).as_ptr()))
            .collect::<Result<Vec<_>>>()?;
        // Optional cinematic pass. The original rendering path remains usable
        // on a driver that refuses this shader or a render-target allocation.
        let dof_depth_shader = device
            .CreatePixelShader(
                words(include_bytes!(concat!(
                    env!("OUT_DIR"),
                    "/vital_dof_depth.fxo"
                )))
                .as_ptr(),
            )
            .ok();
        let dof_shader = device
            .CreatePixelShader(
                words(include_bytes!(concat!(env!("OUT_DIR"), "/vital_dof.fxo"))).as_ptr(),
            )
            .ok();
        let native_water_bump = tex(&device, &crate::native_water::bump_texture())?;
        let mut shared_textures = HashMap::new();
        let (batches, textures, missing, lightmaps) = upload(&device, scene, &mut shared_textures)?;
        let reflection_plane = native_reflection_plane(&batches);
        let mut r = Self {
            device,
            subtitle_painter: Default::default(),
            subtitle_texture: None,
            surface_shaders,
            surface_vertex_shader,
            shadow_vertex_shader,
            shadow_pixel_shader,
            shadow_target: None,
            shadow_key: None,
            shadow_matrix: Matrix4x4::default(),
            shadow_strength: 0.,
            shadows_enabled: true,
            native_shadow: None,
            native_water_bump,
            shadow_active: false,
            bloom_enabled: false,
            bloom_active: std::cell::Cell::new(false),
            bloom_targets: std::cell::RefCell::new(None),
            post_vertex_shader,
            bloom_shaders,
            camera_lens: Default::default(),
            dof_active: std::cell::Cell::new(false),
            dof_targets: std::cell::RefCell::new(None),
            dof_depth_shader,
            dof_shader,
            preview_effects: true,
            show_water: true,
            show_details: true,
            flares_enabled: true,
            flare_texture: None,
            flare_occlusion: std::cell::Cell::new(None),
            flare_visible: std::cell::Cell::new(false),
            native_lights: scene
                .entities
                .iter()
                .filter_map(|e| e.light.map(|l| (e.origin, l)))
                .collect(),
            batches,
            camera: if scene.cells > 1 {
                Camera {
                    target: [0., 8., 0.],
                    distance: 140.,
                    yaw: 0.65,
                    pitch: 0.40,
                    hfov: 75.,
                    roll: 0.,
                }
            } else {
                Camera::fit(scene)
            },
            width: w,
            height: h,
            triangles: scene.triangles,
            vertices: scene.vertices,
            textures,
            missing,
            lightmaps,
            name: scene.name.clone(),
            cells: scene.cells,
            pp,
            reflection: None,
            reflection_plane,
            reflection_active: false,
            draw_calls: 0,
            pass_calls: std::cell::Cell::new(0),
            actors: vec![],
            effects: vec![],
            props: vec![],
            detail_runtime: None,
            detail_batches: vec![],
            detail_instances: 0,
            detail_triangles: 0,
            detail_capped: false,
            sky: vec![],
            skies: vec![],
            sun_batches: vec![],
            sun_texture: None,
            env_game: None,
            env_bank: None,
            environment: Default::default(),
            atmosphere: Default::default(),
            terrain_sources: terrain_sources(scene),
            terrain_lit: false,
            region_layout: None,
            region_game: None,
            placed_index: None,
            streamed_reused_batches: 0,
            streamed_uploaded_batches: 0,
            rain: None,
            sky_active: false,
            grids: scene.grids.clone(),
            lightgrid_count: scene.grids.len(),
            use_game_light: true,
            background: 0xff8495a4,
            placed_count: 0,
            placed_missing: 0,
            hidden_gameplay: 0,
            native_hidden_pids: Default::default(),
            entity_count: scene.entities.len(),
            shared_textures,
            terrain: terrain_triangles(scene),
            selected: None,
            rotate_gizmo: false,
            time: 0.,
            bone_mode: false,
            bone_filter: Default::default(),
            selected_bone: None,
        };
        r.draw()?;
        Ok(r)
    }
    pub unsafe fn resize(&mut self, w:u32, h:u32)->Result<()> {
        if w==0 || h==0 || (w==self.width && h==self.height){return Ok(());}
        self.resize_backbuffer(w,h)?;
        self.draw()
    }
    /// Workspace redraw presents the caption and scene together, including after resize.
    pub unsafe fn resize_backbuffer(&mut self, w: u32, h: u32) -> Result<()> {
        if w == 0 || h == 0 || (w == self.width && h == self.height) {
            return Ok(());
        }
        self.pp.BackBufferWidth = w;
        self.pp.BackBufferHeight = h;
        self.device.SetTexture(2, None::<&IDirect3DBaseTexture9>)?;
        self.reflection = None;
        self.device.SetTexture(4, None::<&IDirect3DBaseTexture9>)?;
        self.shadow_target = None;
        self.shadow_key = None;
        self.bloom_targets.replace(None);
        self.device.SetTexture(1, None::<&IDirect3DBaseTexture9>)?;
        self.dof_targets.replace(None);
        self.dof_active.set(false);
        self.device.SetTexture(0, None::<&IDirect3DBaseTexture9>)?;
        self.device.Reset(&mut self.pp)?;
        self.width = w;
        self.height = h;
        Ok(())
    }
    pub unsafe fn load_sky(&mut self, g: &GameRoot) -> std::io::Result<()> {
        self.native_shadow = crate::native_shadow::NativeShadowConfig::load(g).ok();
        let mut sky = crate::world::load_level(g, "lev/Horizon1a.LV2")?;
        sky.batches.retain(|b| {
            matches!(
                b.material.name.to_ascii_uppercase().as_str(),
                "SKY_1" | "SKY_2"
            )
        });
        let (batch, _, missing, _) =
            upload(&self.device, &sky, &mut self.shared_textures).map_err(std::io::Error::other)?;
        self.sky = batch;
        self.sky_active = !self.sky.is_empty() && missing == 0;
        // The native morph materials reference ten pairs of actual sky textures.
        let mut skies = Vec::with_capacity(10);
        let bank = crate::environment::NativeEnvironment::load(g)?;
        for i in 0..10 {
            let paths = [
                g.0.join(format!("TEXTURES/SKY/Sky{i:02}.bmp")),
                g.0.join(format!("TEXTURES/SKY/Sky{i:02}_.bmp")),
            ];
            let mut pair = Vec::with_capacity(2);
            for path in paths {
                let t = if let Some(Some(t)) = self.shared_textures.get(&path) {
                    t.clone()
                } else {
                    let t =
                        tex(&self.device, &texture::load(&path)?).map_err(std::io::Error::other)?;
                    self.shared_textures.insert(path, Some(t.clone()));
                    t
                };
                pair.push(t);
            }
            skies.push([pair.remove(0), pair.remove(0)]);
        }
        let mut sun = crate::world::load_level(g, "lev/HORIZON1B.LV2")?;
        sun.batches
            .retain(|b| b.material.name.eq_ignore_ascii_case("SUN"));
        let (sun_batches, _, _, _) =
            upload(&self.device, &sun, &mut self.shared_textures).map_err(std::io::Error::other)?;
        self.sun_batches = sun_batches;
        self.skies = skies;
        self.env_game = Some(g.clone());
        self.flare_texture = texture::load(&g.0.join("TEXTURES/flare/LENSFX.tga"))
            .ok()
            .and_then(|t| tex(&self.device, &t).ok());
        self.flare_occlusion.set(None);

        if let Ok(bytes) = std::fs::read(g.0.join("GAME.INI")) {
            let t = encoding_rs::WINDOWS_1251.decode(&bytes).0;
            let mut in_game = false;
            let mut disabled = false;
            let mut no_flares = false;
            let mut bloom = false;
            let mut strength = 1.;
            for line in t.lines() {
                let l = line.trim();
                if l.starts_with('[') {
                    in_game = l.eq_ignore_ascii_case("[Game]");
                    continue;
                }
                if !in_game {
                    continue;
                }
                if let Some((a, b)) = l.split_once('=') {
                    if let Ok(v) = b.trim().parse::<f32>() {
                        match a.trim().to_ascii_lowercase().as_str() {
                            "disabledynamicshadows" => disabled = v != 0.,
                            "dynamicshadows" => strength = v,
                            "noflares" => no_flares = v != 0.,
                            "bloom" => bloom = v != 0.,
                            _ => {}
                        }
                    }
                }
            }
            self.shadows_enabled = !disabled && strength > 0.;
            self.flares_enabled = !no_flares;
            self.bloom_enabled = bloom;
        }

        self.env_bank = Some(bank);
        self.rain = crate::weather::Rain::load(&g.0).ok().and_then(|rain| {
            let im = texture::load(&rain.texture).ok()?;
            tex(&self.device, &im).ok().map(|t| (rain, t))
        });
        self.set_environment(self.environment)
            .map_err(std::io::Error::other)
    }
    /// Update the static set lighting once per authoring change. No per-frame CPU vertex rewrites.
    pub unsafe fn set_environment(
        &mut self,
        setting: crate::environment::Environment,
    ) -> Result<()> {
        self.environment = setting.clean();
        let Some(bank) = self.env_bank.as_ref() else {
            return Ok(());
        };
        let previous = self.atmosphere;
        self.atmosphere = bank.resolve(self.environment);
        self.background = crate::environment::rgb_argb(self.atmosphere.fog_rgb);
        let day = self.atmosphere.day;
        let night = self.atmosphere.night;
        if !self.terrain_lit || previous.day != day || previous.night != night {
            update_terrain_lighting(&self.batches, &self.terrain_sources, day, night)?;
            self.terrain_lit = true;
        }
        self.sun_texture = self
            .env_game
            .as_ref()
            .and_then(|g| {
                crate::sky_luminary::texture(
                    g,
                    self.environment.minute,
                    self.atmosphere.sky_a,
                    self.atmosphere.sky_b,
                    self.atmosphere.blend,
                )
                .ok()
                .flatten()
            })
            .and_then(|image| tex(&self.device, &image).ok());
        Ok(())
    }
    pub fn rain_available(&self) -> bool {
        self.rain.is_some()
    }
    pub fn native_sky_count(&self) -> usize {
        self.skies.len()
    }

    /// Build scenery without mutating the currently visible region. Reuse models
    /// already on the GPU; only instance placements and native light samples vary.
    unsafe fn prepare_placed(
        &self,
        g: &GameRoot,
        catalog: &Catalog,
        scene: &MeshScene,
        index: &HashMap<String, PathBuf>,
        textures: &mut HashMap<PathBuf, Option<IDirect3DBaseTexture9>>,
        strict_upload: bool,
    ) -> Result<PreparedPlaced> {
        let sid: HashMap<u32, &crate::asset::Asset> = catalog
            .assets
            .iter()
            .filter(|a| a.kind == Kind::Sid)
            .filter_map(|a| Some((a.key.strip_prefix("sid:")?.parse().ok()?, a)))
            .collect();
        let mut groups: std::collections::BTreeMap<
            (String, String),
            (ModelRef, Vec<&crate::world::PlacedEntity>),
        > = std::collections::BTreeMap::new();
        let mut result = PreparedPlaced {
            groups: vec![],
            count: 0,
            missing: 0,
            hidden: 0,
        };
        for e in &scene.entities {
            if self.native_hidden_pids.contains(&e.pid) {
                result.hidden += 1;
                continue;
            }
            let model = match model::placed_source(e, sid.get(&e.sid).copied()) {
                model::PlacedResolution::Hidden => {
                    if !e.model.is_empty() || e.sid != 0 {
                        result.hidden += 1;
                    }
                    continue;
                }
                model::PlacedResolution::Missing => {
                    result.missing += 1;
                    continue;
                }
                model::PlacedResolution::Visible(m) => m,
            };
            let key = (
                model.rf2.to_ascii_lowercase(),
                model.skin.as_deref().unwrap_or("").to_ascii_lowercase(),
            );
            groups
                .entry(key)
                .or_insert_with(|| (model, vec![]))
                .1
                .push(e);
        }
        for (key, (source, instances)) in groups {
            let (batches, radius, bounds, paths) =
                if let Some(old) = self.props.iter().find(|p| p.key == key) {
                    reuse_textures(&old.texture_paths, &self.shared_textures, textures);
                    (
                        old.batches.clone(),
                        old.model_radius,
                        old.model_bounds,
                        old.texture_paths.clone(),
                    )
                } else {
                    // Missing original model files are counted as in ordinary initial load;
                    // genuine GPU buffer failures abort the atomic region swap.
                    let m = match ActorModel::load_indexed(g, source, index) {
                        Ok(m) => m,
                        Err(_) => {
                            result.missing += instances.len();
                            continue;
                        }
                    };
                    let radius = sub(m.mesh.max, m.mesh.min)
                        .iter()
                        .fold(0.1f32, |a, &b| a.max(b))
                        * 0.5;
                    let paths = mesh_texture_paths(&m.mesh);
                    reuse_textures(&paths, &self.shared_textures, textures);
                    let (batches, _, _, _) = match upload(&self.device, &m.mesh, textures) {
                        Ok(v) => v,
                        Err(e) if strict_upload => return Err(e),
                        Err(_) => {
                            result.missing += instances.len();
                            continue;
                        }
                    };
                    (batches, radius, Bounds::new(m.mesh.min, m.mesh.max), paths)
                };
            let instances: Vec<_> = instances
                .iter()
                .map(|e| {
                    let matrix = placed_matrix(e);
                    StaticInstance {
                        bounds: bounds.transform(matrix),
                        matrix,
                        position: e.origin,
                        light: lightgrid::sample_world_pair(&scene.grids, e.origin),
                        radius: radius * e.scale.iter().fold(1.0f32, |a, &x| a.max(x.abs())),
                    }
                })
                .collect();
            result.count += instances.len();
            result.groups.push(StaticGroup {
                key,
                model_bounds: bounds,
                model_radius: radius,
                texture_paths: paths,
                batches,
                instances,
            });
        }
        Ok(result)
    }
    /// Stock CUTSCENE.TXT HIDEPID entries remain hidden in every streamed
    /// region while the original cutscene is open; zero is a placeholder.
    pub fn set_native_hidden_pids(&mut self, pids: &[u32]) {
        self.native_hidden_pids = pids.iter().copied().filter(|p| *p != 0).collect();
    }
    pub unsafe fn load_placed(&mut self, g: &GameRoot, catalog: &Catalog, scene: &MeshScene) {
        let index = std::sync::Arc::new(ActorModel::material_index(g));
        let mut textures = std::mem::take(&mut self.shared_textures);
        let prepared = self.prepare_placed(g, catalog, scene, &index, &mut textures, false);
        self.shared_textures = textures;
        if let Ok(placed) = prepared {
            self.props = placed.groups;
            self.placed_count = placed.count;
            self.placed_missing = placed.missing;
            self.hidden_gameplay = placed.hidden;
        }
        if !scene.detail_grids.is_empty() {
            self.detail_runtime =
                crate::grass::Runtime::new(g, scene.detail_grids.clone(), &index).ok();
        }
        self.textures = self
            .shared_textures
            .values()
            .filter(|x| x.is_some())
            .count();
        self.placed_index = Some((g.0.clone(), index));
    }
    /// Seed provenance for the exact initial MeshScene used to construct this
    /// renderer (before any world swap). Failure does not alter current state.
    pub fn seed_region_layout(
        &mut self,
        g: &GameRoot,
        scene: &MeshScene,
        layout: crate::world::RegionLayout,
    ) -> Result<()> {
        if !layout.valid_for(scene)
            || self.cells != scene.cells
            || self.vertices != scene.vertices
            || self.triangles != scene.triangles
            || self.name != scene.name
            || self.terrain_sources.len() != scene.batches.len()
        {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x80070057u32 as i32,
            )));
        }
        self.region_layout = Some(layout);
        self.region_game = Some(g.0.clone());
        Ok(())
    }
    /// Replace the currently loaded native 3x3 cell window on the SAME device.
    /// Coordinates in `scene` must be relative to the original project anchor.
    /// The caller can draw immediately after success; actor pose/binding/selection,
    /// camera, timeline time, environment, effects and viewport mode are untouched.
    /// All fallible GPU geometry and lighting uploads are completed before commit.
    pub unsafe fn replace_world(
        &mut self,
        g: &GameRoot,
        catalog: &Catalog,
        scene: &MeshScene,
    ) -> Result<()> {
        self.replace_world_inner(g, catalog, scene, None)
    }
    /// Streamed world replacement with per-native-cell provenance, enabling
    /// safe batch reuse across the six common cells of adjacent 3x3 regions.
    pub unsafe fn replace_world_with_layout(
        &mut self,
        g: &GameRoot,
        catalog: &Catalog,
        scene: &MeshScene,
        layout: &crate::world::RegionLayout,
    ) -> Result<()> {
        if !layout.valid_for(scene) {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x80070057u32 as i32,
            )));
        }
        self.replace_world_inner(g, catalog, scene, Some(layout))
    }
    unsafe fn replace_world_inner(
        &mut self,
        g: &GameRoot,
        catalog: &Catalog,
        scene: &MeshScene,
        layout: Option<&crate::world::RegionLayout>,
    ) -> Result<()> {
        let mut textures = HashMap::new();
        reuse_textures(
            &mesh_texture_paths(scene),
            &self.shared_textures,
            &mut textures,
        );
        let map = if self.region_game.as_ref() == Some(&g.0)
            && (self.terrain_lit || self.env_bank.is_none())
        {
            layout
                .zip(self.region_layout.as_ref())
                .map(|(new, old)| new.reusable_batches(old))
        } else {
            None
        };
        let previous = map
            .as_ref()
            .map(|m| (self.batches.as_slice(), m.as_slice()));
        let (batches, _, missing, lightmaps, reused) =
            upload_reusing(&self.device, scene, &mut textures, previous)?;
        let sources = if let Some(map) = map.as_ref() {
            reused_terrain_sources(scene, &self.terrain_sources, map, &reused)
        } else {
            terrain_sources(scene)
        };
        if self.env_bank.is_some() {
            // Never mutate retained buffers before commit. Their colour data
            // already corresponds to the current authored environment.
            update_terrain_lighting_new(
                &batches,
                &sources,
                self.atmosphere.day,
                self.atmosphere.night,
                &reused,
            )?;
        }
        let index = self
            .placed_index
            .as_ref()
            .filter(|(root, _)| root == &g.0)
            .map(|(_, i)| std::sync::Arc::clone(i))
            .unwrap_or_else(|| std::sync::Arc::new(ActorModel::material_index(g)));
        let placed = self.prepare_placed(g, catalog, scene, &index, &mut textures, true)?;
        let reflection_plane = native_reflection_plane(&batches);
        let terrain = terrain_triangles(scene);
        let grids = scene.grids.clone();
        let detail_grids = scene.detail_grids.clone();
        let lights = scene
            .entities
            .iter()
            .filter_map(|e| e.light.map(|l| (e.origin, l)))
            .collect();
        let detail_runtime = if self.detail_runtime.is_none() && !detail_grids.is_empty() {
            crate::grass::Runtime::new(g, detail_grids.clone(), &index).ok()
        } else {
            None
        };
        // Commit: no D3D calls which can fail beyond this point. Old managed GPU
        // resources and unused texture-cache entries are released by COM drops.
        self.streamed_reused_batches = reused.iter().filter(|v| **v).count();
        self.streamed_uploaded_batches = batches.len().saturating_sub(self.streamed_reused_batches);
        self.region_layout = layout.cloned();
        self.region_game = layout.map(|_| g.0.clone());
        self.placed_index = Some((g.0.clone(), index));
        self.batches = batches;
        self.terrain_sources = sources;
        self.terrain_lit = self.env_bank.is_some();
        self.terrain = terrain;
        self.native_lights = lights;
        self.grids = grids;
        self.lightgrid_count = self.grids.len();
        self.props = placed.groups;
        self.placed_count = placed.count;
        self.placed_missing = placed.missing;
        self.hidden_gameplay = placed.hidden;
        if let Some(runtime) = &mut self.detail_runtime {
            runtime.replace_grids(detail_grids);
        } else {
            self.detail_runtime = detail_runtime;
        }
        self.detail_batches.clear();
        self.detail_instances = 0;
        self.detail_triangles = 0;
        self.detail_capped = false;
        self.shared_textures = textures;
        self.textures = self
            .shared_textures
            .values()
            .filter(|x| x.is_some())
            .count();
        self.missing = missing;
        self.lightmaps = lightmaps;
        self.vertices = scene.vertices;
        self.triangles = scene.triangles;
        self.cells = scene.cells;
        self.name = scene.name.clone();
        self.entity_count = scene.entities.len();
        self.reflection_plane = reflection_plane;
        self.reflection_active = false;
        self.shadow_key = None;
        self.shadow_active = false;
        self.flare_occlusion.set(None);
        self.flare_visible.set(false);
        Ok(())
    }
    unsafe fn update_detail(&mut self) {
        let Some(runtime) = self.detail_runtime.as_mut() else {
            return;
        };
        runtime.full_quality(self.preview_effects);
        let Some(mesh) = runtime.build(
            self.camera.position(),
            self.atmosphere.day,
            self.atmosphere.night,
        ) else {
            return;
        };
        if let Ok((mut batches, _, _, _)) = upload(&self.device, &mesh, &mut self.shared_textures) {
            for b in &mut batches {
                b.detail = true;
            }
            self.detail_batches = batches;
            self.detail_instances = runtime.instances;
            self.detail_triangles = runtime.triangles;
            self.detail_capped = runtime.capped;
            self.textures = self
                .shared_textures
                .values()
                .filter(|v| v.is_some())
                .count();
        } else {
            self.detail_batches.clear();
            self.detail_instances = 0;
            self.detail_triangles = 0;
        }
    }
    fn ray(&self, x: f32, y: f32) -> ([f32; 3], [f32; 3]) {
        let o = self.camera.position();
        let (right, up, f) = self.camera.basis();
        let aspect = self.width as f32 / self.height.max(1) as f32;
        let tan = (self.camera.hfov.to_radians() / 2.).tan();
        let dir = unit(add(
            f,
            add(
                mul(right, (2. * x / self.width.max(1) as f32 - 1.) * tan),
                mul(up, (1. - 2. * y / self.height.max(1) as f32) * tan / aspect),
            ),
        ));
        (o, dir)
    }
    fn trace(&self, o: [f32; 3], f: [f32; 3]) -> Option<[f32; 3]> {
        let mut best = f32::INFINITY;
        for tri in &self.terrain {
            let e1 = sub(tri[1], tri[0]);
            let e2 = sub(tri[2], tri[0]);
            let h = cross(f, e2);
            let a = dot(e1, h);
            if a.abs() < 1e-6 {
                continue;
            }
            let inv = 1. / a;
            let s = sub(o, tri[0]);
            let u = inv * dot(s, h);
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let q = cross(s, e1);
            let v = inv * dot(f, q);
            if v < 0. || u + v > 1. {
                continue;
            }
            let t = inv * dot(e2, q);
            if t > 0.1 && t < best {
                best = t
            }
        }
        best.is_finite().then(|| add(o, mul(f, best)))
    }
    pub fn point_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        let (o, f) = self.ray(x, y);
        self.trace(o, f)
    }
    pub fn spawn_point(&self) -> [f32; 3] {
        self.point_at(self.width as f32 * 0.5, self.height as f32 * 0.5)
            .unwrap_or(self.camera.target)
    }
    pub fn project_point(&self, p: [f32; 3]) -> Option<[f32; 2]> {
        let o = self.camera.position();
        let (right, up, f) = self.camera.basis();
        let v = sub(p, o);
        let depth = dot(v, f);
        if depth < 0.05 {
            return None;
        }
        let tan = (self.camera.hfov.to_radians() / 2.).tan();
        let factor = self.width as f32 / (2. * tan * depth);
        Some([
            self.width as f32 * 0.5 + dot(v, right) * factor,
            self.height as f32 * 0.5 - dot(v, up) * factor,
        ])
    }
    fn gizmo_len(&self, p: [f32; 3]) -> f32 {
        let f = unit(sub(self.camera.target, self.camera.position()));
        let depth = dot(sub(p, self.camera.position()), f).max(0.1);
        (depth * (self.camera.hfov.to_radians() / 2.).tan() * 2. / self.width.max(1) as f32 * 110.)
            .clamp(0.2, 25.)
    }
    fn ring_hit<F: Fn(usize, f32) -> [f32; 3]>(
        &self,
        x: f32,
        y: f32,
        point: F,
    ) -> Option<GizmoHandle> {
        let mut best = None;
        let mut distance = 9.;
        let step = std::f32::consts::TAU / RING_STEPS as f32;
        for axis in 0..3 {
            for j in 0..RING_STEPS {
                let theta = j as f32 * step;
                let (Some(u), Some(v)) = (
                    self.project_point(point(axis, theta)),
                    self.project_point(point(axis, theta + step)),
                ) else {
                    continue;
                };
                let delta = [v[0] - u[0], v[1] - u[1]];
                let n = delta[0] * delta[0] + delta[1] * delta[1];
                if n < 1. {
                    continue;
                }
                let f = (((x - u[0]) * delta[0] + (y - u[1]) * delta[1]) / n).clamp(0., 1.);
                let d =
                    ((x - u[0] - delta[0] * f).powi(2) + (y - u[1] - delta[1] * f).powi(2)).sqrt();
                if d < distance {
                    distance = d;
                    best = Some(GizmoHandle::Rotation(
                        axis,
                        [delta[0] / step.to_degrees(), delta[1] / step.to_degrees()],
                    ));
                }
            }
        }
        best
    }
    pub fn pick_gizmo(&self, x: f32, y: f32) -> Option<GizmoHandle> {
        let a = self.selected.and_then(|id| {
            self.actors
                .iter()
                .find(|a| a.id == id && a.visible(self.time))
        })?;
        if self.bone_mode {
            let bone = self.selected_bone?;
            let m = self.bone_matrix(a.id, bone)?;
            let radius = self.bone_ring_radius(m);
            return self.ring_hit(x, y, |axis, theta| {
                matrix_point(
                    rotation_point(&ActorTransform::default(), axis, theta, radius),
                    m,
                )
            });
        }
        let p = a.transform.position;
        let world_p = a.gizmo_point(p);
        let len = self.gizmo_len(world_p) / a.gizmo_scale();
        if self.rotate_gizmo {
            return self.ring_hit(x, y, |axis, theta| {
                a.gizmo_point(rotation_point(&a.transform, axis, theta, len * 0.82))
            });
        }
        let a0 = self.project_point(world_p)?;
        let mut directions = [[0.; 2]; 3];
        for axis in 0..3 {
            let mut end = p;
            end[axis] += len;
            if let Some(q) = self.project_point(a.gizmo_point(end)) {
                directions[axis] = [(q[0] - a0[0]) / len, (q[1] - a0[1]) / len];
            }
        }
        let point = [x, y];
        for (i, j) in [(0, 2), (0, 1), (1, 2)] {
            let u = directions[i];
            let v = directions[j];
            let det = u[0] * v[1] - u[1] * v[0];
            if det.abs() * len * len < 100. {
                continue;
            }
            let project = |u: f32, v: f32| {
                let mut p = p;
                p[i] += u * len;
                p[j] += v * len;
                self.project_point(a.gizmo_point(p))
            };
            let [Some(a), Some(b), Some(c), Some(d)] = [
                project(0.14, 0.14),
                project(0.42, 0.14),
                project(0.42, 0.42),
                project(0.14, 0.42),
            ] else {
                continue;
            };
            let q = [a, b, c, d];
            if inside_quad(point, q) {
                return Some(GizmoHandle::Plane(i, j, u, v));
            }
        }
        let mut best = None;
        let mut distance = 12.;
        for axis in 0..3 {
            let u = directions[axis];
            let d = [u[0] * len, u[1] * len];
            let n = d[0] * d[0] + d[1] * d[1];
            if n < 25. {
                continue;
            }
            let t = ((x - a0[0]) * d[0] + (y - a0[1]) * d[1]) / n;
            if !(0.10..=1.19).contains(&t) {
                continue;
            }
            let ds = ((x - a0[0] - t * d[0]).powi(2) + (y - a0[1] - t * d[1]).powi(2)).sqrt();
            if ds < distance {
                distance = ds;
                best = Some(GizmoHandle::Axis(axis, u));
            }
        }
        if best.is_none() && ((x - a0[0]).powi(2) + (y - a0[1]).powi(2)).sqrt() < 11. {
            let u = directions[0];
            let v = directions[2];
            if (u[0] * v[1] - u[1] * v[0]).abs() > 0.01 {
                return Some(GizmoHandle::Plane(0, 2, u, v));
            }
        }
        best
    }
    pub fn fly_camera(&mut self, dx: f32, dy: f32, dz: f32) {
        let (right, _, f) = self.camera.basis();
        self.camera.target = add(
            self.camera.target,
            add(mul(right, dx), add([0., dy, 0.], mul(f, dz))),
        );
    }
    pub unsafe fn add_actor(
        &mut self,
        id: usize,
        model: ActorModel,
        transform: ActorTransform,
        start: f32,
        end: f32,
        animation: Option<ClipInfo>,
    ) -> Result<()> {
        if self.actors.iter().any(|a| a.id == id) || self.effects.iter().any(|e| e.id == id) {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x80070057u32 as i32),
                "Duplicate scene actor ID",
            ));
        }
        let (batches, _, _, _) = upload(&self.device, &model.mesh, &mut self.shared_textures)?;
        let info = model
            .tape
            .as_ref()
            .map(|t| t.bone_info())
            .unwrap_or_default();
        let names = info.iter().map(|(n, _)| n.clone()).collect();
        let mut actor = GpuActor {
            id,
            ground_offset: model.ground_offset(),
            model,
            batches,
            transform,
            start,
            end,
            animation,
            segments: vec![],
            last_sample: None,
            last_look_at: vec![],
            last_ik: vec![],
            last_parts: None,
            rig: crate::rig::Rig {
                uid: id as u64 + 1,
                ..Default::default()
            },
            bone_info: info,
            bone_names: names,
            bone_world: vec![],
            last_edits: vec![],
            resolved: None,
            parent_frame: None,
        };
        actor.update_parts(start)?;
        if actor.model.tape.as_ref().is_some_and(|t| t.frames() > 0) {
            let first = actor.animation.as_ref().map(|c| c.first).unwrap_or(0);
            let _ = actor.frame(PoseSample::frame(first), start, &[], &[], false);
        }
        self.actors.push(actor);
        Ok(())
    }
    pub fn actor_model_ref(&self, id: usize) -> Option<crate::model::ModelRef> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.model.source.clone())
    }
    pub fn native_face(
        &self,
        id: usize,
        clip: &crate::asset::ClipInfo,
    ) -> std::io::Result<crate::dialogue::NativeFace> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| std::io::Error::other("Actor missing"))?
            .model
            .native_face(clip)
    }
    pub fn mouth_candidates(&self, id: usize) -> Vec<crate::dialogue::MouthCandidate> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .map(|a| {
                crate::dialogue::mouth_candidates(
                    &a.bone_info,
                    &a.model.bone_subtree_influence_counts(),
                )
            })
            .unwrap_or_default()
    }
    pub fn mouth_axis_calibration(
        &self,
        id: usize,
        bone: usize,
        angle: f32,
    ) -> std::io::Result<Vec<crate::model::MouthAxisPreview>> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| std::io::Error::other("Actor missing"))?
            .model
            .mouth_axis_calibration(bone, angle)
    }
    pub fn focus_distance_for(&self, point: [f32; 3]) -> Option<f32> {
        let eye = self.camera.position();
        let f = unit(sub(self.camera.target, eye));
        let d = dot(sub(point, eye), f);
        (d.is_finite() && d > 0.1).then_some(d)
    }
    pub fn bones(&self, id: usize) -> Vec<(String, Option<usize>)> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.bone_info.clone())
            .unwrap_or_default()
    }
    pub fn actor_local_point(&self, id: usize, world: [f32; 3]) -> Option<[f32; 3]> {
        let a = self
            .actors
            .iter()
            .find(|a| a.id == id && a.visible(self.time))?;
        Some(matrix_point(world, inverse_affine(a.matrix())?))
    }
    pub fn actor_bone_local_position(&self, id: usize, bone: usize) -> Option<[f32; 3]> {
        let a = self
            .actors
            .iter()
            .find(|a| a.id == id && a.visible(self.time))?;
        let m = a.bone_world.get(bone)?;
        Some([m.M41, m.M42, m.M43])
    }
    pub fn actor_bone_axis(&self, id: usize, bone: usize, model_dir: [f32; 3]) -> Option<[f32; 3]> {
        self.actors
            .iter()
            .find(|a| a.id == id)?
            .model
            .tape
            .as_ref()?
            .local_axis_for_direction(bone, model_dir)
    }
    pub fn actor_limb_chain(&self, id: usize, end: usize) -> Option<([usize; 3], [String; 3])> {
        crate::rig::limb_chain(&self.actors.iter().find(|a| a.id == id)?.bone_info, end)
    }
    pub fn bone_matrix(&self, id: usize, bone: usize) -> Option<Matrix4x4> {
        let a = self
            .actors
            .iter()
            .find(|a| a.id == id && a.visible(self.time))?;
        Some(matrix_mul(*a.bone_world.get(bone)?, a.matrix()))
    }
    pub fn actor_world_center(&self, id: usize) -> Option<[f32; 3]> {
        self.actors
            .iter()
            .find(|a| a.id == id && a.visible(self.time))
            .map(GpuActor::center)
    }
    pub fn actor_world_origin(&self, id: usize) -> Option<[f32; 3]> {
        let a = self
            .actors
            .iter()
            .find(|a| a.id == id && a.visible(self.time))?;
        let m = a.matrix();
        Some([m.M41, m.M42, m.M43])
    }
    pub fn bone_position(&self, id: usize, bone: usize) -> Option<[f32; 3]> {
        let m = self.bone_matrix(id, bone)?;
        Some([m.M41, m.M42, m.M43])
    }
    fn bone_ring_radius(&self, m: Matrix4x4) -> f32 {
        // ~24 px in the viewport at any camera distance; smaller than the body transform gizmo.
        self.gizmo_len([m.M41, m.M42, m.M43]) * 0.22 / matrix_scale(m).max(0.001)
    }
    fn bone_overlay(&self, id: usize) -> Vec<(usize, [f32; 2], Option<usize>, u32)> {
        let Some(a) = self
            .actors
            .iter()
            .find(|a| a.id == id && a.visible(self.time))
        else {
            return vec![];
        };
        let human = crate::rig::humanoid_skeleton(&a.bone_info);
        let mut points = Vec::<(usize, [f32; 2], Option<usize>, u32)>::new();
        // Keep the selected bone even if its category is filtered out.
        let mut order: Vec<usize> = (0..a.bone_info.len()).collect();
        order.sort_by_key(|i| {
            if self.selected_bone == Some(*i) {
                0
            } else if a.bone_info[*i].0.to_lowercase().contains("pelvis") {
                1
            } else {
                2
            }
        });
        for i in order {
            let (name, parent) = &a.bone_info[i];
            if self.selected_bone != Some(i) && !self.bone_filter.includes(name, human) {
                continue;
            }
            let Some(p) = self
                .bone_position(id, i)
                .and_then(|v| self.project_point(v))
            else {
                continue;
            };
            if p[0] < -24.
                || p[1] < -24.
                || p[0] > self.width as f32 + 24.
                || p[1] > self.height as f32 + 24.
            {
                continue;
            }
            // Suppress projected joints that lie almost on top of others in body mode.
            if self.bone_filter == crate::rig::BoneFilter::Body
                && points
                    .iter()
                    .any(|(_, q, _, _)| (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) < 25.)
            {
                continue;
            }
            let color = if self.selected_bone == Some(i) {
                0xffffcf55
            } else {
                let n = crate::rig::friendly_bone(name);
                if n.starts_with("Л.") {
                    0xff74cfff
                } else if n.starts_with("П.") {
                    0xff8df5ac
                } else {
                    0xffb4eee3
                }
            };
            points.push((i, p, *parent, color));
        }
        // Connect to the closest visible ancestor rather than drawing a link to hidden joints.
        let ids: std::collections::HashSet<_> = points.iter().map(|(i, _, _, _)| *i).collect();
        for (_, _, parent, _) in &mut points {
            while let Some(p) = *parent {
                if ids.contains(&p) {
                    break;
                }
                *parent = a.bone_info.get(p).and_then(|v| v.1);
            }
        }
        points
    }
    pub fn visible_bone_count(&self, id: usize) -> usize {
        self.bone_overlay(id).len()
    }
    pub fn pick_bone_joint(&self, x: f32, y: f32, radius: f32) -> Option<usize> {
        let id = self.selected?;
        self.bone_overlay(id)
            .into_iter()
            .filter_map(|(i, p, _, _)| {
                let d = ((p[0] - x).powi(2) + (p[1] - y).powi(2)).sqrt();
                (d <= radius).then_some((i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|v| v.0)
    }
    pub fn pick_bone(&self, x: f32, y: f32) -> Option<usize> {
        if let Some(i) = self.pick_bone_joint(x, y, 10.) {
            return Some(i);
        }
        let nodes = self.bone_overlay(self.selected?);
        let mut closest = None;
        let mut best = 6.;
        for (i, p, parent, _) in &nodes {
            let Some(q) = parent.and_then(|id| nodes.iter().find(|n| n.0 == id).map(|n| n.1))
            else {
                continue;
            };
            let v = [p[0] - q[0], p[1] - q[1]];
            let n = v[0] * v[0] + v[1] * v[1];
            if n < 0.0001 {
                continue;
            }
            let t = (((x - q[0]) * v[0] + (y - q[1]) * v[1]) / n).clamp(0., 1.);
            let d = ((x - q[0] - v[0] * t).powi(2) + (y - q[1] - v[1] * t).powi(2)).sqrt();
            if d < best {
                best = d;
                closest = Some(*i)
            }
        }
        closest
    }
    pub fn focus_bone(&mut self, id: usize, bone: usize) {
        if let Some(p) = self.bone_position(id, bone) {
            self.camera.target = p;
            self.camera.distance = match self.bone_filter {
                crate::rig::BoneFilter::LeftHand | crate::rig::BoneFilter::RightHand => 0.72,
                crate::rig::BoneFilter::Face => 0.85,
                crate::rig::BoneFilter::Details => 1.3,
                _ => 2.0,
            };
        }
    }
    /// Visual grip from the installed original weapon/hand animation RF2, not a guessed Euler angle.
    /// Maps the low prop's authored body frame into the high reference's authored hand frame.
    pub fn native_grip_transform(
        &self,
        g: &GameRoot,
        child: usize,
        parent: usize,
        port: usize,
        right: bool,
    ) -> Option<ActorTransform> {
        let prop = self.actors.iter().find(|a| a.id == child)?;
        let actor = self.actors.iter().find(|a| a.id == parent)?;
        let stem = std::path::Path::new(&prop.model.source.rf2)
            .file_stem()?
            .to_str()?
            .to_ascii_lowercase();
        let short = stem
            .trim_start_matches("ded_")
            .trim_start_matches("kir_")
            .trim_end_matches("-low");
        let ref_name = match short {
            "colt" => "W_TH-COLT.RF2".into(),
            "de" => "W_TH-DE.RF2".into(),
            "rpg18" => "W_RPG-18.RF2".into(),
            "strela" => "W_IGLA.RF2".into(),
            other => format!("W_{}.RF2", other.to_ascii_uppercase()),
        };
        let path = g.0.join("rf2/Weapons").join(ref_name);
        let reference = crate::rf2::PoseTape::read(&std::fs::read(path).ok()?).ok()?;
        let info = reference.bone_info();
        let norm = |n: &str| {
            n.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let hand_suffix = if right { "rhand" } else { "lhand" };
        let ref_hand = info
            .iter()
            .position(|(n, _)| norm(n).ends_with(hand_suffix))?;
        let actual_hand = actor
            .bone_info
            .iter()
            .position(|(n, _)| norm(n).ends_with(hand_suffix))?;
        let (_, ref_world) = reference.evaluate(0, false, &[]).ok()?;
        // Match the exact body bone present in both original low and high models.
        let (low_body, high_body) = prop.bone_info.iter().enumerate().find_map(|(i, (n, _))| {
            let n = norm(n);
            if n.is_empty()
                || n.starts_with("port")
                || n == "sceneroot"
                || n.contains("bip")
                || n.starts_with("dummy")
            {
                return None;
            }
            let j = info.iter().position(|(other, _)| norm(other) == n)?;
            Some((i, j))
        })?;
        let low = *prop.bone_world.get(low_body)?;
        let high = mat(*ref_world.get(high_body)?);
        let hand = mat(*ref_world.get(ref_hand)?);
        let actor_hand = self.bone_matrix(parent, actual_hand)?;
        let actual_port = self.bone_matrix(parent, port)?;
        // low->weapon body->reference hand->actual hand->actual port.
        let m = matrix_mul(
            matrix_mul(
                matrix_mul(
                    matrix_mul(inverse_affine(low)?, high),
                    inverse_affine(hand)?,
                ),
                actor_hand,
            ),
            inverse_affine(actual_port)?,
        );
        let t = matrix_transform(m, 0.);
        if t.position.iter().any(|v| !v.is_finite() || v.abs() > 2.)
            || !t.scale.is_finite()
            || !(0.1..=10.).contains(&t.scale)
        {
            return None;
        }
        Some(t)
    }
    pub fn world_actor_transform(&mut self, id: usize) -> Option<ActorTransform> {
        self.resolve_attachments();
        let a = self.actors.iter().find(|a| a.id == id)?;
        Some(matrix_transform(a.matrix(), a.ground_offset))
    }
    pub fn set_rig(&mut self, id: usize, mut rig: crate::rig::Rig) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            rig.sanitize_constraints();
            a.rig = rig;
            a.last_sample = None;
        }
    }
    fn resolve_attachments(&mut self) {
        let n = self.actors.len();
        let mut cache: Vec<Option<(Matrix4x4, Option<Matrix4x4>)>> = vec![None; n];
        let mut state = vec![0u8; n];
        fn visit(
            i: usize,
            actors: &[GpuActor],
            time: f32,
            cache: &mut [Option<(Matrix4x4, Option<Matrix4x4>)>],
            state: &mut [u8],
        ) -> Option<(Matrix4x4, Option<Matrix4x4>)> {
            if state[i] == 2 {
                return cache[i];
            }
            if state[i] == 1 || !actors[i].active(time) {
                return None;
            }
            state[i] = 1;
            let a = &actors[i];
            let local = a.local_matrix();
            let result = (|| {
                if let Some(b) = &a.rig.binding {
                    let j = actors.iter().position(|a| a.rig.uid == b.parent_uid)?;
                    if actors[j].bone_info.get(b.bone)?.0 != b.bone_name {
                        return None;
                    }
                    let bone = *actors[j].bone_world.get(b.bone)?;
                    let (p, _) = visit(j, actors, time, cache, state)?;
                    let parent = matrix_mul(bone, p);
                    Some((matrix_mul(local, parent), Some(parent)))
                } else {
                    Some((local, None))
                }
            })();
            state[i] = 2;
            cache[i] = result;
            result
        }
        for i in 0..n {
            visit(i, &self.actors, self.time, &mut cache, &mut state);
        }
        for (a, v) in self.actors.iter_mut().zip(cache) {
            a.resolved = v.map(|v| v.0);
            a.parent_frame = v.and_then(|v| v.1);
        }
    }
    pub unsafe fn add_effect(
        &mut self,
        g: &GameRoot,
        id: usize,
        relative: &str,
        transform: ActorTransform,
        start: f32,
        end: Option<f32>,
    ) -> std::io::Result<(f32, usize)> {
        if self.actors.iter().any(|a| a.id == id) || self.effects.iter().any(|e| e.id == id) {
            return Err(std::io::Error::other("Duplicate scene object ID"));
        }
        let effect = crate::particle::ParticleLibrary::new(&g.0)?.load(relative)?;
        let textures = effect
            .emitters
            .iter()
            .map(|emitter| {
                emitter
                    .textures
                    .iter()
                    .map(|path| {
                        self.shared_textures
                            .entry(path.clone())
                            .or_insert_with(|| {
                                texture::load(path)
                                    .ok()
                                    .and_then(|t| tex(&self.device, &t).ok())
                            })
                            .clone()
                    })
                    .collect()
            })
            .collect();
        let duration = effect.duration.max(0.05);
        let warnings = effect.warnings.len();
        self.effects.push(GpuEffect {
            id,
            effect,
            textures,
            transform,
            start,
            end: end.unwrap_or(start + duration),
        });
        Ok((duration, warnings))
    }
    pub fn actor_materials(&self, id: usize) -> Vec<String> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .map(|a| {
                a.model
                    .mesh
                    .batches
                    .iter()
                    .map(|b| b.material.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    pub unsafe fn replace_actor_model(&mut self, id: usize, model: ActorModel) -> Result<()> {
        let (batches, _, _, _) = upload(&self.device, &model.mesh, &mut self.shared_textures)?;
        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.model = model;
            a.batches = batches;
            a.ground_offset = a.model.ground_offset();
            a.bone_info = a
                .model
                .tape
                .as_ref()
                .map(|t| t.bone_info())
                .unwrap_or_default();
            a.bone_names = a.bone_info.iter().map(|(n, _)| n.clone()).collect();
            a.last_sample = None;
            a.last_parts = None;
            a.update_parts(self.time)?;
        }
        Ok(())
    }
    pub fn native_actor_bake_info(
        &self,
        id: usize,
        track: &Track,
        duration: f32,
    ) -> std::io::Result<(crate::model::ModelRef, usize)> {
        let a = self.actors.iter().find(|a| a.id == id).ok_or_else(|| {
            std::io::Error::other(format!("{}: RF2 actor not loaded", track.name))
        })?;
        crate::cutscene_actor::validate_track(track, &a.model, duration)?;
        Ok((a.model.source.clone(), a.bone_info.len()))
    }
    pub fn has_scene_object(&self, id: usize) -> bool {
        self.actors.iter().any(|a| a.id == id) || self.effects.iter().any(|e| e.id == id)
    }
    pub fn actor_source(&self, id: usize) -> Option<&str> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.model.source.rf2.as_str())
    }
    pub fn sync_track(&mut self, id: usize, t: &Track) {
        if let Some(e) = self.effects.iter_mut().find(|e| e.id == id) {
            e.start = t.start;
            e.end = t.end;
            if let Some(p) = t.actor.clone() {
                e.transform = p;
            }
        }

        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.start = t.start;
            a.end = t.end;
            a.animation = t.animation.clone();
            a.segments = t.segments.clone();
            a.rig = t.rig.clone();
            a.rig.sanitize_constraints();
            a.last_sample = None;
            if let Some(p) = t.actor.clone() {
                a.transform = p;
            }
        }
    }
    pub fn clear_actors(&mut self) {
        self.actors.clear();
        self.effects.clear();
        self.selected = None;
        self.selected_bone = None;
    }
    pub fn actor_frames(&self, id: usize) -> Option<u16> {
        self.actors
            .iter()
            .find(|a| a.id == id)?
            .model
            .tape
            .as_ref()
            .map(|t| t.frames())
    }
    pub fn set_actor_segments(&mut self, id: usize, segments: Vec<AnimationSegment>) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.segments = segments;
            a.last_sample = None;
        }
    }
    /// Number of actually drawn triangles after original SID/animation visibility.
    pub fn actor_visible_triangles(&self, id: usize) -> Option<usize> {
        self.actors
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.batches.iter().map(|b| b.tri as usize).sum())
    }
    pub fn actor_count(&self) -> usize {
        self.actors.len()
    }
    pub fn focus_actor(&mut self, id: usize) {
        self.resolve_attachments();
        if let Some(e) = self.effects.iter().find(|e| e.id == id) {
            self.selected = Some(id);
            self.camera.target = e.transform.position;
            self.camera.distance = 6.;
            self.camera.pitch = 0.25;
            return;
        }
        if let Some(a) = self.actors.iter().find(|a| a.id == id) {
            self.selected = Some(id);
            self.camera.target = a.center();
            let d = sub(a.model.mesh.max, a.model.mesh.min);
            self.camera.distance =
                (d[0].max(d[1]).max(d[2]) * a.transform.scale * 1.6).clamp(3.5, 50.);
            self.camera.pitch = if d[0].max(d[2]) > 5. { 0.6 } else { 0.15 };
            self.camera.yaw = 0.65;
        }
    }
    pub fn transform_actor(&mut self, id: usize, t: ActorTransform) {
        if let Some(e) = self.effects.iter_mut().find(|e| e.id == id) {
            e.transform = t.clone();
        }

        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.transform = t;
        }
    }
    pub fn delete_actor(&mut self, id: usize) {
        self.actors.retain(|a| a.id != id);
        self.effects.retain(|e| e.id != id);
        for e in &mut self.effects {
            if e.id > id {
                e.id -= 1;
            }
        }
        for a in &mut self.actors {
            if a.id > id {
                a.id -= 1
            }
        }
        self.selected = None;
    }
    pub fn assign_clip(&mut self, id: usize, clip: ClipInfo) -> std::io::Result<()> {
        let a = self
            .actors
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| std::io::Error::other("Select actor"))?;
        let tape = a
            .model
            .tape
            .as_ref()
            .ok_or_else(|| std::io::Error::other("RF2 tape missing"))?;
        if clip.first >= tape.frames() || clip.last >= tape.frames() {
            return Err(std::io::Error::other("QRC clip outside original RF2 tape"));
        }
        a.animation = Some(clip);
        a.last_sample = None;
        Ok(())
    }
    pub unsafe fn set_time(&mut self, t: f32) -> std::io::Result<()> {
        if !t.is_finite() {
            return Err(std::io::Error::other("Invalid timeline position"));
        }
        self.time = t;
        let mut dynamic = false;
        // Native pose + local constraints for everybody. Actors with nonlocal targets only
        // evaluate their base bones in this first pass. Their skin is uploaded in pass two.
        for a in &mut self.actors {
            if !a.active(t)
                || !a
                    .model
                    .tape
                    .as_ref()
                    .is_some_and(|x| a.rig.rest || x.frames() > 0)
            {
                continue;
            }
            let sample = a.pose_sample(t);
            if a.needs_world_targets() {
                a.base_pose(sample, t)?;
                dynamic = true;
            } else {
                let look = a.rig.look_at.clone();
                let ik = a.rig.ik.clone();
                a.frame(sample, t, &look, &ik, false)?;
            }
        }
        self.resolve_attachments();
        if dynamic {
            // Resolve all actor origins from the same base snapshot; cyclic look-at references
            // never read yesterday's pose or depend on actor iteration order.
            let origins: HashMap<u64, [f32; 3]> = self
                .actors
                .iter()
                .filter(|a| a.rig.uid != 0 && a.visible(t))
                .map(|a| {
                    let m = a.matrix();
                    (a.rig.uid, [m.M41, m.M42, m.M43])
                })
                .collect();
            let mut target_bones = HashMap::new();
            for actor in &self.actors {
                for target in actor
                    .rig
                    .look_at
                    .iter()
                    .map(|c| &c.target)
                    .chain(actor.rig.ik.iter().map(|c| &c.target))
                {
                    if let ConstraintTarget::ActorBone { uid, bone, .. } = target {
                        if let Some(other) = self
                            .actors
                            .iter()
                            .find(|a| a.rig.uid == *uid && a.visible(t))
                        {
                            if let (Some(m), Some(name)) =
                                (other.bone_world.get(*bone), other.bone_names.get(*bone))
                            {
                                let world = matrix_mul(*m, other.matrix());
                                target_bones.insert(
                                    (*uid, *bone),
                                    (name.clone(), [world.M41, world.M42, world.M43]),
                                );
                            }
                        }
                    }
                }
            }
            // Build all resolved targets before modifying bones; attachments use base matrices.
            let plans: Vec<_> = self
                .actors
                .iter()
                .enumerate()
                .filter(|(_, a)| {
                    a.active(t)
                        && a.needs_world_targets()
                        && a.model
                            .tape
                            .as_ref()
                            .is_some_and(|x| a.rig.rest || x.frames() > 0)
                })
                .map(|(i, a)| {
                    let (look, ik) = a.resolved_constraints(&origins, &target_bones);
                    (i, a.pose_sample(t), look, ik)
                })
                .collect();
            for (i, sample, look, ik) in plans {
                self.actors[i].frame(sample, t, &look, &ik, true)?;
            }
            self.resolve_attachments();
        }
        Ok(())
    }
    pub fn pick_actor(&self, x: f32, y: f32) -> Option<usize> {
        let o = self.camera.position();
        let (right, up, f) = self.camera.basis();
        let aspect = self.width as f32 / self.height.max(1) as f32;
        let tan = (self.camera.hfov.to_radians() / 2.).tan();
        let dir = unit(add(
            f,
            add(
                mul(right, (2. * x / self.width.max(1) as f32 - 1.) * tan),
                mul(up, (1. - 2. * y / self.height.max(1) as f32) * tan / aspect),
            ),
        ));
        let mut best = None;
        let mut dist = f32::INFINITY;
        for a in &self.actors {
            if !a.visible(self.time) {
                continue;
            }
            let c = a.center();
            let d = sub(a.model.mesh.max, a.model.mesh.min);
            let radius = d[0].max(d[1]).max(d[2]) * a.transform.scale * 0.55;
            let v = sub(c, o);
            let t = dot(v, dir);
            if t > 0.
                && t < dist
                && dot(sub(v, mul(dir, t)), sub(v, mul(dir, t))) <= radius * radius
            {
                best = Some(a.id);
                dist = t
            }
        }
        for e in &self.effects {
            if self.time < e.start || self.time > e.end {
                continue;
            }
            let v = sub(e.transform.position, o);
            let t = dot(v, dir);
            let d = sub(v, mul(dir, t));
            if t > 0. && t < dist && dot(d, d) < 0.45 {
                best = Some(e.id);
                dist = t;
            }
        }
        best
    }
    const SHADOW_SIZE: u32 = 1024;
    unsafe fn update_shadow(&mut self) -> Result<()> {
        self.shadow_active = false;
        if !self.preview_effects || !self.shadows_enabled || !self.sky_active {
            return Ok(());
        }
        let at = self.atmosphere;
        let Some((dir, strength)) = crate::sky_luminary::sun_direction(
            self.environment.minute,
            at.sky_a,
            at.sky_b,
            at.blend,
        ) else {
            return Ok(());
        };
        let eye = self.camera.position();
        let Some(native) = self.native_shadow.as_ref() else {
            return Ok(());
        };
        // SDK Shadow.txt enumerates dynamic RF2 casters. Static scenery shadows already exist in LV2 baked maps.
        let mut casters: Vec<_> = self
            .actors
            .iter()
            .filter(|a| a.visible(self.time) && native.description(&a.model.source.rf2).is_some())
            .collect();
        casters.sort_by(|a, b| {
            let v = |p: [f32; 3]| dot(sub(p, eye), sub(p, eye));
            v(a.transform.position)
                .total_cmp(&v(b.transform.position))
                .then(a.id.cmp(&b.id))
        });
        casters.truncate(native.game.max_dynamic_count.clamp(1, 32));
        if casters.is_empty() {
            return Ok(());
        }
        let toward = unit(sub(self.camera.target, eye));
        let focus = add(eye, mul(toward, 25.));
        let center = [
            (focus[0] / 3.).round() * 3.,
            (self.camera.target[1] / 4.).round() * 4.,
            (focus[2] / 3.).round() * 3.,
        ];
        let mut key = 0xcbf29ce484222325u64;
        let mut hash = |v: u32| key = (key ^ v as u64).wrapping_mul(0x100000001b3);
        for v in center.into_iter().chain(dir) {
            hash(v.to_bits())
        }
        hash(self.placed_count as u32);
        for a in &casters {
            hash(a.id as u32);
            hash(self.time.to_bits());
            let m = a.matrix();
            let words = std::slice::from_raw_parts((&m as *const Matrix4x4).cast::<f32>(), 16);
            for v in words {
                hash(v.to_bits())
            }
            for bone in &a.bone_world {
                for v in std::slice::from_raw_parts((bone as *const Matrix4x4).cast::<f32>(), 16) {
                    hash(v.to_bits())
                }
            }
        }
        self.shadow_strength = strength;
        if self.shadow_key == Some(key) && self.shadow_target.is_some() {
            self.shadow_active = true;
            return Ok(());
        }
        let d = &self.device;
        if self.shadow_target.is_none() {
            let mut tex = None;
            d.CreateTexture(
                Self::SHADOW_SIZE,
                Self::SHADOW_SIZE,
                1,
                D3DUSAGE_RENDERTARGET as u32,
                D3DFMT_A8R8G8B8,
                D3DPOOL_DEFAULT,
                &mut tex,
                null_mut(),
            )?;
            let tex = tex.unwrap();
            let surface = tex.GetSurfaceLevel(0)?;
            let mut depth = None;
            d.CreateDepthStencilSurface(
                Self::SHADOW_SIZE,
                Self::SHADOW_SIZE,
                self.pp.AutoDepthStencilFormat,
                D3DMULTISAMPLE_NONE,
                0,
                true,
                &mut depth,
                null_mut(),
            )?;
            self.shadow_target = Some(Reflection {
                texture: tex.cast()?,
                surface,
                depth: depth.unwrap(),
            });
        }
        let target = self.shadow_target.as_ref().unwrap();
        let camera_pos = sub(center, mul(dir, 110.));
        let z = unit(dir);
        let x = unit(cross([0., 1., 0.], z));
        let y = cross(z, x);
        let view = mat([
            [x[0], y[0], z[0], 0.],
            [x[1], y[1], z[1], 0.],
            [x[2], y[2], z[2], 0.],
            [
                -dot(x, camera_pos),
                -dot(y, camera_pos),
                -dot(z, camera_pos),
                1.,
            ],
        ]);
        let radius = 65.;
        let projection = mat([
            [1. / radius, 0., 0., 0.],
            [0., 1. / radius, 0., 0.],
            [0., 0., 1. / 240., 0.],
            [0., 0., 0., 1.],
        ]);
        let vp = matrix_mul(view, projection);
        let frustum = Frustum::new(view, projection);
        let old = d.GetRenderTarget(0)?;
        let old_depth = d.GetDepthStencilSurface()?;
        let mut old_viewport = D3DVIEWPORT9::default();
        d.GetViewport(&mut old_viewport)?;
        let result = (|| -> Result<()> {
            d.SetTexture(4, None::<&IDirect3DBaseTexture9>)?;
            d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
            d.SetRenderTarget(0, &target.surface)?;
            d.SetDepthStencilSurface(&target.depth)?;
            d.Clear(
                0,
                null(),
                (D3DCLEAR_TARGET | D3DCLEAR_ZBUFFER) as u32,
                0xffffffff,
                1.,
                0,
            )?;
            d.BeginScene()?;
            let draw = (|| -> Result<()> {
                d.SetFVF(FVF)?;
                d.SetVertexShader(&self.shadow_vertex_shader)?;
                d.SetPixelShader(&self.shadow_pixel_shader)?;
                d.SetVertexShaderConstantF(4, (&vp as *const Matrix4x4).cast(), 4)?;
                d.SetRenderState(D3DRS_ZENABLE, 1)?;
                d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
                d.SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)?;
                d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
                d.SetRenderState(D3DRS_FOGENABLE, 0)?;
                d.SetRenderState(D3DRS_CLIPPLANEENABLE, 0)?;
                d.SetSamplerState(0, D3DSAMP_ADDRESSU, D3DTADDRESS_WRAP.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_ADDRESSV, D3DTADDRESS_WRAP.0 as u32)?;
                let draw_model = |batches: &[GpuBatch], m: Matrix4x4| -> Result<()> {
                    d.SetVertexShaderConstantF(0, (&m as *const Matrix4x4).cast(), 4)?;
                    for b in batches
                        .iter()
                        .filter(|b| b.tri > 0 && !b.blend && !b.water && !b.ignore_light)
                    {
                        if !frustum.visible(b.bounds.transform(m), None) {
                            continue;
                        }
                        let c = [if b.alpha { 1. } else { 0. }, 0., 0., 0.];
                        d.SetPixelShaderConstantF(0, c.as_ptr(), 1)?;
                        d.SetTexture(0, &b.base)?;
                        d.SetStreamSource(0, &b.vb, 0, std::mem::size_of::<Vertex>() as u32)?;
                        d.SetIndices(&b.ib)?;
                        d.DrawIndexedPrimitive(D3DPT_TRIANGLELIST, 0, 0, b.n, 0, b.tri)?;
                        self.pass_calls.set(self.pass_calls.get() + 1);
                    }
                    Ok(())
                };
                for a in &casters {
                    let m = a.matrix();
                    if frustum.visible(
                        Bounds::new(a.model.mesh.min, a.model.mesh.max).transform(m),
                        None,
                    ) {
                        draw_model(&a.batches, m)?;
                    }
                }
                Ok(())
            })();
            let end = d.EndScene();
            draw?;
            end?;
            Ok(())
        })();
        d.SetVertexShader(None::<&IDirect3DVertexShader9>)?;
        d.SetPixelShader(None::<&IDirect3DPixelShader9>)?;
        d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
        d.SetRenderTarget(0, &old)?;
        d.SetDepthStencilSurface(&old_depth)?;
        d.SetViewport(&old_viewport)?;
        if result.is_ok() {
            self.shadow_key = Some(key);
            self.shadow_matrix = vp;
            self.shadow_active = true;
        } else {
            self.shadow_key = None;
        }
        Ok(())
    }
    unsafe fn reflection_target(&mut self) -> Result<()> {
        if self.reflection.is_some() {
            return Ok(());
        }
        let d = &self.device;
        let w = (self.width / 2).clamp(128, 1024);
        let h = (self.height / 2).clamp(128, 1024);
        let mut t = None;
        d.CreateTexture(
            w,
            h,
            1,
            D3DUSAGE_RENDERTARGET as u32,
            D3DFMT_A8R8G8B8,
            D3DPOOL_DEFAULT,
            &mut t,
            null_mut(),
        )?;
        let t = t.unwrap();
        let surface = t.GetSurfaceLevel(0)?;
        let mut depth = None;
        d.CreateDepthStencilSurface(
            w,
            h,
            self.pp.AutoDepthStencilFormat,
            D3DMULTISAMPLE_NONE,
            0,
            true,
            &mut depth,
            null_mut(),
        )?;
        self.reflection = Some(Reflection {
            texture: t.cast()?,
            surface,
            depth: depth.unwrap(),
        });
        Ok(())
    }
    unsafe fn render_passes(&mut self) -> Result<()> {
        self.resolve_attachments();
        self.update_detail();
        self.reflection_active = false;
        self.pass_calls.set(0);
        self.update_shadow()?;
        let view = self.camera.view();
        let projection = self
            .camera
            .projection(self.width as f32 / self.height.max(1) as f32);
        let frustum = Frustum::new(view, projection);
        if let Some(y) = self.reflection_plane.filter(|y| {
            self.preview_effects
                && self.show_water
                && self.camera.position()[1] > *y + 0.1
                && self.batches.iter().any(|b| {
                    b.water_plane.is_some_and(|z| (z - *y).abs() < 0.05)
                        && frustum.visible(b.bounds, None)
                })
        }) {
            if self.reflection_target().is_ok() {
                let d = &self.device;
                let rt = d.GetRenderTarget(0)?;
                let ds = d.GetDepthStencilSurface()?;
                let r = self.reflection.as_ref().unwrap();
                let result = (|| -> Result<()> {
                    d.SetTexture(2, None::<&IDirect3DBaseTexture9>)?;
                    d.SetTexture(3, None::<&IDirect3DBaseTexture9>)?;
                    d.SetRenderTarget(0, &r.surface)?;
                    d.SetDepthStencilSurface(&r.depth)?;
                    let mut view = self.camera.view();
                    let orig = view;
                    view.M21 = -orig.M21;
                    view.M22 = -orig.M22;
                    view.M23 = -orig.M23;
                    view.M24 = -orig.M24;
                    view.M41 += 2. * y * orig.M21;
                    view.M42 += 2. * y * orig.M22;
                    view.M43 += 2. * y * orig.M23;
                    view.M44 += 2. * y * orig.M24;
                    self.draw_pass(&view, Some(y), false)
                })();
                d.SetRenderState(D3DRS_CLIPPLANEENABLE, 0)?;
                d.SetRenderTarget(0, &rt)?;
                d.SetDepthStencilSurface(&ds)?;
                self.reflection_active = result.is_ok();
            }
        }
        self.draw_pass(&view, None, self.reflection_active)?;
        self.draw_calls = self.pass_calls.get();
        Ok(())
    }
    pub unsafe fn draw(&mut self) -> Result<()> {
        self.render_passes()?;
        self.device
            .Present(null(), null(), HWND(null_mut()), null())
    }
    /// Subtitle text is composited into the same backbuffer before Present;
    /// unlike a GDI window overlay it cannot flash between scene and text.
    pub unsafe fn draw_with_subtitles(&mut self, track: &crate::dialogue::SubtitleTrack, t: f32, scale: u16) -> Result<()> {
        self.render_passes()?;
        let overlay=self.composite_subtitles(track, t, scale);
        let present=self.device.Present(null(), null(), HWND(null_mut()), null());
        overlay.and(present)
    }
    unsafe fn composite_subtitles(&mut self, track: &crate::dialogue::SubtitleTrack, t: f32, scale: u16) -> Result<()> {
        let Some((generation, raster)) = self.subtitle_painter.prepare(self.width,self.height,track,t,scale)
            .map_err(|e| windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32),e.to_string()))? else { return Ok(()); };
        let (x,y,w,h)=(raster.x as f32,raster.y as f32,raster.width as f32,raster.height as f32);
        let d=&self.device;
        if self.subtitle_texture.as_ref().is_none_or(|(g,_)| *g!=generation) {
            let pixels = raster.texels();
            // Single-level managed texture: a single upload when the cue changes.
            let mut out=None;
            d.CreateTexture(pixels.w,pixels.h,1,0,D3DFMT_A8R8G8B8,D3DPOOL_MANAGED,&mut out,null_mut())?;
            let texture=out.unwrap();
            let mut lock=D3DLOCKED_RECT::default();
            texture.LockRect(0,&mut lock,null(),0)?;
            for row in 0..pixels.h as usize {
                std::ptr::copy_nonoverlapping(pixels.bgra.as_ptr().add(row*pixels.w as usize*4),(lock.pBits as *mut u8).offset(row as isize*lock.Pitch as isize),pixels.w as usize*4);
            }
            texture.UnlockRect(0)?;
            self.subtitle_texture=Some((generation,texture.cast()?));
        }
        let texture=&self.subtitle_texture.as_ref().unwrap().1;
        #[repr(C)]
        struct Quad { pos:[f32;4], uv:[f32;2] }
        // D3D9 half-pixel correction keeps glyphs crisp at 1:1 texture sampling.
        let (x,y)=(x-0.5,y-0.5);
        let quad=[Quad{pos:[x,y,0.,1.],uv:[0.,0.]},Quad{pos:[x+w,y,0.,1.],uv:[1.,0.]},Quad{pos:[x,y+h,0.,1.],uv:[0.,1.]},Quad{pos:[x+w,y+h,0.,1.],uv:[1.,1.]}];
        let state=d.CreateStateBlock(D3DSBT_ALL)?;
        d.BeginScene()?;
        let result=(||->Result<()> {
            d.SetVertexShader(None::<&IDirect3DVertexShader9>)?;
            d.SetPixelShader(None::<&IDirect3DPixelShader9>)?;
            d.SetFVF(D3DFVF_XYZRHW | D3DFVF_TEX1)?;
            for (rs,value) in [(D3DRS_ZENABLE,0),(D3DRS_ZWRITEENABLE,0),(D3DRS_ALPHATESTENABLE,0),(D3DRS_ALPHABLENDENABLE,1),(D3DRS_FOGENABLE,0),(D3DRS_LIGHTING,0),(D3DRS_CULLMODE,D3DCULL_NONE.0 as u32),(D3DRS_SRCBLEND,D3DBLEND_SRCALPHA.0 as u32),(D3DRS_DESTBLEND,D3DBLEND_INVSRCALPHA.0 as u32),(D3DRS_BLENDOP,D3DBLENDOP_ADD.0 as u32),(D3DRS_SCISSORTESTENABLE,0),(D3DRS_COLORWRITEENABLE,15)] {d.SetRenderState(rs,value)?;}
            d.SetTexture(0,texture)?;
            for (s,v) in [(D3DSAMP_ADDRESSU,D3DTADDRESS_CLAMP.0 as u32),(D3DSAMP_ADDRESSV,D3DTADDRESS_CLAMP.0 as u32),(D3DSAMP_MINFILTER,D3DTEXF_POINT.0 as u32),(D3DSAMP_MAGFILTER,D3DTEXF_POINT.0 as u32),(D3DSAMP_MIPFILTER,D3DTEXF_NONE.0 as u32)] {d.SetSamplerState(0,s,v)?;}
            for (s,v) in [(D3DTSS_TEXCOORDINDEX,0),(D3DTSS_TEXTURETRANSFORMFLAGS,0),(D3DTSS_COLOROP,D3DTOP_SELECTARG1.0 as u32),(D3DTSS_COLORARG1,D3DTA_TEXTURE),(D3DTSS_ALPHAOP,D3DTOP_SELECTARG1.0 as u32),(D3DTSS_ALPHAARG1,D3DTA_TEXTURE)] {d.SetTextureStageState(0,s,v)?;}
            for stage in 1..=4 {d.SetTextureStageState(stage,D3DTSS_COLOROP,D3DTOP_DISABLE.0 as u32)?;d.SetTextureStageState(stage,D3DTSS_ALPHAOP,D3DTOP_DISABLE.0 as u32)?;}
            d.DrawPrimitiveUP(D3DPT_TRIANGLESTRIP,2,quad.as_ptr().cast(),std::mem::size_of::<Quad>() as u32)?;
            Ok(())
        })();
        let end=d.EndScene();
        let restore=state.Apply();
        result.and(end).and(restore)
    }
    pub unsafe fn movie_target(&self, width: u32, height: u32) -> Result<FrameTarget> {
        let mut color = None;
        let mut depth = None;
        let mut readback = None;
        self.device.CreateRenderTarget(
            width,
            height,
            D3DFMT_X8R8G8B8,
            D3DMULTISAMPLE_NONE,
            0,
            false,
            &mut color,
            null_mut(),
        )?;
        self.device.CreateDepthStencilSurface(
            width,
            height,
            self.pp.AutoDepthStencilFormat,
            D3DMULTISAMPLE_NONE,
            0,
            true,
            &mut depth,
            null_mut(),
        )?;
        self.device.CreateOffscreenPlainSurface(
            width,
            height,
            D3DFMT_X8R8G8B8,
            D3DPOOL_SYSTEMMEM,
            &mut readback,
            null_mut(),
        )?;
        Ok(FrameTarget {
            width,
            height,
            color: color.unwrap(),
            depth: depth.unwrap(),
            readback: readback.unwrap(),
            reflection: None,
        })
    }
    /// Render exactly one clean BGRA frame at the chosen resolution, including sky and reflection passes.
    /// No Present, no gizmos, no desktop readback and no swap chain resize.
    pub unsafe fn movie_frame(&mut self, target: &mut FrameTarget) -> Result<Vec<u8>> {
        let flags = (
            self.preview_effects,
            self.show_water,
            self.show_details,
            self.shadows_enabled,
            self.bloom_enabled,
            self.flares_enabled,
            self.use_game_light,
        );
        self.preview_effects = true;
        self.show_water = true;
        self.show_details = true;
        self.shadows_enabled = true;
        self.bloom_enabled = true;
        self.flares_enabled = true;
        self.use_game_light = true;
        let result = self.preview_frame(target);
        (
            self.preview_effects,
            self.show_water,
            self.show_details,
            self.shadows_enabled,
            self.bloom_enabled,
            self.flares_enabled,
            self.use_game_light,
        ) = flags;
        if result.is_ok() && self.camera_lens.dof_strength > 0. && !self.dof_active.get() {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x80004005u32 as i32),
                "Authored depth of field was not rendered",
            ));
        }
        result
    }
    /// Clean offscreen frame with the current preview settings, for diagnostics and QA.
    pub unsafe fn preview_frame(&mut self, target: &mut FrameTarget) -> Result<Vec<u8>> {
        let d = self.device.clone();
        let old_color = d.GetRenderTarget(0)?;
        let old_depth = d.GetDepthStencilSurface()?;
        let mut old_viewport = D3DVIEWPORT9::default();
        d.GetViewport(&mut old_viewport)?;
        let dims = (self.width, self.height);
        let selected = self.selected.take();
        let bone_mode = std::mem::replace(&mut self.bone_mode, false);
        let reflection_active = self.reflection_active;
        std::mem::swap(&mut self.reflection, &mut target.reflection);
        self.width = target.width;
        self.height = target.height;
        let result = (|| -> Result<Vec<u8>> {
            d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
            d.SetRenderTarget(0, &target.color)?;
            d.SetDepthStencilSurface(&target.depth)?;
            self.render_passes()?;
            d.GetRenderTargetData(&target.color, &target.readback)?;
            let mut lock = D3DLOCKED_RECT::default();
            target
                .readback
                .LockRect(&mut lock, null(), D3DLOCK_READONLY as u32)?;
            let mut out = Vec::with_capacity((target.width * target.height * 4) as usize);
            for y in 0..target.height as isize {
                out.extend_from_slice(std::slice::from_raw_parts(
                    (lock.pBits as *const u8).offset(y * lock.Pitch as isize),
                    target.width as usize * 4,
                ));
            }
            target.readback.UnlockRect()?;
            Ok(out)
        })();
        // Restore the working device even if capture failed.
        self.width = dims.0;
        self.height = dims.1;
        self.selected = selected;
        self.bone_mode = bone_mode;
        self.reflection_active = reflection_active;
        std::mem::swap(&mut self.reflection, &mut target.reflection);
        let restore = (|| -> Result<()> {
            d.SetTexture(2, None::<&IDirect3DBaseTexture9>)?;
            d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
            d.SetRenderTarget(0, &old_color)?;
            d.SetDepthStencilSurface(&old_depth)?;
            d.SetViewport(&old_viewport)?;
            Ok(())
        })();
        restore?;
        result
    }
    /// QA export of the actual GPU framebuffer. No desktop or game-process capture.
    pub unsafe fn capture_bmp(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        self.resolve_attachments();
        self.update_detail();
        self.update_shadow().map_err(std::io::Error::other)?;
        self.draw_pass(&self.camera.view(), None, false)
            .map_err(std::io::Error::other)?;
        let d = &self.device;
        let rt = d.GetRenderTarget(0).map_err(std::io::Error::other)?;
        let mut desc = D3DSURFACE_DESC::default();
        rt.GetDesc(&mut desc).map_err(std::io::Error::other)?;
        let mut dest = None;
        d.CreateOffscreenPlainSurface(
            desc.Width,
            desc.Height,
            desc.Format,
            D3DPOOL_SYSTEMMEM,
            &mut dest,
            null_mut(),
        )
        .map_err(std::io::Error::other)?;
        let dest = dest.unwrap();
        d.GetRenderTargetData(&rt, &dest)
            .map_err(std::io::Error::other)?;
        let mut locks = D3DLOCKED_RECT::default();
        dest.LockRect(&mut locks, null(), D3DLOCK_READONLY as u32)
            .map_err(std::io::Error::other)?;
        let n = (desc.Width * desc.Height * 4) as usize;
        let mut out = Vec::with_capacity(54 + n);
        out.extend(b"BM");
        out.extend((54 + n as u32).to_le_bytes());
        out.extend([0u8; 4]);
        out.extend(54u32.to_le_bytes());
        out.extend(40u32.to_le_bytes());
        out.extend(desc.Width.to_le_bytes());
        out.extend((-(desc.Height as i32)).to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend((n as u32).to_le_bytes());
        out.extend([0u8; 16]);
        for y in 0..desc.Height as isize {
            let row = std::slice::from_raw_parts(
                (locks.pBits as *const u8).offset(y * locks.Pitch as isize),
                desc.Width as usize * 4,
            );
            out.extend(row);
        }
        dest.UnlockRect().map_err(std::io::Error::other)?;
        std::fs::write(path, out)
    }
    /// One quarter-size bright pass, native four-tap blur twice, and additive composite.
    /// Performed outside the editor overlay's BeginScene so gizmos are never blurred.
    unsafe fn draw_bloom(&self) -> Result<()> {
        self.bloom_active.set(false);
        if !self.bloom_enabled || !self.sky_active {
            return Ok(());
        }
        let d = &self.device;
        let size = ((self.width / 4).max(64), (self.height / 4).max(64));
        let mut state = self.bloom_targets.borrow_mut();
        if state.as_ref().is_none_or(|t| t.dims != size) {
            let mut textures = vec![];
            let mut surfaces = vec![];
            for _ in 0..2 {
                let mut o = None;
                d.CreateTexture(
                    size.0,
                    size.1,
                    1,
                    D3DUSAGE_RENDERTARGET as u32,
                    D3DFMT_A8R8G8B8,
                    D3DPOOL_DEFAULT,
                    &mut o,
                    null_mut(),
                )?;
                let t = o.unwrap();
                surfaces.push(t.GetSurfaceLevel(0)?);
                textures.push(t.cast()?);
            }
            *state = Some(BloomTargets {
                dims: size,
                textures: textures.try_into().ok().unwrap(),
                surfaces: surfaces.try_into().ok().unwrap(),
            });
        }
        let target = state.as_ref().unwrap();
        let old = d.GetRenderTarget(0)?;
        let old_depth = d.GetDepthStencilSurface()?;
        let mut old_viewport = D3DVIEWPORT9::default();
        d.GetViewport(&mut old_viewport)?;
        // StretchRect is outside BeginScene and never reads the desktop.
        d.SetTexture(0, None::<&IDirect3DBaseTexture9>)?;
        d.StretchRect(&old, null(), &target.surfaces[0], null(), D3DTEXF_LINEAR)?;
        let result = (|| -> Result<()> {
            d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
            d.BeginScene()?;
            let pass = (|| -> Result<()> {
                #[repr(C)]
                struct Quad {
                    p: [f32; 3],
                    uv: [f32; 2],
                }
                let quad = [
                    Quad {
                        p: [-1., -1., 0.],
                        uv: [0., 1.],
                    },
                    Quad {
                        p: [-1., 1., 0.],
                        uv: [0., 0.],
                    },
                    Quad {
                        p: [1., -1., 0.],
                        uv: [1., 1.],
                    },
                    Quad {
                        p: [1., 1., 0.],
                        uv: [1., 0.],
                    },
                ];
                d.SetFVF(D3DFVF_XYZ | D3DFVF_TEX1)?;
                d.SetVertexShader(&self.post_vertex_shader)?;
                d.SetRenderState(D3DRS_ZENABLE, 0)?;
                d.SetRenderState(D3DRS_ZWRITEENABLE, 0)?;
                d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
                d.SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)?;
                d.SetRenderState(D3DRS_FOGENABLE, 0)?;
                d.SetSamplerState(0, D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
                for (src, dst, shader, c) in [
                    (0, 1, 0, [0., 0., 0., 0.]),
                    (1, 0, 1, [1. / size.0 as f32, 0., 0., 0.]),
                    (0, 1, 1, [0., 1. / size.1 as f32, 0., 0.]),
                ] {
                    d.SetTexture(0, None::<&IDirect3DBaseTexture9>)?;
                    d.SetRenderTarget(0, &target.surfaces[dst])?;
                    d.SetTexture(0, &target.textures[src])?;
                    d.SetPixelShader(&self.bloom_shaders[shader])?;
                    d.SetPixelShaderConstantF(0, c.as_ptr(), 1)?;
                    d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                    d.DrawPrimitiveUP(
                        D3DPT_TRIANGLESTRIP,
                        2,
                        quad.as_ptr().cast(),
                        std::mem::size_of::<Quad>() as u32,
                    )?;
                    self.pass_calls.set(self.pass_calls.get() + 1);
                }
                d.SetTexture(0, None::<&IDirect3DBaseTexture9>)?;
                d.SetRenderTarget(0, &old)?;
                d.SetTexture(0, &target.textures[1])?;
                d.SetPixelShader(&self.bloom_shaders[2])?;
                // The original final diffuse multiplier is not yet recovered; restrained preview.
                let weight = [0., 0., 0.075, 0.];
                d.SetPixelShaderConstantF(0, weight.as_ptr(), 1)?;
                d.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
                d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_ONE.0 as u32)?;
                d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_ONE.0 as u32)?;
                d.DrawPrimitiveUP(
                    D3DPT_TRIANGLESTRIP,
                    2,
                    quad.as_ptr().cast(),
                    std::mem::size_of::<Quad>() as u32,
                )?;
                self.pass_calls.set(self.pass_calls.get() + 1);
                Ok(())
            })();
            let end = d.EndScene();
            pass?;
            end?;
            Ok(())
        })();
        d.SetTexture(0, None::<&IDirect3DBaseTexture9>)?;
        d.SetVertexShader(None::<&IDirect3DVertexShader9>)?;
        d.SetPixelShader(None::<&IDirect3DPixelShader9>)?;
        d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
        d.SetRenderTarget(0, &old)?;
        d.SetDepthStencilSurface(&old_depth)?;
        d.SetViewport(&old_viewport)?;
        d.SetRenderState(D3DRS_ZENABLE, 1)?;
        d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
        d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
        d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
        self.bloom_active.set(result.is_ok());
        result
    }
    pub fn set_camera_lens(&mut self, lens: crate::camera_shots::CameraLens) {
        self.camera_lens = lens.clean();
        if self.camera_lens.dof_strength == 0. {
            self.dof_active.set(false);
        }
    }
    pub fn dof_supported(&self) -> bool {
        self.dof_depth_shader.is_some() && self.dof_shader.is_some()
    }
    /// Real eye-space depth pass using the same culled draw list and animated
    /// vertex buffers as the colour pass. Called outside BeginScene and only
    /// for the main camera (never reflection/shadow or editor overlays).
    unsafe fn draw_dof(
        &self,
        view: &Matrix4x4,
        list: &[(&GpuBatch, Matrix4x4, Option<Sample>)],
    ) -> Result<()> {
        self.dof_active.set(false);
        let lens = self.camera_lens.clean();
        if lens.dof_strength <= 0. {
            return Ok(());
        }
        let (Some(depth_shader), Some(composite_shader)) =
            (&self.dof_depth_shader, &self.dof_shader)
        else {
            return Ok(());
        };
        let d = &self.device;
        let size = (self.width.max(1), self.height.max(1));
        let mut state = self.dof_targets.borrow_mut();
        if state.as_ref().is_none_or(|t| t.dims != size) {
            let new_targets = (|| -> Result<DofTargets> {
                let mut color = None;
                let mut depth = None;
                d.CreateTexture(
                    size.0,
                    size.1,
                    1,
                    D3DUSAGE_RENDERTARGET as u32,
                    D3DFMT_A8R8G8B8,
                    D3DPOOL_DEFAULT,
                    &mut color,
                    null_mut(),
                )?;
                d.CreateTexture(
                    size.0,
                    size.1,
                    1,
                    D3DUSAGE_RENDERTARGET as u32,
                    D3DFMT_A8R8G8B8,
                    D3DPOOL_DEFAULT,
                    &mut depth,
                    null_mut(),
                )?;
                let color = color.unwrap();
                let depth = depth.unwrap();
                let mut z = None;
                d.CreateDepthStencilSurface(
                    size.0,
                    size.1,
                    self.pp.AutoDepthStencilFormat,
                    D3DMULTISAMPLE_NONE,
                    0,
                    true,
                    &mut z,
                    null_mut(),
                )?;
                Ok(DofTargets {
                    dims: size,
                    color_surface: color.GetSurfaceLevel(0)?,
                    depth_surface: depth.GetSurfaceLevel(0)?,
                    color: color.cast()?,
                    depth: depth.cast()?,
                    z: z.unwrap(),
                })
            })();
            // Allocation failure is a sharp-image fallback, not a failed MP4.
            let Ok(new_targets) = new_targets else {
                return Ok(());
            };
            *state = Some(new_targets);
        }
        let targets = state.as_ref().expect("depth-of-field targets");
        let old_color = d.GetRenderTarget(0)?;
        let old_depth = d.GetDepthStencilSurface()?;
        let mut old_viewport = D3DVIEWPORT9::default();
        d.GetViewport(&mut old_viewport)?;
        let mut compositing = false;
        let result = (|| -> Result<()> {
            d.SetTexture(0, None::<&IDirect3DBaseTexture9>)?;
            d.SetTexture(1, None::<&IDirect3DBaseTexture9>)?;
            d.StretchRect(
                &old_color,
                null(),
                &targets.color_surface,
                null(),
                D3DTEXF_NONE,
            )?;
            d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
            d.SetRenderTarget(0, &targets.depth_surface)?;
            d.SetDepthStencilSurface(&targets.z)?;
            d.Clear(
                0,
                null(),
                (D3DCLEAR_TARGET | D3DCLEAR_ZBUFFER) as u32,
                0xffffffff,
                1.,
                0,
            )?;
            // White packed depth is the far plane, including sky. Material
            // layers and transparent particles don't overwrite solid geometry.
            d.BeginScene()?;
            let pass = (|| -> Result<()> {
                d.SetFVF(FVF)?;
                d.SetVertexShader(&self.surface_vertex_shader)?;
                d.SetPixelShader(depth_shader)?;
                let projection = self.camera.projection(size.0 as f32 / size.1 as f32);
                d.SetVertexShaderConstantF(4, (view as *const Matrix4x4).cast(), 4)?;
                d.SetVertexShaderConstantF(8, (&projection as *const Matrix4x4).cast(), 4)?;
                d.SetRenderState(D3DRS_ZENABLE, 1)?;
                d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
                d.SetRenderState(D3DRS_ZFUNC, D3DCMP_LESSEQUAL.0 as u32)?;
                d.SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)?;
                d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
                d.SetRenderState(D3DRS_FOGENABLE, 0)?;
                d.SetRenderState(D3DRS_CLIPPLANEENABLE, 0)?;
                let effect_time = if self.preview_effects { self.time } else { 0. };
                let k = ((effect_time * 0.1).sin().abs()
                    + (effect_time * 0.05555556).sin()
                    + (effect_time * 0.2).sin())
                .mul_add(2., 0.)
                .clamp(0., 1.)
                    * 0.015;
                let mut last_world = None;
                let mut last_detail = None;
                for &(b, world, _) in list
                    .iter()
                    .filter(|(b, _, _)| b.tri > 0 && (!b.blend || b.water))
                {
                    if last_world != Some(world) {
                        d.SetVertexShaderConstantF(0, (&world as *const Matrix4x4).cast(), 4)?;
                        last_world = Some(world);
                    }
                    if last_detail != Some(b.detail) {
                        let wind = [effect_time * 10., k, if b.detail { 1. } else { 0. }, 0.];
                        d.SetVertexShaderConstantF(15, wind.as_ptr(), 1)?;
                        last_detail = Some(b.detail);
                    }
                    // The same native alpha test and texture UV offset as the colour pass.
                    let alpha_source = if b.mask.is_some() {
                        3.
                    } else if b.vertex_alpha {
                        2.
                    } else if b.alpha || b.blend {
                        1.
                    } else {
                        0.
                    };
                    let constants = [
                        [
                            if b.alpha { 1. } else { 0. },
                            alpha_source,
                            if b.fx.high_contrast { 1. } else { 0. },
                            b.fx.alpha_power,
                        ],
                        [
                            effect_time * b.fx.uv_scroll[0],
                            effect_time * b.fx.uv_scroll[1],
                            0.,
                            0.,
                        ],
                    ];
                    d.SetPixelShaderConstantF(0, constants.as_ptr().cast(), 2)?;
                    if b.alpha {
                        let filter = if b.filtered {
                            D3DTEXF_LINEAR
                        } else {
                            D3DTEXF_POINT
                        };
                        for state in [D3DSAMP_MINFILTER, D3DSAMP_MAGFILTER] {
                            d.SetSamplerState(0, state, filter.0 as u32)?;
                            d.SetSamplerState(1, state, D3DTEXF_LINEAR.0 as u32)?;
                        }
                        d.SetSamplerState(0, D3DSAMP_MIPFILTER, D3DTEXF_LINEAR.0 as u32)?;
                        d.SetSamplerState(1, D3DSAMP_MIPFILTER, D3DTEXF_LINEAR.0 as u32)?;
                        for (i, key) in [D3DSAMP_ADDRESSU, D3DSAMP_ADDRESSV].into_iter().enumerate()
                        {
                            let address = if b.fx.wrap[i] {
                                D3DTADDRESS_WRAP
                            } else {
                                D3DTADDRESS_CLAMP
                            };
                            d.SetSamplerState(0, key, address.0 as u32)?;
                            d.SetSamplerState(1, key, D3DTADDRESS_CLAMP.0 as u32)?;
                        }
                        d.SetTexture(0, &b.base)?;
                        d.SetTexture(1, b.mask.as_ref().unwrap_or(&b.light))?;
                    }
                    d.SetStreamSource(0, &b.vb, 0, std::mem::size_of::<Vertex>() as u32)?;
                    d.SetIndices(&b.ib)?;
                    d.DrawIndexedPrimitive(D3DPT_TRIANGLELIST, 0, 0, b.n, 0, b.tri)?;
                    self.pass_calls.set(self.pass_calls.get() + 1);
                }
                Ok(())
            })();
            let end = d.EndScene();
            pass?;
            end?;
            d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
            d.SetRenderTarget(0, &old_color)?;
            d.SetViewport(&old_viewport)?;
            d.BeginScene()?;
            compositing = true;
            let pass = (|| -> Result<()> {
                #[repr(C)]
                struct Quad {
                    p: [f32; 3],
                    uv: [f32; 2],
                }
                let sx = 1. / size.0 as f32;
                let sy = 1. / size.1 as f32;
                // D3D9 rasterization samples at integer pixel centres. The
                // half-texel correction maps those to source texel centres.
                let quad = [
                    Quad {
                        p: [-1. - sx, -1. + sy, 0.],
                        uv: [0., 1.],
                    },
                    Quad {
                        p: [-1. - sx, 1. + sy, 0.],
                        uv: [0., 0.],
                    },
                    Quad {
                        p: [1. - sx, -1. + sy, 0.],
                        uv: [1., 1.],
                    },
                    Quad {
                        p: [1. - sx, 1. + sy, 0.],
                        uv: [1., 0.],
                    },
                ];
                d.SetFVF(D3DFVF_XYZ | D3DFVF_TEX1)?;
                d.SetVertexShader(&self.post_vertex_shader)?;
                d.SetPixelShader(composite_shader)?;
                d.SetRenderState(D3DRS_ZENABLE, 0)?;
                d.SetRenderState(D3DRS_ZWRITEENABLE, 0)?;
                d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
                d.SetRenderState(D3DRS_FOGENABLE, 0)?;
                for key in [D3DSAMP_ADDRESSU, D3DSAMP_ADDRESSV] {
                    d.SetSamplerState(0, key, D3DTADDRESS_CLAMP.0 as u32)?;
                    d.SetSamplerState(1, key, D3DTADDRESS_CLAMP.0 as u32)?;
                }
                for key in [D3DSAMP_MINFILTER, D3DSAMP_MAGFILTER] {
                    d.SetSamplerState(0, key, D3DTEXF_LINEAR.0 as u32)?;
                    d.SetSamplerState(1, key, D3DTEXF_POINT.0 as u32)?;
                }
                d.SetSamplerState(0, D3DSAMP_MIPFILTER, D3DTEXF_NONE.0 as u32)?;
                d.SetSamplerState(1, D3DSAMP_MIPFILTER, D3DTEXF_NONE.0 as u32)?;
                d.SetTexture(0, &targets.color)?;
                d.SetTexture(1, &targets.depth)?;
                let constants = [
                    [sx, sy, lens.focus_distance, lens.dof_strength],
                    [(size.1 as f32 * 0.022).clamp(4., 48.), 0., 0., 0.],
                ];
                d.SetPixelShaderConstantF(0, constants.as_ptr().cast(), 2)?;
                d.DrawPrimitiveUP(
                    D3DPT_TRIANGLESTRIP,
                    2,
                    quad.as_ptr().cast(),
                    std::mem::size_of::<Quad>() as u32,
                )?;
                self.pass_calls.set(self.pass_calls.get() + 1);
                Ok(())
            })();
            let end = d.EndScene();
            pass?;
            end?;
            Ok(())
        })();
        // Always restore original surfaces and neutral fixed-function state.
        // No changes to the main z-buffer, camera, environment, or reflection targets.
        d.SetTexture(0, None::<&IDirect3DBaseTexture9>)?;
        d.SetTexture(1, None::<&IDirect3DBaseTexture9>)?;
        d.SetVertexShader(None::<&IDirect3DVertexShader9>)?;
        d.SetPixelShader(None::<&IDirect3DPixelShader9>)?;
        d.SetDepthStencilSurface(None::<&IDirect3DSurface9>)?;
        d.SetRenderTarget(0, &old_color)?;
        d.SetDepthStencilSurface(&old_depth)?;
        d.SetViewport(&old_viewport)?;
        d.SetRenderState(D3DRS_ZENABLE, 1)?;
        d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
        d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
        d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
        if result.is_err() && compositing {
            // An optional-pass failure after partial composition must restore
            // the sharp colour frame, not export a partially rendered image.
            d.StretchRect(
                &targets.color_surface,
                null(),
                &old_color,
                null(),
                D3DTEXF_NONE,
            )?;
        }
        self.dof_active.set(result.is_ok());
        Ok(())
    }
    unsafe fn draw_flare(&self) -> Result<()> {
        self.flare_visible.set(false);
        if !self.preview_effects || !self.flares_enabled {
            return Ok(());
        }
        let Some(texture) = &self.flare_texture else {
            return Ok(());
        };
        let at = self.atmosphere;
        let Some((ray, strength)) = crate::sky_luminary::sun_direction(
            self.environment.minute,
            at.sky_a,
            at.sky_b,
            at.blend,
        ) else {
            return Ok(());
        };
        let dir = mul(ray, -1.);
        if dir[1] <= 0. {
            return Ok(());
        }
        let eye = self.camera.position();
        let Some(sp) = self.project_point(add(eye, mul(dir, 100.))) else {
            return Ok(());
        };
        let w = self.width as f32;
        let h = self.height as f32;
        if sp[0] < 0. || sp[1] < 0. || sp[0] > w || sp[1] > h {
            return Ok(());
        }
        let visible = if let Some((o, d, v)) = self
            .flare_occlusion
            .get()
            .filter(|(o, d, _)| dot(sub(eye, *o), sub(eye, *o)) < 0.09 && dot(dir, *d) > 0.99999)
        {
            let _ = (o, d);
            v
        } else {
            let terrain_visible = self.trace(eye, dir).is_none();
            let intersects = |b: Bounds| {
                let mut lo = 0.1f32;
                let mut hi = 2000f32;
                for i in 0..3 {
                    let min = b.center[i] - b.extent[i];
                    let max = b.center[i] + b.extent[i];
                    if dir[i].abs() < 0.00001 {
                        if eye[i] < min || eye[i] > max {
                            return false;
                        }
                    } else {
                        let a = (min - eye[i]) / dir[i];
                        let c = (max - eye[i]) / dir[i];
                        lo = lo.max(a.min(c));
                        hi = hi.min(a.max(c));
                        if hi < lo {
                            return false;
                        }
                    }
                }
                hi >= lo
            };
            let blocked = self
                .props
                .iter()
                .any(|g| g.instances.iter().any(|i| intersects(i.bounds)))
                || self
                    .actors
                    .iter()
                    .filter(|a| a.visible(self.time))
                    .any(|a| {
                        intersects(
                            Bounds::new(a.model.mesh.min, a.model.mesh.max).transform(a.matrix()),
                        )
                    });
            let v = terrain_visible && !blocked;
            self.flare_occlusion.set(Some((eye, dir, v)));
            v
        };
        if !visible {
            return Ok(());
        }
        let cx = w * 0.5;
        let cy = h * 0.5;
        let edge = |x: f32| (1. - ((x.abs() - 0.6).max(0.)) * 2.5).clamp(0., 1.);
        let gain = strength * edge((sp[0] - cx) / cx) * edge((sp[1] - cy) / cy);
        if gain < 0.01 {
            return Ok(());
        }
        #[repr(C)]
        struct SV {
            p: [f32; 4],
            color: u32,
            uv: [f32; 2],
        }
        let positions = [0., 0.1, 0.2, 0.3, 0.5, 0.7, 0.8, 1.];
        let sizes = [200., 100., 100., 100., 100., 100., 150., 200.];
        let c = ((gain * 255.).round() as u32) << 24 | 0xffffff;
        let mut verts = Vec::with_capacity(48);
        for (i, t) in positions.into_iter().enumerate() {
            let x = sp[0] + t * 2. * (cx - sp[0]);
            let y = sp[1] + t * 2. * (cy - sp[1]);
            let hs = sizes[i] * w * 0.00125;
            let u0 = i as f32 / 8. + 0.5 / 1024.;
            let u1 = (i + 1) as f32 / 8. - 0.5 / 1024.;
            let v0 = 0.5 / 128.;
            let v1 = 1. - v0;
            let points = [
                ([x - hs, y - hs], [u0, v0]),
                ([x + hs, y - hs], [u1, v0]),
                ([x + hs, y + hs], [u1, v1]),
                ([x - hs, y + hs], [u0, v1]),
            ];
            for j in [0, 1, 2, 0, 2, 3] {
                let (p, uv) = points[j];
                verts.push(SV {
                    p: [p[0], p[1], 0.01, 1.],
                    color: c,
                    uv,
                });
            }
        }
        let d = &self.device;
        d.SetRenderState(D3DRS_ZENABLE, 0)?;
        d.SetRenderState(D3DRS_ZWRITEENABLE, 0)?;
        d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
        d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
        d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_ONE.0 as u32)?;
        d.SetRenderState(D3DRS_FOGENABLE, 0)?;
        d.SetRenderState(D3DRS_LIGHTING, 0)?;
        d.SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE | D3DFVF_TEX1)?;
        d.SetTexture(0, texture)?;
        d.SetSamplerState(0, D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP.0 as u32)?;
        d.SetSamplerState(0, D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_TEXCOORDINDEX, 0)?;
        d.SetTextureStageState(0, D3DTSS_TEXTURETRANSFORMFLAGS, 0)?;
        d.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_MODULATE.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE)?;
        d.SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_MODULATE.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAARG2, D3DTA_DIFFUSE)?;
        for stage in 1..=4 {
            d.SetTextureStageState(stage, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
            d.SetTextureStageState(stage, D3DTSS_ALPHAOP, D3DTOP_DISABLE.0 as u32)?;
        }
        d.DrawPrimitiveUP(
            D3DPT_TRIANGLELIST,
            (verts.len() / 3) as u32,
            verts.as_ptr().cast(),
            std::mem::size_of::<SV>() as u32,
        )?;
        self.pass_calls.set(self.pass_calls.get() + 1);
        self.flare_visible.set(true);
        d.SetRenderState(D3DRS_ZENABLE, 1)?;
        d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
        d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
        Ok(())
    }
    unsafe fn draw_rain(&self) -> Result<()> {
        if self.atmosphere.rain <= 0. {
            return Ok(());
        }
        let Some((rain, texture)) = &self.rain else {
            return Ok(());
        };
        let eye = self.camera.position();
        let (right, _, forward) = self.camera.basis();
        let v = rain.vertices(eye, right, forward, self.time, self.atmosphere.rain);
        if v.is_empty() {
            return Ok(());
        }
        let d = &self.device;
        d.SetTransform(
            D3DTRANSFORMSTATETYPE(256),
            &mat([
                [1., 0., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.],
                [0., 0., 0., 1.],
            ]),
        )?;
        d.SetRenderState(D3DRS_ZENABLE, 1)?;
        d.SetRenderState(D3DRS_ZWRITEENABLE, 0)?;
        d.SetRenderState(D3DRS_LIGHTING, 0)?;
        d.SetRenderState(D3DRS_FOGENABLE, 0)?;
        d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
        d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
        d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
        d.SetFVF(D3DFVF_XYZ | D3DFVF_DIFFUSE | D3DFVF_TEX1)?;
        d.SetTexture(0, texture)?;
        d.SetSamplerState(0, D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP.0 as u32)?;
        d.SetSamplerState(0, D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP.0 as u32)?;
        d.SetSamplerState(0, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32)?;
        d.SetSamplerState(0, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_TEXCOORDINDEX, 0)?;
        d.SetTextureStageState(0, D3DTSS_TEXTURETRANSFORMFLAGS, 0)?;
        d.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_MODULATE.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE)?;
        d.SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_MODULATE.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAARG2, D3DTA_DIFFUSE)?;
        for i in 1..=3 {
            d.SetTextureStageState(i, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
            d.SetTextureStageState(i, D3DTSS_ALPHAOP, D3DTOP_DISABLE.0 as u32)?;
        }
        d.DrawPrimitiveUP(
            D3DPT_TRIANGLELIST,
            (v.len() / 3) as u32,
            v.as_ptr().cast(),
            std::mem::size_of::<crate::weather::RainVertex>() as u32,
        )?;
        self.pass_calls.set(self.pass_calls.get() + 1);
        d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
        Ok(())
    }
    unsafe fn draw_effects(&self, view: &Matrix4x4) -> Result<()> {
        if self.effects.is_empty() {
            return Ok(());
        }
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct PVertex {
            p: [f32; 3],
            color: u32,
            uv: [f32; 2],
        }
        let d = &self.device;
        let identity = mat([
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.],
            [0., 0., 0., 1.],
        ]);
        let right = [view.M11, view.M21, view.M31];
        let up = [view.M12, view.M22, view.M32];
        d.SetTransform(D3DTRANSFORMSTATETYPE(256), &identity)?;
        d.SetRenderState(D3DRS_ZENABLE, 1)?;
        d.SetRenderState(D3DRS_ZWRITEENABLE, 0)?;
        d.SetRenderState(D3DRS_LIGHTING, 0)?;
        d.SetRenderState(D3DRS_FOGENABLE, 0)?;
        d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
        d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_TEXCOORDINDEX, 0)?;
        d.SetTextureStageState(0, D3DTSS_TEXTURETRANSFORMFLAGS, 0)?;
        d.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_MODULATE.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE)?;
        d.SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_MODULATE.0 as u32)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE)?;
        d.SetTextureStageState(0, D3DTSS_ALPHAARG2, D3DTA_DIFFUSE)?;
        for st in 1..3 {
            d.SetTextureStageState(st, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
            d.SetTextureStageState(st, D3DTSS_ALPHAOP, D3DTOP_DISABLE.0 as u32)?;
        }
        d.SetFVF(D3DFVF_XYZ | D3DFVF_DIFFUSE | D3DFVF_TEX1)?;
        for e in self
            .effects
            .iter()
            .filter(|e| self.time >= e.start && self.time <= e.end)
        {
            let mut batches = std::collections::BTreeMap::<(usize, usize), Vec<PVertex>>::new();
            for s in e.effect.sample(self.time - e.start, e.id as u64 + 1) {
                let Some(em) = e.effect.emitters.get(s.emitter) else {
                    continue;
                };
                let scale = e.transform.scale;
                let origin = add(
                    e.transform.position,
                    mul(
                        rotate_vector(s.position, actor_rotation(&e.transform)),
                        scale,
                    ),
                );
                let (r, u) = if em.horizontal {
                    ([1., 0., 0.], [0., 0., 1.])
                } else {
                    (right, up)
                };
                let (sn, cs) = s.rotation.sin_cos();
                let r0 = add(mul(r, cs), mul(u, sn));
                let u0 = add(mul(r, -sn), mul(u, cs));
                let r0 = mul(r0, s.size[0] * scale * 0.5);
                let u0 = mul(u0, s.size[1] * scale * 0.5);
                let [a, b, c, f] = s.uv;
                let vertices = [
                    PVertex {
                        p: sub(sub(origin, r0), u0),
                        color: s.rgba,
                        uv: [a, f],
                    },
                    PVertex {
                        p: add(sub(origin, r0), u0),
                        color: s.rgba,
                        uv: [a, b],
                    },
                    PVertex {
                        p: add(add(origin, r0), u0),
                        color: s.rgba,
                        uv: [c, b],
                    },
                    PVertex {
                        p: sub(add(origin, r0), u0),
                        color: s.rgba,
                        uv: [c, f],
                    },
                ];
                let v = batches.entry((s.emitter, s.frame)).or_default();
                for k in [0, 1, 2, 0, 2, 3] {
                    v.push(vertices[k]);
                }
            }
            for ((i, j), v) in batches {
                let Some(Some(t)) = e.textures.get(i).and_then(|v| v.get(j)) else {
                    continue;
                };
                d.SetTexture(0, t)?;
                d.SetRenderState(
                    D3DRS_DESTBLEND,
                    if e.effect.emitters[i].additive {
                        D3DBLEND_ONE.0 as u32
                    } else {
                        D3DBLEND_INVSRCALPHA.0 as u32
                    },
                )?;
                d.DrawPrimitiveUP(
                    D3DPT_TRIANGLELIST,
                    (v.len() / 3) as u32,
                    v.as_ptr().cast(),
                    std::mem::size_of::<PVertex>() as u32,
                )?;
                self.pass_calls.set(self.pass_calls.get() + 1);
            }
        }
        d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
        d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
        Ok(())
    }
    unsafe fn draw_pass(
        &self,
        view: &Matrix4x4,
        clip: Option<f32>,
        use_reflection: bool,
    ) -> Result<()> {
        let d = &self.device;
        d.Clear(
            0,
            null(),
            (D3DCLEAR_TARGET | D3DCLEAR_ZBUFFER) as u32,
            self.background,
            1.,
            0,
        )?;
        d.BeginScene()?;
        let result = (|| -> Result<()> {
            d.SetVertexShader(None::<&IDirect3DVertexShader9>)?;
            d.SetPixelShader(None::<&IDirect3DPixelShader9>)?;
            d.SetRenderState(D3DRS_ZENABLE, 1)?;
            d.SetRenderState(D3DRS_LIGHTING, 0)?;
            d.SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)?;
            d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
            d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
            d.SetRenderState(D3DRS_ALPHAFUNC, D3DCMP_GREATEREQUAL.0 as u32)?;
            d.SetRenderState(D3DRS_ALPHAREF, 128)?;
            d.SetTransform(
                D3DTRANSFORMSTATETYPE(256),
                &mat([
                    [1., 0., 0., 0.],
                    [0., 1., 0., 0.],
                    [0., 0., 1., 0.],
                    [0., 0., 0., 1.],
                ]),
            )?;
            d.SetTransform(D3DTS_VIEW, view)?;
            if let Some(y) = clip {
                let plane = [0., 1., 0., -y];
                d.SetClipPlane(0, plane.as_ptr())?;
                d.SetRenderState(D3DRS_CLIPPLANEENABLE, 1)?;
            } else {
                d.SetRenderState(D3DRS_CLIPPLANEENABLE, 0)?;
            }
            d.SetTransform(
                D3DTS_PROJECTION,
                &self
                    .camera
                    .projection(self.width as f32 / self.height.max(1) as f32),
            )?;
            d.SetFVF(FVF)?;
            // Native Horizon1a geometry with its own SKY_1/SKY_2 textures (daytime Sky00).
            if self.sky_active {
                let mut eye = self.camera.position();
                if let Some(y) = clip {
                    eye[1] = 2. * y - eye[1];
                }
                d.SetRenderState(D3DRS_CLIPPLANEENABLE, 0)?;
                d.SetRenderState(D3DRS_ZENABLE, 0)?;
                d.SetRenderState(D3DRS_ZWRITEENABLE, 0)?;
                d.SetRenderState(D3DRS_FOGENABLE, 0)?;
                d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
                d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                d.SetTransform(
                    D3DTRANSFORMSTATETYPE(256),
                    &mat([
                        [1., 0., 0., 0.],
                        [0., 1., 0., 0.],
                        [0., 0., 1., 0.],
                        [eye[0], eye[1], eye[2], 1.],
                    ]),
                )?;
                d.SetTextureStageState(0, D3DTSS_TEXCOORDINDEX, 0)?;
                d.SetTextureStageState(0, D3DTSS_TEXTURETRANSFORMFLAGS, 0)?;
                d.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_SELECTARG1.0 as u32)?;
                d.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE)?;
                d.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32)?;
                d.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE)?;
                d.SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
                d.SetTextureStageState(1, D3DTSS_ALPHAOP, D3DTOP_DISABLE.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_ADDRESSU, D3DTADDRESS_WRAP.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32)?;
                d.SetSamplerState(0, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
                let at = self.atmosphere;
                let sky_blend = self.skies.len() == 10 && at.sky_a != at.sky_b && at.blend > 0.;
                if sky_blend {
                    let mix = (at.blend * 255.).round() as u32;
                    d.SetRenderState(D3DRS_TEXTUREFACTOR, mix * 0x01010101)?;
                    d.SetTextureStageState(1, D3DTSS_TEXCOORDINDEX, 0)?;
                    d.SetTextureStageState(1, D3DTSS_TEXTURETRANSFORMFLAGS, 0)?;
                    d.SetSamplerState(1, D3DSAMP_ADDRESSU, D3DTADDRESS_WRAP.0 as u32)?;
                    d.SetSamplerState(1, D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP.0 as u32)?;
                    d.SetSamplerState(1, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32)?;
                    d.SetSamplerState(1, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
                    d.SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_LERP.0 as u32)?;
                    d.SetTextureStageState(1, D3DTSS_COLORARG0, D3DTA_TFACTOR)?;
                    d.SetTextureStageState(1, D3DTSS_COLORARG1, D3DTA_TEXTURE)?;
                    d.SetTextureStageState(1, D3DTSS_COLORARG2, D3DTA_CURRENT)?;
                    d.SetTextureStageState(1, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32)?;
                    d.SetTextureStageState(1, D3DTSS_ALPHAARG1, D3DTA_CURRENT)?;
                }
                d.SetTextureStageState(2, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
                d.SetTextureStageState(2, D3DTSS_ALPHAOP, D3DTOP_DISABLE.0 as u32)?;
                for b in &self.sky {
                    let cap = usize::from(b.sky_cap);
                    if let Some(a) = self.skies.get(at.sky_a as usize) {
                        d.SetTexture(0, &a[cap])?;
                        if sky_blend {
                            d.SetTexture(1, &self.skies[at.sky_b as usize][cap])?;
                        }
                    } else {
                        d.SetTexture(0, &b.base)?;
                    }

                    d.SetStreamSource(0, &b.vb, 0, std::mem::size_of::<Vertex>() as u32)?;
                    d.SetIndices(&b.ib)?;
                    d.DrawIndexedPrimitive(D3DPT_TRIANGLELIST, 0, 0, b.n, 0, b.tri)?;
                    self.pass_calls.set(self.pass_calls.get() + 1);
                }
                if let Some(sun) = &self.sun_texture {
                    d.SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
                    d.SetTextureStageState(1, D3DTSS_ALPHAOP, D3DTOP_DISABLE.0 as u32)?;
                    d.SetTexture(0, sun)?;
                    d.SetSamplerState(0, D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP.0 as u32)?;
                    d.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
                    d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_ONE.0 as u32)?;
                    d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_ONE.0 as u32)?;
                    for b in &self.sun_batches {
                        d.SetStreamSource(0, &b.vb, 0, std::mem::size_of::<Vertex>() as u32)?;
                        d.SetIndices(&b.ib)?;
                        d.DrawIndexedPrimitive(D3DPT_TRIANGLELIST, 0, 0, b.n, 0, b.tri)?;
                        self.pass_calls.set(self.pass_calls.get() + 1);
                    }
                    d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                    d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
                    d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
                }
                d.SetRenderState(D3DRS_ZENABLE, 1)?;
                d.SetRenderState(D3DRS_ZWRITEENABLE, 1)?;
                if clip.is_some() {
                    d.SetRenderState(D3DRS_CLIPPLANEENABLE, 1)?;
                }
            }
            // Documented day Sky00 fog, distance units are metres (original engine centimetres).
            d.SetRenderState(
                D3DRS_FOGENABLE,
                u32::from(self.sky_active && self.atmosphere.fog_enabled),
            )?;
            d.SetRenderState(
                D3DRS_FOGCOLOR,
                crate::environment::rgb_argb(self.atmosphere.fog_rgb),
            )?;
            d.SetRenderState(D3DRS_FOGTABLEMODE, D3DFOG_LINEAR.0 as u32)?;
            d.SetRenderState(D3DRS_FOGSTART, self.atmosphere.fog_start.to_bits())?;
            d.SetRenderState(D3DRS_FOGEND, self.atmosphere.fog_end.to_bits())?;
            for stage in 0..3 {
                d.SetSamplerState(stage, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32)?;
                d.SetSamplerState(stage, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
                d.SetSamplerState(stage, D3DSAMP_MIPFILTER, D3DTEXF_LINEAR.0 as u32)?;
                let mode = if stage == 1 {
                    D3DTADDRESS_WRAP
                } else {
                    D3DTADDRESS_CLAMP
                };
                d.SetSamplerState(stage, D3DSAMP_ADDRESSU, mode.0 as u32)?;
                d.SetSamplerState(stage, D3DSAMP_ADDRESSV, mode.0 as u32)?;
                d.SetTextureStageState(stage, D3DTSS_TEXCOORDINDEX, [1, 0, 2][stage as usize])?;
            }
            // Day mode follows the documented DX8RENDER formula: base * (lightmap + vertex color).
            d.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE)?;
            d.SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)?;
            d.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32)?;
            d.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_DIFFUSE)?;
            d.SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_MODULATE.0 as u32)?;
            d.SetTextureStageState(1, D3DTSS_COLORARG1, D3DTA_TEXTURE)?;
            d.SetTextureStageState(1, D3DTSS_COLORARG2, D3DTA_CURRENT)?;
            d.SetTextureStageState(1, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32)?;
            d.SetTextureStageState(2, D3DTSS_COLORARG1, D3DTA_CURRENT)?;
            d.SetTextureStageState(2, D3DTSS_ALPHAARG1, D3DTA_TEXTURE)?;
            d.SetTextureStageState(3, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
            let identity = mat([
                [1., 0., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.],
                [0., 0., 0., 1.],
            ]);
            let eye = self.camera.position();
            let frustum = Frustum::new(
                *view,
                self.camera
                    .projection(self.width as f32 / self.height.max(1) as f32),
            );
            let effect_time = if self.preview_effects { self.time } else { 0. };
            let mut lights = if self.preview_effects {
                self.native_lights.clone()
            } else {
                Vec::new()
            };
            // Exact fire light from the native car burning effect string (game.dll t_car).
            for e in self
                .effects
                .iter()
                .filter(|e| self.preview_effects && self.time >= e.start && self.time <= e.end)
            {
                if std::path::Path::new(&e.effect.relative)
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("OIL_FIRE4"))
                {
                    lights.push((
                        e.transform.position,
                        crate::world::NativeLight {
                            rgb: [50. / 255., 30. / 255., 10. / 255.],
                            radius: 3.,
                            dynamic: true,
                        },
                    ));
                }
            }
            let frustum_ref = &frustum;
            let at = self.atmosphere;
            let fallback = Sample {
                ambient: at.day,
                direct: [0.; 3],
                direction: unit([1., -1., 1.]),
            }
            .contrast(0.2);
            let compose = |p: Option<lightgrid::LightPair>| {
                p.map(|v| v.blend(at.day, at.night)).unwrap_or(fallback)
            };
            let iter = self
                .batches
                .iter()
                .filter(|b| {
                    frustum.visible(b.bounds, clip)
                        && !(b.water && (clip.is_some() || !self.show_water))
                })
                .map(|b| (b, identity, None))
                .chain(
                    self.detail_batches
                        .iter()
                        .filter(|b| self.show_details && frustum.visible(b.bounds, clip))
                        .map(|b| (b, identity, None)),
                )
                .chain(self.props.iter().flat_map(|g| {
                    g.instances
                        .iter()
                        .filter(move |i| {
                            let d = sub(i.position, eye);
                            let range = (120. + i.radius * 20.).min(600.);
                            dot(d, d) < range * range && frustum_ref.visible(i.bounds, clip)
                        })
                        .flat_map(|i| {
                            g.batches
                                .iter()
                                .map(move |b| (b, i.matrix, Some(compose(i.light))))
                        })
                }))
                .chain(
                    self.actors
                        .iter()
                        .filter(|a| a.visible(self.time))
                        .flat_map(|a| {
                            a.batches.iter().filter(|b| b.tri > 0).map(move |b| {
                                (
                                    b,
                                    a.matrix(),
                                    Some(compose(lightgrid::sample_world_pair(
                                        &self.grids,
                                        a.center(),
                                    ))),
                                )
                            })
                        }),
                );
            let surface_mode = |b: &GpuBatch| {
                if b.water {
                    6usize
                } else {
                    match b.fx.surface {
                        Surface::Env if b.secondary.is_some() => 1,
                        Surface::Glass if b.secondary.is_some() => 2,
                        Surface::AlphaGlow => 3,
                        Surface::Glow => 4,
                        Surface::HighTiled if b.secondary.is_some() => 5,
                        Surface::Bump if b.secondary.is_some() => 7,
                        Surface::Landswell => 8,
                        _ => 0,
                    }
                }
            };
            let mut draw_list: Vec<_> = iter.collect();
            d.SetTexture(5, &self.native_water_bump)?;
            d.SetSamplerState(5, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32)?;
            d.SetSamplerState(5, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
            d.SetSamplerState(5, D3DSAMP_MIPFILTER, D3DTEXF_NONE.0 as u32)?;
            d.SetSamplerState(5, D3DSAMP_ADDRESSU, D3DTADDRESS_WRAP.0 as u32)?;
            d.SetSamplerState(5, D3DSAMP_ADDRESSV, D3DTADDRESS_WRAP.0 as u32)?;
            let phase = |b: &GpuBatch| {
                if b.water {
                    2
                } else if b.blend && b.layer > 0 {
                    1
                } else if b.blend {
                    3
                } else {
                    0
                }
            };
            draw_list.sort_by(|(a, am, _), (b, bm, _)| {
                let pa = phase(a);
                let pb = phase(b);
                pa.cmp(&pb).then_with(|| {
                    if pa == 1 {
                        a.layer.cmp(&b.layer)
                    } else if pa == 3 {
                        let da = sub(matrix_point(a.bounds.center, *am), eye);
                        let db = sub(matrix_point(b.bounds.center, *bm), eye);
                        dot(db, db).total_cmp(&dot(da, da))
                    } else if pa == 0 {
                        surface_mode(a).cmp(&surface_mode(b))
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
            });
            let mut surface_active = false;
            let mut last_world: Option<Matrix4x4> = None;
            let mut last_mode = None;
            let mut last_detail = None;
            let mut last_shadow_receive = None;
            let mut last_lighting: Option<(Option<Sample>, bool)> = None;
            for &(b, world_matrix, light) in &draw_list {
                if clip.is_some() && b.water {
                    continue;
                }
                let light = light.filter(|_| self.use_game_light && !b.ignore_light);
                // Original shader pipeline uses the actual texture/layer/lightmap values before
                // clamping. The previous fixed-function path clamped light prematurely and
                // ignored OVERBRIGHT, named blend modes and emissive/environment materials.
                {
                    if !surface_active {
                        d.SetVertexShader(&self.surface_vertex_shader)?;
                        d.SetRenderState(D3DRS_CLIPPLANEENABLE, 0)?;
                        d.SetRenderState(D3DRS_FOGENABLE, 0)?;
                        let projection = self
                            .camera
                            .projection(self.width as f32 / self.height.max(1) as f32);
                        d.SetVertexShaderConstantF(4, (view as *const Matrix4x4).cast(), 4)?;
                        d.SetVertexShaderConstantF(8, (&projection as *const Matrix4x4).cast(), 4)?;
                        let fog = [
                            [
                                at.fog_rgb[0],
                                at.fog_rgb[1],
                                at.fog_rgb[2],
                                if self.sky_active && at.fog_enabled {
                                    1.
                                } else {
                                    0.
                                },
                            ],
                            [
                                at.fog_start,
                                at.fog_end,
                                clip.unwrap_or(0.),
                                if clip.is_some() { 1. } else { 0. },
                            ],
                        ];
                        d.SetPixelShaderConstantF(5, fog.as_ptr().cast(), 2)?;
                        d.SetPixelShaderConstantF(29, [0., 0., 0., 0.].as_ptr(), 1)?;

                        d.SetPixelShaderConstantF(
                            16,
                            (&self.shadow_matrix as *const Matrix4x4).cast(),
                            4,
                        )?;
                        d.SetSamplerState(4, D3DSAMP_MINFILTER, D3DTEXF_POINT.0 as u32)?;
                        d.SetSamplerState(4, D3DSAMP_MAGFILTER, D3DTEXF_POINT.0 as u32)?;
                        d.SetSamplerState(4, D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP.0 as u32)?;
                        d.SetSamplerState(4, D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP.0 as u32)?;
                        if let Some(s) = self.shadow_target.as_ref().filter(|_| self.shadow_active)
                        {
                            d.SetTexture(4, &s.texture)?;
                        } else {
                            d.SetTexture(4, None::<&IDirect3DBaseTexture9>)?;
                        }

                        for stage in 0..4 {
                            d.SetTextureStageState(
                                stage,
                                D3DTSS_TEXCOORDINDEX,
                                if stage == 3 {
                                    D3DTSS_TCI_CAMERASPACEREFLECTIONVECTOR
                                } else {
                                    stage
                                },
                            )?;
                            d.SetTextureStageState(stage, D3DTSS_TEXTURETRANSFORMFLAGS, 0)?;
                            d.SetSamplerState(stage, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32)?;
                            d.SetSamplerState(stage, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
                            d.SetSamplerState(stage, D3DSAMP_MIPFILTER, D3DTEXF_LINEAR.0 as u32)?;
                            let address = if stage == 1 || stage == 2 {
                                D3DTADDRESS_CLAMP
                            } else {
                                D3DTADDRESS_WRAP
                            };
                            d.SetSamplerState(stage, D3DSAMP_ADDRESSU, address.0 as u32)?;
                            d.SetSamplerState(stage, D3DSAMP_ADDRESSV, address.0 as u32)?;
                        }
                        surface_active = true;
                    }
                    let filter = if b.filtered {
                        D3DTEXF_LINEAR
                    } else {
                        D3DTEXF_POINT
                    };
                    d.SetSamplerState(0, D3DSAMP_MINFILTER, filter.0 as u32)?;
                    d.SetSamplerState(0, D3DSAMP_MAGFILTER, filter.0 as u32)?;
                    d.SetSamplerState(
                        0,
                        D3DSAMP_ADDRESSU,
                        if b.fx.wrap[0] {
                            D3DTADDRESS_WRAP.0
                        } else {
                            D3DTADDRESS_CLAMP.0
                        } as u32,
                    )?;
                    d.SetSamplerState(
                        0,
                        D3DSAMP_ADDRESSV,
                        if b.fx.wrap[1] {
                            D3DTADDRESS_WRAP.0
                        } else {
                            D3DTADDRESS_CLAMP.0
                        } as u32,
                    )?;
                    d.SetRenderState(D3DRS_ALPHATESTENABLE, u32::from(b.alpha))?;
                    // Transmitted water layers are not yet reconstructed. Do not expose overlapping
                    // coarse underwater LV2 polygons: keep the original opaque reflection preview
                    // while retaining native wave/material/tint equations on the GPU.
                    d.SetRenderState(D3DRS_ALPHABLENDENABLE, u32::from(b.blend && !b.water))?;
                    d.SetRenderState(D3DRS_ZWRITEENABLE, u32::from(!b.blend || b.water))?;
                    let (src, dst) = match b.fx.blend {
                        Blend::Multiply => (D3DBLEND_DESTCOLOR, D3DBLEND_ZERO),
                        Blend::Add => (D3DBLEND_SRCALPHA, D3DBLEND_ONE),
                        _ => (D3DBLEND_SRCALPHA, D3DBLEND_INVSRCALPHA),
                    };
                    d.SetRenderState(D3DRS_SRCBLEND, src.0 as u32)?;
                    d.SetRenderState(D3DRS_DESTBLEND, dst.0 as u32)?;
                    d.SetTexture(0, &b.base)?;
                    d.SetTexture(1, &b.light)?;
                    d.SetTexture(2, b.mask.as_ref().unwrap_or(&b.light))?;
                    let reflection = b.water
                        && use_reflection
                        && b.water_plane
                            .zip(self.reflection_plane)
                            .is_some_and(|(a, z)| (a - z).abs() < 0.05);
                    let detail = if reflection {
                        &self.reflection.as_ref().unwrap().texture
                    } else {
                        b.secondary.as_ref().unwrap_or(&b.base)
                    };
                    let uv_address = if b.water {
                        D3DTADDRESS_CLAMP
                    } else {
                        D3DTADDRESS_WRAP
                    };
                    d.SetSamplerState(3, D3DSAMP_ADDRESSU, uv_address.0 as u32)?;
                    d.SetSamplerState(3, D3DSAMP_ADDRESSV, uv_address.0 as u32)?;
                    d.SetTexture(3, detail)?;
                    let variant = surface_mode(b);
                    if last_mode != Some(variant) {
                        d.SetPixelShader(&self.surface_shaders[variant])?;
                        last_mode = Some(variant);
                    }
                    let mode = variant as f32;
                    let alpha = if b.mask.is_some() {
                        3.
                    } else if b.vertex_alpha {
                        2.
                    } else if b.alpha || b.blend {
                        1.
                    } else {
                        0.
                    };
                    let unlit = b.ignore_light || (!b.timed_color && !b.has_lm && light.is_none());
                    // Night intensity is the luminance of the original NightModulate color.
                    let night =
                        (at.night[0] * 0.3 + at.night[1] * 0.6 + at.night[2] * 0.1).clamp(0., 1.);
                    let day = (at.day[0] * 0.3 + at.day[1] * 0.6 + at.day[2] * 0.1).clamp(0., 1.);
                    let consts = [
                        [
                            at.day[0],
                            at.day[1],
                            at.day[2],
                            if b.has_lm && !unlit { 1. } else { 0. },
                        ],
                        [
                            if unlit { 1. } else { 0. },
                            alpha,
                            if b.fx.high_contrast { 1. } else { 0. },
                            b.fx.alpha_power,
                        ],
                        [
                            mode,
                            if b.fx.blend == Blend::Multiply {
                                1.
                            } else {
                                0.
                            },
                            night,
                            b.fx.reflection,
                        ],
                        [
                            b.fx.glow_rgb[0],
                            b.fx.glow_rgb[1],
                            b.fx.glow_rgb[2],
                            day * b.fx.glow_day + night * b.fx.glow_night,
                        ],
                        [
                            effect_time * b.fx.uv_scroll[0],
                            effect_time * b.fx.uv_scroll[1],
                            b.fx.secondary_scale[0],
                            b.fx.secondary_scale[1],
                        ],
                    ];
                    if last_world != Some(world_matrix) {
                        d.SetVertexShaderConstantF(
                            0,
                            (&world_matrix as *const Matrix4x4).cast(),
                            4,
                        )?;
                        last_world = Some(world_matrix);
                    }
                    if last_lighting != Some((light, b.sunflower)) {
                        let lighting = light.unwrap_or(Sample {
                            ambient: [0.; 3],
                            direct: [0.; 3],
                            direction: [0., -1., 0.],
                        });
                        let lc = [
                            [
                                lighting.ambient[0],
                                lighting.ambient[1],
                                lighting.ambient[2],
                                if light.is_some() { 1. } else { 0. },
                            ],
                            [
                                lighting.direct[0],
                                lighting.direct[1],
                                lighting.direct[2],
                                0.,
                            ],
                            [
                                lighting.direction[0],
                                lighting.direction[1],
                                lighting.direction[2],
                                if b.sunflower { 1. } else { 0. },
                            ],
                        ];
                        d.SetVertexShaderConstantF(12, lc.as_ptr().cast(), 3)?;
                        last_lighting = Some((light, b.sunflower));
                    }
                    if last_detail != Some(b.detail) {
                        let t = effect_time;
                        let k = ((t * 0.1).sin().abs() + (t * 0.05555556).sin() + (t * 0.2).sin())
                            .mul_add(2., 0.)
                            .clamp(0., 1.)
                            * 0.015;
                        let wind = [effect_time * 10., k, if b.detail { 1. } else { 0. }, 0.];
                        d.SetVertexShaderConstantF(15, wind.as_ptr(), 1)?;
                        last_detail = Some(b.detail);
                    }
                    let receive = self.shadow_active
                        && b.timed_color
                        && !b.detail
                        && !b.water
                        && !b.ignore_light;
                    if last_shadow_receive != Some(receive) {
                        let c = [
                            if receive { 1. } else { 0. },
                            1. / Self::SHADOW_SIZE as f32,
                            0.0007,
                            self.shadow_strength,
                        ];
                        d.SetPixelShaderConstantF(20, c.as_ptr(), 1)?;
                        last_shadow_receive = Some(receive);
                    }
                    d.SetPixelShaderConstantF(0, consts.as_ptr().cast(), 5)?;
                    if !lights.is_empty() {
                        let bounds = b.bounds.transform(world_matrix);
                        let mut nearest: Vec<_> = lights
                            .iter()
                            .filter_map(|(p, l)| {
                                let d = sub(*p, bounds.center);
                                let dist = dot(d, d).sqrt();
                                (dist < l.radius + dot(bounds.extent, bounds.extent).sqrt())
                                    .then_some((dist, p, l))
                            })
                            .collect();
                        nearest.sort_by(|a, b| a.0.total_cmp(&b.0));
                        let mut pos = [[0.; 4]; 4];
                        let mut rgb = [[0.; 4]; 4];
                        let mut n = 0;
                        if !b.water && !unlit {
                            for (i, (_, p, l)) in nearest.iter().take(4).enumerate() {
                                pos[i] = [p[0], p[1], p[2], l.radius];
                                rgb[i] = [l.rgb[0], l.rgb[1], l.rgb[2], 0.];
                                n += 1;
                            }
                        }
                        d.SetPixelShaderConstantF(21, pos.as_ptr().cast(), 4)?;
                        d.SetPixelShaderConstantF(25, rgb.as_ptr().cast(), 4)?;
                        d.SetPixelShaderConstantF(29, [n as f32, 0., 0., 0.].as_ptr(), 1)?;
                    }

                    if mode == 6. || mode == 8. {
                        let water = [
                            b.water_tint,
                            [
                                if b.water_plane.is_some() {
                                    b.fx.water_bump[1]
                                } else {
                                    b.fx.water_bump[0]
                                },
                                b.fx.water_bump[1],
                                effect_time,
                                if reflection { 1. } else { 0. },
                            ],
                        ];
                        d.SetPixelShaderConstantF(7, water.as_ptr().cast(), 2)?;
                    }
                    if mode == 7. {
                        let native = crate::sky_luminary::state(
                            self.environment.minute,
                            at.sky_a,
                            at.sky_b,
                            at.blend,
                            0,
                        )
                        .ok();
                        let row = native.map(|s| s.row + 72.).unwrap_or(72.).clamp(0., 440.);
                        let k = row / 440.;
                        let sun = unit([
                            279011. * (1. - k) + 427147. * k,
                            -535100. * (1. - k) + 220686. * k,
                            295756. * (1. - k) + 440552. * k,
                        ]);
                        let dir = light.map(|l| l.direction).unwrap_or(sun);
                        let strength = light
                            .map(|l| l.direct.iter().copied().fold(0., f32::max))
                            .unwrap_or(
                                native
                                    .filter(|s| s.moon.is_none())
                                    .map(|s| s.brightness)
                                    .unwrap_or(0.),
                            );
                        let c = [
                            [b.fx.bump[0], b.fx.bump[1], strength, 0.],
                            [dir[0], dir[1], dir[2], 0.],
                            [eye[0], eye[1], eye[2], 1.],
                        ];
                        d.SetPixelShaderConstantF(9, c.as_ptr().cast(), 3)?;
                    }
                    if mode == 8. {
                        let a = b.fx.swell;
                        let sw = [
                            [a[0][0], a[0][1], a[0][2], a[0][3]],
                            [a[1][0], a[1][1], a[1][2], a[1][3]],
                            [a[2][0], a[2][1], a[2][2], a[2][3]],
                            [a[0][4], a[1][4], a[2][4], 0.],
                        ];
                        d.SetPixelShaderConstantF(12, sw.as_ptr().cast(), 4)?;
                    }
                    d.SetStreamSource(0, &b.vb, 0, std::mem::size_of::<Vertex>() as u32)?;
                    d.SetIndices(&b.ib)?;
                    d.DrawIndexedPrimitive(D3DPT_TRIANGLELIST, 0, 0, b.n, 0, b.tri)?;
                    self.pass_calls.set(self.pass_calls.get() + 1);
                }
            }
            d.SetVertexShader(None::<&IDirect3DVertexShader9>)?;
            d.SetPixelShader(None::<&IDirect3DPixelShader9>)?;
            d.SetRenderState(D3DRS_CLIPPLANEENABLE, u32::from(clip.is_some()))?;
            d.SetRenderState(
                D3DRS_FOGENABLE,
                u32::from(self.sky_active && at.fog_enabled),
            )?;
            d.SetTexture(3, None::<&IDirect3DBaseTexture9>)?;
            d.SetTexture(4, None::<&IDirect3DBaseTexture9>)?;
            d.SetTexture(5, None::<&IDirect3DBaseTexture9>)?;
            d.SetTextureStageState(3, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
            d.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
            d.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
            if clip.is_none() {
                if self.preview_effects {
                    self.draw_effects(view)?;
                    self.draw_rain()?;
                }
                self.draw_flare()?;
                self.bloom_active.set(false);
                if self.preview_effects && self.bloom_enabled && self.sky_active {
                    d.EndScene()?;
                    let _ = self.draw_bloom();
                    d.BeginScene()?;
                }
                self.dof_active.set(false);
                if self.preview_effects && self.camera_lens.clean().dof_strength > 0. {
                    d.EndScene()?;
                    self.draw_dof(view, &draw_list)?;
                    d.BeginScene()?;
                }
                if let Some(a) = self.selected.and_then(|id| {
                    self.actors
                        .iter()
                        .find(|a| a.id == id && a.visible(self.time))
                }) {
                    #[repr(C)]
                    struct Axis {
                        p: [f32; 3],
                        color: u32,
                    }
                    let p = a.transform.position;
                    let len = self.gizmo_len(a.gizmo_point(p)) / a.gizmo_scale();
                    let v = [
                        Axis {
                            p,
                            color: 0xffff4040,
                        },
                        Axis {
                            p: add(p, [len, 0., 0.]),
                            color: 0xffff4040,
                        },
                        Axis {
                            p,
                            color: 0xff50ff50,
                        },
                        Axis {
                            p: add(p, [0., len, 0.]),
                            color: 0xff50ff50,
                        },
                        Axis {
                            p,
                            color: 0xff4080ff,
                        },
                        Axis {
                            p: add(p, [0., 0., len]),
                            color: 0xff4080ff,
                        },
                    ];
                    d.SetTransform(
                        D3DTRANSFORMSTATETYPE(256),
                        &a.parent_frame.unwrap_or(identity),
                    )?;
                    d.SetRenderState(D3DRS_ZENABLE, 0)?;
                    d.SetRenderState(D3DRS_LIGHTING, 0)?;
                    d.SetRenderState(D3DRS_FOGENABLE, 0)?;
                    d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                    d.SetRenderState(D3DRS_ALPHATESTENABLE, 0)?;
                    d.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_SELECTARG2.0 as u32)?;
                    d.SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)?;
                    d.SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
                    d.SetFVF(D3DFVF_XYZ | D3DFVF_DIFFUSE)?;
                    if self.bone_mode {
                        d.SetTransform(D3DTRANSFORMSTATETYPE(256), &identity)?;
                        #[repr(C)]
                        #[derive(Clone, Copy)]
                        struct ScreenVertex {
                            p: [f32; 4],
                            color: u32,
                        }
                        let vertex = |p: [f32; 2], color: u32| ScreenVertex {
                            p: [p[0], p[1], 0.2, 1.],
                            color,
                        };
                        let mut overlay = Vec::<ScreenVertex>::new();
                        let shaft = |v: &mut Vec<ScreenVertex>,
                                     a: [f32; 2],
                                     b: [f32; 2],
                                     half: f32,
                                     color: u32| {
                            let delta = [b[0] - a[0], b[1] - a[1]];
                            let len = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
                            if len < 0.1 {
                                return;
                            }
                            let n = [-delta[1] * half / len, delta[0] * half / len];
                            let q = [
                                [a[0] + n[0], a[1] + n[1]],
                                [a[0] - n[0], a[1] - n[1]],
                                [b[0] - n[0], b[1] - n[1]],
                                [b[0] + n[0], b[1] + n[1]],
                            ];
                            for i in [0, 1, 2, 0, 2, 3] {
                                v.push(vertex(q[i], color));
                            }
                        };
                        let dot_circle =
                            |v: &mut Vec<ScreenVertex>, p: [f32; 2], radius: f32, color: u32| {
                                for i in 0..14 {
                                    let a = i as f32 * std::f32::consts::TAU / 14.;
                                    let b = (i + 1) as f32 * std::f32::consts::TAU / 14.;
                                    v.extend([
                                        vertex(p, color),
                                        vertex(
                                            [p[0] + radius * a.cos(), p[1] + radius * a.sin()],
                                            color,
                                        ),
                                        vertex(
                                            [p[0] + radius * b.cos(), p[1] + radius * b.sin()],
                                            color,
                                        ),
                                    ]);
                                }
                            };
                        let nodes = self.bone_overlay(a.id);
                        for (i, p, parent, col) in &nodes {
                            if let Some(q) =
                                parent.and_then(|id| nodes.iter().find(|n| n.0 == id).map(|n| n.1))
                            {
                                let hot = self.selected_bone == Some(*i);
                                shaft(&mut overlay, q, *p, if hot { 3.0 } else { 2.1 }, 0xff172832);
                                shaft(&mut overlay, q, *p, if hot { 1.8 } else { 0.95 }, *col);
                            }
                        }
                        for (i, p, _, col) in &nodes {
                            let selected = self.selected_bone == Some(*i);
                            let r = if selected { 6.5 } else { 3.6 };
                            dot_circle(&mut overlay, *p, r + 1.6, 0xff121b24);
                            dot_circle(&mut overlay, *p, r, *col);
                            if selected {
                                dot_circle(&mut overlay, *p, 2.4, 0xff101923);
                            }
                        }
                        if !overlay.is_empty() {
                            d.SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE)?;
                            d.DrawPrimitiveUP(
                                D3DPT_TRIANGLELIST,
                                (overlay.len() / 3) as u32,
                                overlay.as_ptr().cast(),
                                std::mem::size_of::<ScreenVertex>() as u32,
                            )?;
                            d.SetFVF(D3DFVF_XYZ | D3DFVF_DIFFUSE)?;
                        }
                        if let Some(m) = self.selected_bone.and_then(|b| self.bone_matrix(a.id, b))
                        {
                            let radius = self.bone_ring_radius(m);
                            let mut rings = Vec::new();
                            for (axis, color) in [(0, 0xffff5656), (1, 0xff51efa1), (2, 0xff63b4ff)]
                            {
                                for j in 0..RING_STEPS {
                                    for k in [j, j + 1] {
                                        rings.push(Axis {
                                            p: matrix_point(
                                                rotation_point(
                                                    &ActorTransform::default(),
                                                    axis,
                                                    k as f32 * std::f32::consts::TAU
                                                        / RING_STEPS as f32,
                                                    radius,
                                                ),
                                                m,
                                            ),
                                            color,
                                        });
                                    }
                                }
                            }
                            d.DrawPrimitiveUP(
                                D3DPT_LINELIST,
                                (rings.len() / 2) as u32,
                                rings.as_ptr().cast(),
                                std::mem::size_of::<Axis>() as u32,
                            )?;
                        }
                    } else if self.rotate_gizmo {
                        let mut rings = Vec::with_capacity(RING_STEPS * 6);
                        for (axis, color) in [(0, 0xffff5656), (1, 0xff51efa1), (2, 0xff63b4ff)] {
                            for j in 0..RING_STEPS {
                                for k in [j, j + 1] {
                                    rings.push(Axis {
                                        p: rotation_point(
                                            &a.transform,
                                            axis,
                                            k as f32 * std::f32::consts::TAU / RING_STEPS as f32,
                                            len * 0.82,
                                        ),
                                        color,
                                    });
                                }
                            }
                        }
                        d.DrawPrimitiveUP(
                            D3DPT_LINELIST,
                            (rings.len() / 2) as u32,
                            rings.as_ptr().cast(),
                            std::mem::size_of::<Axis>() as u32,
                        )?;
                    } else {
                        d.DrawPrimitiveUP(
                            D3DPT_LINELIST,
                            3,
                            v.as_ptr().cast(),
                            std::mem::size_of::<Axis>() as u32,
                        )?;
                        let mut faces = Vec::new();
                        for (axis, color) in [(0, 0xffff5050), (1, 0xff55ff55), (2, 0xff408cff)] {
                            let mut tip = p;
                            tip[axis] += len;
                            let mut b = p;
                            b[axis] += len * 0.82;
                            for other in 0..3 {
                                if other == axis {
                                    continue;
                                }
                                let mut b1 = b;
                                let mut b2 = b;
                                b1[other] += len * 0.045;
                                b2[other] -= len * 0.045;
                                faces.extend([
                                    Axis { p: tip, color },
                                    Axis { p: b1, color },
                                    Axis { p: b2, color },
                                ]);
                            }
                        }
                        d.DrawPrimitiveUP(
                            D3DPT_TRIANGLELIST,
                            (faces.len() / 3) as u32,
                            faces.as_ptr().cast(),
                            std::mem::size_of::<Axis>() as u32,
                        )?;
                        let mut planes = Vec::new();
                        for (i, j, color) in
                            [(0, 2, 0xb0f0d44a), (0, 1, 0x906ec6ff), (1, 2, 0x90ef7090)]
                        {
                            let q = |a: f32, b: f32| {
                                let mut v = p;
                                v[i] += a * len;
                                v[j] += b * len;
                                v
                            };
                            let v = [q(0.14, 0.14), q(0.42, 0.14), q(0.42, 0.42), q(0.14, 0.42)];
                            for k in [0, 1, 2, 0, 2, 3] {
                                planes.push(Axis { p: v[k], color });
                            }
                        }
                        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
                        d.DrawPrimitiveUP(
                            D3DPT_TRIANGLELIST,
                            (planes.len() / 3) as u32,
                            planes.as_ptr().cast(),
                            std::mem::size_of::<Axis>() as u32,
                        )?;
                        d.SetRenderState(D3DRS_ALPHABLENDENABLE, 0)?;
                    }
                }
            }
            Ok(())
        })();
        let end = d.EndScene();
        result?;
        end?;
        Ok(())
    }
}

#[cfg(test)]
mod camera_tests {
    use super::*;
    #[test]
    fn frustum_retains_crossing_bounds_and_rejects_behind() {
        let c = Camera {
            target: [0., 0., 0.],
            distance: 10.,
            yaw: 0.,
            pitch: 0.,
            hfov: 75.,
            roll: 0.,
        };
        let f = Frustum::new(c.view(), c.projection(16. / 9.));
        assert!(f.visible(Bounds::new([-2., -2., -2.], [2., 2., 2.]), None));
        assert!(!f.visible(Bounds::new([-1., -1., 20.], [1., 1., 22.]), None));
        assert!(f.visible(Bounds::new([-50., -1., -1.], [50., 1., 1.]), None));
        assert!(!f.visible(Bounds::new([-1., -3., -1.], [1., -2., 1.]), Some(0.)));
        assert!(f.visible(Bounds::new([-1., -3., -1.], [1., 2., 1.]), Some(0.)));
    }
    #[test]
    fn right_mouse_turns_towards_camera_right() {
        let mut c = Camera {
            target: [0., 0., 0.],
            distance: 10.,
            yaw: 0.,
            pitch: 0.,
            hfov: 75.,
            roll: 0.,
        };
        let before = c.position();
        let right = unit(cross([0., 1., 0.], unit(sub(c.target, before))));
        c.look(50., 0.);
        assert!(dot(unit(sub(c.target, c.position())), right) > 0.);
    }
    #[test]
    fn native_camera_up_and_roll_roundtrip() {
        let mut c = Camera {
            target: [0., 0., 0.],
            distance: 10.,
            yaw: 0.,
            pitch: 0.,
            hfov: 45.,
            roll: 0.,
        };
        let k = CameraKey {
            t: 0.,
            position: [4., 2., -3.],
            forward: [0., 0., 1.],
            up: Some([0.6, 0.8, 0.]),
            hfov_deg: 45.,
            interpolation: Default::default(),
        };
        c.apply(&k);
        let got = c.key(0.);
        assert!(dot(got.up.unwrap(), k.up.unwrap()) > 0.99999);
        assert!(dot(got.forward, k.forward) > 0.99999);
        assert!(dot(sub(c.position(), k.position), sub(c.position(), k.position)) < 1e-7);
        let (right, up, _) = c.basis();
        assert!(dot(right, up).abs() < 1e-5);
        assert!(c.roll.abs() > 0.4);
    }
    #[test]
    fn free_look_keeps_eye() {
        let mut c = Camera {
            target: [3., 2., -7.],
            distance: 14.,
            yaw: 0.6,
            pitch: 0.4,
            hfov: 75.,
            roll: 0.,
        };
        let before = c.position();
        c.look(120., -33.);
        let after = c.position();
        for i in 0..3 {
            assert!((before[i] - after[i]).abs() < 0.0001);
        }
        assert_ne!(c.yaw, 0.6);
    }
}

#[cfg(test)]
mod gizmo_tests {
    use super::*;
    #[test]
    fn rotation_ring_matches_axis_and_angle() {
        let t = ActorTransform::default();
        for axis in 0..3 {
            let p = rotation_point(&t, axis, 0., 1.);
            let q = rotation_point(&t, axis, std::f32::consts::FRAC_PI_2, 1.);
            assert!(sub(rotate_vector(p, axis_rotation(axis, 90.)), q)
                .iter()
                .all(|v| v.abs() < 1e-5));
        }
        let h = GizmoHandle::Rotation(1, [2., 0.]);
        assert_eq!(h.movement(30., 4.), [0., 15., 0.]);
    }
    #[test]
    fn plane_drag_keeps_third_axis() {
        let h = GizmoHandle::Plane(0, 2, [20., 5.], [-5., 15.]);
        let v = h.movement(35., 25.);
        assert_eq!(v[1], 0.);
        assert!((20. * v[0] - 5. * v[2] - 35.).abs() < 1e-4);
        assert!((5. * v[0] + 15. * v[2] - 25.).abs() < 1e-4);
    }
}

#[cfg(test)]
mod subtitle_gpu_tests {
    use super::*;
    use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW,UI::WindowsAndMessaging::*};
    #[test]
    #[ignore="requires D3D9 device"]
    fn subtitle_composite_is_stable_and_confined_to_bottom() {
        unsafe {
            let class:Vec<u16>="STATIC".encode_utf16().chain(Some(0)).collect();
            let hwnd=CreateWindowExW(0,class.as_ptr(),class.as_ptr(),WS_POPUP,0,0,640,480,null_mut(),null_mut(),GetModuleHandleW(null()),null());
            assert!(!hwnd.is_null());
            let scene=MeshScene {name:"Subtitle QA".into(),batches:vec![],lightmaps:vec![],masks:vec![],min:[-1.;3],max:[1.;3],vertices:0,triangles:0,missing_mat:0,cells:0,entities:vec![],grids:vec![],detail_grids:vec![]};
            let mut r=Renderer::new(HWND(hwnd),640,480,&scene).unwrap();
            let track=crate::dialogue::SubtitleTrack::from_transcript("Тест субтитров — текст поверх изображения, а не чёрный прямоугольник.",0.,2.,"").unwrap();
            let read=|r:&Renderer|->Vec<u8>{
                let d=&r.device;let rt=d.GetRenderTarget(0).unwrap();let mut desc=D3DSURFACE_DESC::default();rt.GetDesc(&mut desc).unwrap();
                let mut out=None;d.CreateOffscreenPlainSurface(desc.Width,desc.Height,desc.Format,D3DPOOL_SYSTEMMEM,&mut out,null_mut()).unwrap();let out=out.unwrap();
                d.GetRenderTargetData(&rt,&out).unwrap();let mut lock=D3DLOCKED_RECT::default();out.LockRect(&mut lock,null(),D3DLOCK_READONLY as u32).unwrap();
                let mut pixels=vec![];for y in 0..desc.Height as isize{pixels.extend_from_slice(std::slice::from_raw_parts((lock.pBits as *const u8).offset(y*lock.Pitch as isize),desc.Width as usize*4));}out.UnlockRect().unwrap();pixels
            };
            // Exactly the same GPU compositing step called immediately before Present in production.
            r.render_passes().unwrap();let clean=read(&r);
            r.composite_subtitles(&track,0.2,100).unwrap();let first=read(&r);let generation=r.subtitle_texture.as_ref().unwrap().0;
            r.render_passes().unwrap();r.composite_subtitles(&track,0.8,100).unwrap();let second=read(&r);
            assert_eq!(first,second,"caption flickers across identical frames");
            assert_eq!(r.subtitle_texture.as_ref().unwrap().0,generation,"texture re-upload");
            let changed:Vec<_>=clean.chunks_exact(4).zip(first.chunks_exact(4)).enumerate().filter(|(_, (a,b))|a[..3]!=b[..3]).map(|(i,_)|i).collect();
            assert!(changed.len()>100 && changed.len()<640*480/10,"changed: {}",changed.len());
            assert!(changed.iter().all(|i|i/640>=480*78/100),"caption obscures upper frame");
            r.render_passes().unwrap();r.composite_subtitles(&track,2.1,100).unwrap();assert_eq!(clean,read(&r));
            r.draw_with_subtitles(&track,0.2,100).unwrap();
            r.resize(480,270).unwrap();r.draw_with_subtitles(&track,0.2,75).unwrap();
            println!("Stable GPU subtitle: {} changed pixels, cached texture, Present and resize succeed",changed.len());
            drop(r);DestroyWindow(hwnd);
        }
    }
}

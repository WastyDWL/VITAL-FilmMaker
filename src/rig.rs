use crate::project::{ActorTransform, AnimationSegment};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoneEdit {
    pub rotation: [f32; 3],
    pub translation: [f32; 3],
}
impl BoneEdit {
    pub fn valid(&self) -> bool {
        self.rotation
            .iter()
            .chain(self.translation.iter())
            .all(|v| v.is_finite() && v.abs() < 100000.)
    }
    fn blend(self, b: Self, u: f32) -> Self {
        let angle = |a: f32, b: f32| a + ((b - a + 180.).rem_euclid(360.) - 180.) * u;
        Self {
            rotation: std::array::from_fn(|i| angle(self.rotation[i], b.rotation[i])),
            translation: std::array::from_fn(|i| {
                self.translation[i] + (b.translation[i] - self.translation[i]) * u
            }),
        }
    }
}
/// Interpolation of authored keys and motion transitions. Smooth is the legacy FK curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurveMode {
    Linear,
    #[default]
    Smooth,
    EaseIn,
    EaseOut,
    Hold,
}
impl CurveMode {
    pub const ALL: [Self; 5] = [
        Self::Linear,
        Self::Smooth,
        Self::EaseIn,
        Self::EaseOut,
        Self::Hold,
    ];
    pub fn shape(self, u: f32) -> f32 {
        let u = u.clamp(0., 1.);
        match self {
            Self::Linear => u,
            Self::Smooth => u * u * (3. - 2. * u),
            Self::EaseIn => u * u,
            Self::EaseOut => 1. - (1. - u) * (1. - u),
            Self::Hold => {
                if u >= 1. {
                    1.
                } else {
                    0.
                }
            }
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Линейно",
            Self::Smooth => "Плавно",
            Self::EaseIn => "Разгон",
            Self::EaseOut => "Торможение",
            Self::Hold => "Ступень",
        }
    }
}
/// Local RF2 motion sample. `previous` is the outgoing clip; weight is incoming clip influence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoseSample {
    pub frame: f32,
    pub previous: Option<f32>,
    pub weight: f32,
}
impl PoseSample {
    pub fn frame(frame: u16) -> Self {
        Self {
            frame: frame as f32,
            previous: None,
            weight: 1.,
        }
    }
}
/// Point is in actor-local metres. Actor offset is world metres relative to the target actor origin.
/// Renderer resolves Actor to Point each time; unresolved targets are ignored by the tape evaluator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintTarget {
    Point([f32; 3]),
    /// A fixed point in scene metres, resolved by the renderer.
    World([f32; 3]),
    Actor {
        uid: u64,
        offset: [f32; 3],
    },
    /// Target another actor's named native joint (typically head), plus world metres.
    ActorBone {
        uid: u64,
        bone: usize,
        bone_name: String,
        offset: [f32; 3],
    },
}
fn valid_target(t: &ConstraintTarget, own_uid: u64) -> bool {
    let (uid, v) = match t {
        ConstraintTarget::Point(p) | ConstraintTarget::World(p) => (None, p),
        ConstraintTarget::Actor { uid, offset }
        | ConstraintTarget::ActorBone { uid, offset, .. } => (Some(*uid), offset),
    };
    uid.is_none_or(|u| u != 0 && u != own_uid) && v.iter().all(|x| x.is_finite())
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookAt {
    pub bone: usize,
    pub name: String,
    pub target: ConstraintTarget,
    /// A direction in the native bone's local coordinates (not Euler angles).
    pub axis: [f32; 3],
    #[serde(default = "one")]
    pub weight: f32,
    /// Maximum angular correction in degrees; protects neighbouring anatomy.
    #[serde(default = "look_limit")]
    pub max_angle: f32,
}
fn one() -> f32 {
    1.
}
fn look_limit() -> f32 {
    80.
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TwoBoneIk {
    pub root: usize,
    pub middle: usize,
    pub end: usize,
    /// Names prevent stale bone indices from controlling an unrelated model after reassignment.
    pub names: [String; 3],
    pub target: ConstraintTarget,
    /// Optional actor-local point specifying elbow/knee side. Otherwise preserve current bend.
    #[serde(default)]
    pub pole: Option<[f32; 3]>,
    /// End-effector basis (unit row vectors). Coordinates follow target: local for
    /// Point, world for World/Actor. None preserves the current native end orientation.
    #[serde(default)]
    pub orientation: Option<[[f32; 3]; 3]>,
    #[serde(default = "one")]
    pub weight: f32,
}
/// Gameplay actor head identification: original SDK uses GR_01_Head (all inspected
/// humanoids), distinct from forehead, eye, hair or PORT bones. Also accept classic
/// bip Head only with a real neck/spine parent, useful for original cinematic actors.
fn is_head_name(name: &str) -> bool {
    let n = clean(name);
    n == "gr01head"
        || ((n == "head" || (n.ends_with("head") && n.contains("bip")))
            && !n.contains("forehead")
            && !n.starts_with("port"))
}
pub fn head_bone(info: &[(String, Option<usize>)]) -> Option<(usize, String)> {
    if let Some((i, (name, _))) = info
        .iter()
        .enumerate()
        .find(|(_, (n, _))| clean(n) == "gr01head")
    {
        return Some((i, name.clone()));
    }
    info.iter().enumerate().find_map(|(i, (name, parent))| {
        if !is_head_name(name) {
            return None;
        }
        let p = clean(&info.get((*parent)?)?.0);
        (p.contains("neck") || p.contains("spine") || p.contains("torse"))
            .then(|| (i, name.clone()))
    })
}
/// Native SDK humanoid chains. These four are the only arbitrary-user IK controls;
/// finger/face/port/clavicle/spine selections must not create limb constraints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimbKind {
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
}
impl LimbKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::LeftArm => "Левая кисть",
            Self::RightArm => "Правая кисть",
            Self::LeftLeg => "Левая стопа",
            Self::RightLeg => "Правая стопа",
        }
    }
    /// Model-local default bend direction from original SDK T-pose/idle frames:
    /// knees face +Z, elbows bend outward and behind. Only needed near straight limbs.
    pub fn fallback(self) -> [f32; 3] {
        match self {
            Self::LeftLeg | Self::RightLeg => [0., 0., 1.],
            Self::LeftArm => [-0.4, -0.2, -1.],
            Self::RightArm => [0.4, -0.2, -1.],
        }
    }
}
fn joint_kind(name: &str) -> Option<(LimbKind, usize)> {
    let mut n = clean(name);
    // RF2 native names occupy fixed-width fields; hitman-bip names are truncated.
    for (short, full) in [
        ("luppera", "lupperarm"),
        ("ruppera", "rupperarm"),
        ("lforear", "lforearm"),
        ("rforear", "rforearm"),
    ] {
        if n.ends_with(short) {
            n.truncate(n.len() - short.len());
            n.push_str(full);
            break;
        }
    }
    for (kind, suffixes) in [
        (LimbKind::LeftArm, ["lupperarm", "lforearm", "lhand"]),
        (LimbKind::RightArm, ["rupperarm", "rforearm", "rhand"]),
        (LimbKind::LeftLeg, ["lthigh", "lcalf", "lfoot"]),
        (LimbKind::RightLeg, ["rthigh", "rcalf", "rfoot"]),
    ] {
        if let Some(i) = suffixes.iter().position(|v| n.ends_with(v)) {
            return Some((kind, i));
        }
    }
    None
}
/// Validate persisted IK names before solving, including projects authored by older releases.
pub fn anatomical_kind(names: &[String; 3]) -> Option<LimbKind> {
    let (kind, i) = joint_kind(&names[0])?;
    if i != 0
        || joint_kind(&names[1]) != Some((kind, 1))
        || joint_kind(&names[2]) != Some((kind, 2))
    {
        return None;
    }
    Some(kind)
}
pub fn limb_label(info: &[(String, Option<usize>)], selected: usize) -> Option<&'static str> {
    let (_, names) = limb_chain(info, selected)?;
    Some(anatomical_kind(&names)?.label())
}
/// Find a valid anatomical chain from any selected joint within its limb. Returns actual
/// hand/foot end index even when selection is upperarm, forearm, thigh, or calf.

pub fn limb_chain(
    info: &[(String, Option<usize>)],
    selected: usize,
) -> Option<([usize; 3], [String; 3])> {
    let (kind, joint) = joint_kind(&info.get(selected)?.0)?;
    info.iter().enumerate().find_map(|(end, (name, parent))| {
        if joint_kind(name) != Some((kind, 2)) {
            return None;
        }
        let middle = (*parent)?;
        let root = info.get(middle)?.1?;
        if root >= info.len() || middle >= end || root >= middle {
            return None;
        }
        let ids = [root, middle, end];
        let names = ids.map(|id| info[id].0.clone());
        if ids[joint] != selected || anatomical_kind(&names) != Some(kind) {
            return None;
        }
        Some((ids, names))
    })
}
fn v_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn v_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn v_scale(a: [f32; 3], v: f32) -> [f32; 3] {
    a.map(|x| x * v)
}
fn v_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn v_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn v_len(a: [f32; 3]) -> f32 {
    v_dot(a, a).sqrt()
}
fn v_unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = v_len(a);
    (l.is_finite() && l > 1e-6).then(|| v_scale(a, 1. / l))
}
/// Capture an elbow/knee pole well away from a near-straight limb. All points in actor-local
/// metres. A stable offset makes the pole survive pelvis rotation and subsequent animation.
pub fn initial_pole(
    root: [f32; 3],
    middle: [f32; 3],
    tip: [f32; 3],
    kind: LimbKind,
) -> Option<[f32; 3]> {
    let total = v_len(v_sub(middle, root)) + v_len(v_sub(tip, middle));
    if !total.is_finite() || total < 0.005 {
        return None;
    }
    let axis = v_unit(v_sub(tip, root)).or_else(|| v_unit(v_sub(middle, root)))?;
    let bend = v_sub(middle, root);
    let along = v_dot(bend, axis);
    let normal = v_sub(bend, v_scale(axis, along));
    let fallback = kind.fallback();
    let projected = v_sub(fallback, v_scale(axis, v_dot(fallback, axis)));
    let side = if v_len(normal) >= total * 0.035 {
        v_unit(normal)
    } else {
        v_unit(projected)
    }
    .or_else(|| v_unit(projected))
    .or_else(|| v_unit(normal))
    .or_else(|| v_unit(v_cross(axis, [0., 1., 0.])))
    .or_else(|| v_unit(v_cross(axis, [1., 0., 0.])))?;
    Some(v_add(
        root,
        v_add(v_scale(axis, along), v_scale(side, total.max(0.2) * 1.5)),
    ))
}
/// Normalize a captured end-effector basis, discarding uniform actor scale. Return None for
/// degenerate or mirrored bones, never fabricate a pin orientation.
pub fn orientation_rows(rows: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let x = v_unit(rows[0])?;
    let y = v_unit(v_sub(rows[1], v_scale(x, v_dot(rows[1], x))))?;
    let z = v_unit(v_cross(x, y))?;
    if v_dot(z, rows[2]) <= 0. {
        return None;
    }
    Some([x, y, z])
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoneKey {
    pub t: f32,
    pub edit: BoneEdit,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoneChannel {
    pub bone: usize,
    pub name: String,
    pub keys: Vec<BoneKey>,
    #[serde(default)]
    pub curve: CurveMode,
}
impl BoneChannel {
    pub fn sample(&self, t: f32) -> BoneEdit {
        let Some(first) = self.keys.first() else {
            return BoneEdit::default();
        };
        if t <= first.t {
            return first.edit;
        }
        let Some(last) = self.keys.last() else {
            return first.edit;
        };
        if t >= last.t {
            return last.edit;
        }
        let j = self.keys.partition_point(|k| k.t <= t).saturating_sub(1);
        let a = &self.keys[j];
        let b = &self.keys[j + 1];
        let u = ((t - a.t) / (b.t - a.t).max(0.00001)).clamp(0., 1.);
        a.edit.blend(b.edit, self.curve.shape(u))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Binding {
    pub parent_uid: u64,
    pub bone: usize,
    pub bone_name: String,
    pub fallback: ActorTransform,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Rig {
    #[serde(default)]
    pub uid: u64,
    #[serde(default)]
    pub rest: bool,
    #[serde(default)]
    pub channels: Vec<BoneChannel>,
    #[serde(default)]
    pub binding: Option<Binding>,
    #[serde(default)]
    pub skin_override: Option<String>,
    #[serde(default)]
    pub materials: Vec<MaterialOverride>,
    /// Seconds after adjoining clip start used to mix poses in native local bone space.
    #[serde(default)]
    pub crossfade: f32,
    #[serde(default)]
    pub clip_curve: CurveMode,
    #[serde(default)]
    pub look_at: Vec<LookAt>,
    #[serde(default)]
    pub ik: Vec<TwoBoneIk>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaterialOverride {
    pub batch: usize,
    pub relative: String,
    pub texture_only: bool,
}
impl Rig {
    /// Reject obsolete arbitrary chains (old versions allowed fingers, spine and
    /// clavicle) and duplicate constraints on the same anatomical limb. Retain the
    /// most recent valid pin per limb; this never changes ordinary FK channels.
    pub fn sanitize_ik(&mut self) -> usize {
        let old = self.ik.len();
        let mut seen = Vec::new();
        self.ik.reverse();
        self.ik.retain(|ik| {
            let Some(kind) = anatomical_kind(&ik.names) else {
                return false;
            };
            if seen.contains(&kind)
                || !(ik.root < ik.middle && ik.middle < ik.end)
                || !ik.weight.is_finite()
                || !(0. ..=1.).contains(&ik.weight)
                || !valid_target(&ik.target, self.uid)
                || ik.pole.is_some_and(|p| !p.iter().all(|v| v.is_finite()))
                || ik
                    .orientation
                    .is_some_and(|r| orientation_rows(r).is_none())
            {
                return false;
            }
            seen.push(kind);
            true
        });
        self.ik.reverse();
        old - self.ik.len()
    }
    /// Remove invalid legacy pins and torso/finger LookAt constraints on project
    /// load. Do not silently reinterpret their targets as head targets.
    pub fn sanitize_constraints(&mut self) -> usize {
        let removed = self.sanitize_ik();
        let old = self.look_at.len();
        // A humanoid has one active head gaze. Keep the latest valid head target.
        let mut seen = false;
        self.look_at.reverse();
        self.look_at.retain(|look| {
            if seen
                || !is_head_name(&look.name)
                || !valid_target(&look.target, self.uid)
                || !look.axis.iter().all(|v| v.is_finite())
                || look.axis.iter().map(|v| v * v).sum::<f32>() < 1e-8
                || !look.weight.is_finite()
                || !(0. ..=1.).contains(&look.weight)
                || !look.max_angle.is_finite()
                || !(0. ..=180.).contains(&look.max_angle)
            {
                return false;
            }
            seen = true;
            true
        });
        self.look_at.reverse();
        removed + old - self.look_at.len()
    }
    pub fn set_curve(&mut self, bone: usize, name: &str, curve: CurveMode) -> bool {
        if let Some(c) = self
            .channels
            .iter_mut()
            .find(|c| c.bone == bone && c.name == name)
        {
            c.curve = curve;
            true
        } else {
            false
        }
    }
    /// Sample the current native clip fractionally, even at render frame rates above the clip FPS.
    /// Gaps hold their outgoing pose; only adjoining/overlapping clips crossfade.
    pub fn pose_sample(&self, segments: &[AnimationSegment], fallback: u16, t: f32) -> PoseSample {
        if self.rest || !t.is_finite() {
            return PoseSample::frame(fallback);
        }
        let Some(i) = segments.iter().rposition(|s| s.start <= t) else {
            return PoseSample::frame(fallback);
        };
        let s = &segments[i];
        let frame = segment_frame(s, t);
        let duration = if self.crossfade.is_finite() {
            self.crossfade.clamp(0., 5.)
        } else {
            0.
        };
        let duration = duration.min((s.end - s.start).max(0.));
        if i > 0 && duration > 0. && t < s.start + duration {
            let old = &segments[i - 1];
            if old.end + 0.001 >= s.start {
                return PoseSample {
                    frame,
                    previous: Some(segment_frame(old, t)),
                    weight: self.clip_curve.shape((t - s.start) / duration),
                };
            }
        }
        PoseSample {
            frame,
            previous: None,
            weight: 1.,
        }
    }
    pub fn key(&mut self, bone: usize, name: &str, t: f32, edit: BoneEdit) {
        if !t.is_finite() || !edit.valid() {
            return;
        }
        let i = self
            .channels
            .iter()
            .position(|c| c.bone == bone && c.name == name)
            .unwrap_or_else(|| {
                self.channels.push(BoneChannel {
                    bone,
                    name: name.to_owned(),
                    keys: vec![],
                    curve: CurveMode::default(),
                });
                self.channels.len() - 1
            });
        let keys = &mut self.channels[i].keys;
        keys.retain(|k| (k.t - t).abs() > 0.0001);
        keys.push(BoneKey { t, edit });
        keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    }
    pub fn sample(&self, bone: usize, name: &str, t: f32) -> BoneEdit {
        self.channels
            .iter()
            .find(|c| c.bone == bone && c.name == name)
            .map(|c| c.sample(t))
            .unwrap_or_default()
    }
    pub fn samples(&self, t: f32, names: &[String]) -> Vec<BoneEdit> {
        let mut result = vec![BoneEdit::default(); names.len()];
        for c in &self.channels {
            if names.get(c.bone).is_some_and(|n| n == &c.name) {
                result[c.bone] = c.sample(t)
            }
        }
        result
    }
}
/// Native source time in frames; supports trimming, repeats, reverse clips and rate changes.
fn segment_frame(s: &AnimationSegment, t: f32) -> f32 {
    let elapsed = (t - s.start).clamp(0., (s.end - s.start).max(0.));
    let rate = if s.rate.is_finite() && s.rate > 0. {
        s.rate
    } else {
        1.
    };
    let mut source = (s.source_in + elapsed * rate).max(0.);
    if s.repeat {
        let duration = s.clip.duration().max(0.001);
        if t >= s.end && elapsed > 0. {
            source = (source - 0.00001).max(0.);
        }
        source = source.rem_euclid(duration);
    }
    let step = (source * s.clip.fps.max(1) as f32).min(s.clip.first.abs_diff(s.clip.last) as f32);
    if s.clip.last >= s.clip.first {
        s.clip.first as f32 + step
    } else {
        s.clip.first as f32 - step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anatomical_chains_reject_fingers_spine_and_ports_and_map_limb_selection() {
        let bones = vec![
            ("Bip01 Spine".into(), None),
            ("Bip01 R UpperArm".into(), Some(0)),
            ("Bip01 R Forearm".into(), Some(1)),
            ("Bip01RHand".into(), Some(2)),
            ("Bip01R Finger1".into(), Some(3)),
            ("PORT_MGUN1".into(), Some(3)),
            ("Bip01 L Thigh".into(), Some(0)),
            ("Bip01 L Calf".into(), Some(6)),
            ("Bip01 L Foot".into(), Some(7)),
            ("Bip01 Neck".into(), Some(0)),
            ("GR_04_FOREHEAD".into(), Some(9)),
            ("GR_01_Head".into(), Some(9)),
            ("GR_05_EYES".into(), Some(11)),
        ];
        for i in [1, 2, 3] {
            assert_eq!(limb_chain(&bones, i).unwrap().0, [1, 2, 3]);
        }
        for i in [6, 7, 8] {
            assert_eq!(limb_chain(&bones, i).unwrap().0, [6, 7, 8]);
        }
        for i in [0, 4, 5, 9, 10, 11, 12] {
            assert!(limb_chain(&bones, i).is_none());
        }
        assert_eq!(head_bone(&bones).unwrap().0, 11);
        assert!(head_bone(&[("GR_04_FOREHEAD".into(), None)]).is_none());
        let fixed = initial_pole(
            [0., 1., 0.],
            [0., 0.5, -0.00001],
            [0., 0., 0.],
            LimbKind::LeftLeg,
        )
        .unwrap();
        assert!(
            fixed[2] > 1.0,
            "near-straight knee fallback must bend forward, not tiny backwards noise"
        );
    }
    #[test]
    fn recovered_hitman_pins_and_legacy_cross_actor_torso_target_are_sanitized() {
        let bones = vec![
            ("hitman-bip Neck".into(), None),
            ("hitman-bip R Clavic".into(), Some(0)),
            ("hitman-bip R UpperA".into(), Some(1)),
            ("hitman-bip R Forear".into(), Some(2)),
            ("hitman-bipRHand".into(), Some(3)),
            ("hitman-bip L Finger0".into(), None),
            ("hitman-bip L Finger01".into(), Some(5)),
            ("hitman-bip L Finger02".into(), Some(6)),
        ];
        assert_eq!(limb_chain(&bones, 3).unwrap().0, [2, 3, 4]);
        assert!(limb_chain(&bones, 1).is_none());
        assert!(limb_chain(&bones, 6).is_none());
        let make = |ids: [usize; 3], x| TwoBoneIk {
            root: ids[0],
            middle: ids[1],
            end: ids[2],
            names: ids.map(|i| bones[i].0.clone()),
            target: ConstraintTarget::World([x, 1., 2.]),
            pole: None,
            orientation: None,
            weight: 1.,
        };
        let mut r = Rig {
            uid: 3,
            ik: vec![
                make([0, 1, 2], 0.),
                make([2, 3, 4], 1.),
                make([1, 2, 3], 0.),
                make([5, 6, 7], 0.),
                make([2, 3, 4], 2.),
            ],
            ..Default::default()
        };
        let invalid = LookAt {
            bone: 4,
            name: "Bip01 Spine2".into(),
            target: ConstraintTarget::Actor {
                uid: 5,
                offset: [0.; 3],
            },
            axis: [0., 0., 1.],
            weight: 1.,
            max_angle: 80.,
        };
        r.look_at.push(invalid.clone());
        r.ik.push(TwoBoneIk {
            root: 1,
            middle: 2,
            end: 3,
            names: [
                "Bip01 Pelvis".into(),
                "Bip01 Spine".into(),
                "GR_00_TORSE".into(),
            ],
            target: ConstraintTarget::World([0.; 3]),
            pole: None,
            orientation: None,
            weight: 1.,
        });
        // Prop 5 can legitimately be attached to another actor; removing the obsolete
        // torso gaze must leave that actor's FK state and attachment unaffected.
        let mut other = Rig {
            uid: 2,
            ..Default::default()
        };
        other.look_at.push(LookAt {
            name: "GR_01_Head".into(),
            target: ConstraintTarget::Actor {
                uid: 3,
                offset: [0.; 3],
            },
            ..invalid
        });
        let before = other.look_at.clone();
        assert_eq!(r.sanitize_constraints(), 6);
        assert!(r.look_at.is_empty());
        assert_eq!(r.ik.len(), 1);
        assert_eq!(r.ik[0].target, ConstraintTarget::World([2., 1., 2.]));
        assert_eq!(other.look_at, before);
        assert_eq!(other.sanitize_constraints(), 0);
        assert_eq!(r.sanitize_constraints(), 0);
    }
    #[test]
    #[ignore = "requires original SDK RF2 resources"]
    fn original_sdk_hitman_limb_selection() {
        let game = crate::asset::GameRoot::detect().unwrap();
        let tape = crate::rf2::PoseTape::read(
            &std::fs::read(game.0.join("RF2/ACTORS/KIR_HITMAN.RF2")).unwrap(),
        )
        .unwrap();
        let bones = tape.bone_info();
        for (i, (name, _)) in bones.iter().enumerate() {
            if let Some((kind, _)) = joint_kind(name) {
                let (ids, names) =
                    limb_chain(&bones, i).unwrap_or_else(|| panic!("broken hitman chain: {name}"));
                assert_eq!(anatomical_kind(&names), Some(kind));
                assert!(ids.contains(&i));
            }
        }
        for kind in [
            LimbKind::LeftArm,
            LimbKind::RightArm,
            LimbKind::LeftLeg,
            LimbKind::RightLeg,
        ] {
            assert!(bones.iter().enumerate().any(|(i, _)| limb_chain(&bones, i)
                .is_some_and(|(_, names)| anatomical_kind(&names) == Some(kind))));
        }
        assert!(head_bone(&bones).is_some());
    }
    #[test]
    fn legacy_curve_defaults_and_easing_are_exact() {
        let mut r:Rig=serde_json::from_str(r#"{"uid":1,"channels":[{"bone":0,"name":"root","keys":[{"t":0,"edit":{"rotation":[0,0,0],"translation":[0,0,0]}},{"t":1,"edit":{"rotation":[0,0,0],"translation":[1,0,0]}}]}]}"#).unwrap();
        assert_eq!(r.crossfade, 0.);
        assert_eq!(r.sample(0, "root", 0.25).translation[0], 0.15625);
        assert!(r.set_curve(0, "root", CurveMode::Linear));
        assert_eq!(r.sample(0, "root", 0.25).translation[0], 0.25);
        assert!(r.set_curve(0, "root", CurveMode::Hold));
        assert_eq!(r.sample(0, "root", 0.99).translation[0], 0.);
        assert_eq!(r.sample(0, "root", 1.).translation[0], 1.);
    }
    fn segment(start: f32, end: f32, first: u16, last: u16) -> AnimationSegment {
        AnimationSegment {
            start,
            end,
            source_in: 0.,
            rate: 1.,
            repeat: false,
            clip: crate::asset::ClipInfo {
                model_id: 1,
                clip_id: 1,
                first,
                last,
                fps: 10,
                class: 0,
                parts: 0,
                sound: 0,
            },
        }
    }
    #[test]
    fn native_adjoining_crossfade_and_fractional_reverse() {
        let s = [segment(0., 2., 0, 19), segment(2., 4., 80, 61)];
        let rig = Rig {
            crossfade: 0.5,
            clip_curve: CurveMode::Linear,
            ..Default::default()
        };
        let a = rig.pose_sample(&s, 0, 2.);
        assert_eq!(a.previous, Some(19.));
        assert_eq!(a.weight, 0.);
        assert_eq!(a.frame, 80.);
        let a = rig.pose_sample(&s, 0, 2.25);
        assert_eq!(
            a,
            PoseSample {
                frame: 77.5,
                previous: Some(19.),
                weight: 0.5
            }
        );
        assert_eq!(
            rig.pose_sample(&s, 0, 2.5),
            PoseSample {
                frame: 75.,
                previous: None,
                weight: 1.
            }
        );
        let gap = [segment(0., 1., 0, 9), segment(2., 4., 80, 61)];
        assert!(rig.pose_sample(&gap, 0, 2.25).previous.is_none());
        assert!(Rig::default().pose_sample(&s, 0, 2.25).previous.is_none());
    }
    #[test]
    fn interpolation_and_independent_bones() {
        let mut r = Rig::default();
        r.key(
            1,
            "HAND",
            0.,
            BoneEdit {
                rotation: [0., 350., 0.],
                translation: [0., 0., 0.],
            },
        );
        r.key(
            1,
            "HAND",
            2.,
            BoneEdit {
                rotation: [0., 10., 0.],
                translation: [0.2, 0., 0.],
            },
        );
        r.key(
            2,
            "HEAD",
            0.,
            BoneEdit {
                rotation: [25., 0., 0.],
                translation: [0., 0., 0.],
            },
        );
        let e = r.samples(1., &["ROOT".into(), "HAND".into(), "HEAD".into()]);
        assert!((e[1].rotation[1] - 360.).abs() < 1e-4);
        assert!((e[1].translation[0] - 0.1).abs() < 1e-4);
        assert_eq!(e[2].rotation[0], 25.);
        assert_eq!(e[0], BoneEdit::default());
        let json = serde_json::to_string(&r).unwrap();
        let restored: Rig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            r.samples(1., &["ROOT".into(), "HAND".into(), "HEAD".into()]),
            restored.samples(1., &["ROOT".into(), "HAND".into(), "HEAD".into()])
        );
    }
}
use std::fmt;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BoneFilter {
    #[default]
    Body,
    LeftHand,
    RightHand,
    Face,
    Details,
    All,
}
impl BoneFilter {
    pub const ALL: [Self; 6] = [
        Self::Body,
        Self::LeftHand,
        Self::RightHand,
        Self::Face,
        Self::Details,
        Self::All,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Body => "Тело · основные кости",
            Self::LeftHand => "Левая кисть / пальцы",
            Self::RightHand => "Правая кисть / пальцы",
            Self::Face => "Лицо / мимика",
            Self::Details => "Детали / порты",
            Self::All => "Все оригинальные кости",
        }
    }
    pub fn includes(self, name: &str, humanoid: bool) -> bool {
        if self == Self::All {
            return true;
        }
        let group = bone_group(name, humanoid);
        let n = clean(name);
        match self {
            Self::Body => group == Self::Body,
            Self::LeftHand => {
                group == Self::LeftHand || n.contains("lhand") || n.contains("lforear")
            }
            Self::RightHand => {
                group == Self::RightHand || n.contains("rhand") || n.contains("rforear")
            }
            Self::Face => group == Self::Face || n.contains("head") || n.contains("neck"),
            Self::Details => group == Self::Details,
            Self::All => true,
        }
    }
}
impl fmt::Display for BoneFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}
fn clean(n: &str) -> String {
    n.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
pub fn humanoid_skeleton(info: &[(String, Option<usize>)]) -> bool {
    info.iter().any(|(n, _)| clean(n).contains("pelvis"))
        && info.iter().any(|(n, _)| clean(n).contains("uppera"))
}
pub fn bone_group(name: &str, humanoid: bool) -> BoneFilter {
    let n = clean(name);
    if n.contains("finger") {
        if n.contains("lfinger") || n.contains("leftfinger") {
            return BoneFilter::LeftHand;
        }
        if n.contains("rfinger") || n.contains("rightfinger") {
            return BoneFilter::RightHand;
        }
        return BoneFilter::Details;
    }
    if [
        "mouth", "brow", "eyelid", "forehead", "eyes", "jaw", "lip", "tongue", "cheek",
    ]
    .iter()
    .any(|x| n.contains(x))
    {
        return BoneFilter::Face;
    }
    if n.starts_with("port")
        || n.starts_with("grh")
        || n.contains("skirt")
        || n.contains("ponytail")
        || n.contains("karman")
    {
        return BoneFilter::Details;
    }
    if !humanoid
        || [
            "pelvis", "spine", "torse", "neck", "head", "clavic", "uppera", "forear", "hand",
            "thigh", "calf", "foot", "toe",
        ]
        .iter()
        .any(|x| n.contains(x))
        || n == "bip01"
        || n == "babbip"
    {
        BoneFilter::Body
    } else {
        BoneFilter::Details
    }
}
pub fn friendly_bone(name: &str) -> String {
    let n = clean(name);
    let side = if [
        "lclavic", "luppera", "lforear", "lhand", "lthigh", "lcalf", "lfoot", "ltoe", "lfinger",
    ]
    .iter()
    .any(|x| n.contains(x))
    {
        "Л. "
    } else if [
        "rclavic", "ruppera", "rforear", "rhand", "rthigh", "rcalf", "rfoot", "rtoe", "rfinger",
    ]
    .iter()
    .any(|x| n.contains(x))
    {
        "П. "
    } else {
        ""
    };
    let label = if n == "bip01" || n == "babbip" {
        "Корень"
    } else if n.contains("pelvis") {
        "Таз"
    } else if n.contains("spine2") {
        "Грудная клетка"
    } else if n.contains("spine") {
        "Позвоночник"
    } else if n.contains("torse") {
        "Торс"
    } else if n.contains("neck") {
        "Шея"
    } else if n.contains("head") {
        "Голова"
    } else if n.contains("clavic") {
        "Ключица"
    } else if n.contains("uppera") {
        "Плечо"
    } else if n.contains("forear") {
        "Предплечье"
    } else if n.contains("hand") {
        "Кисть"
    } else if n.contains("thigh") {
        "Бедро"
    } else if n.contains("calf") {
        "Голень"
    } else if n.contains("foot") {
        "Стопа"
    } else if n.contains("toe") {
        "Носок"
    } else if let Some(i) = n.find("finger") {
        return format!("{side}Палец {}", &n[i + 6..]);
    } else {
        return name.to_owned();
    };
    format!("{side}{label}")
}
#[cfg(test)]
mod bone_filter_tests {
    use super::*;
    #[test]
    fn separates_native_human_bones_and_keeps_nonhuman() {
        let info = vec![
            ("Bip01 Pelvis".into(), None),
            ("Bip01 R UpperArm".into(), Some(0)),
        ];
        assert!(humanoid_skeleton(&info));
        assert!(BoneFilter::Body.includes("GR_01_Head", true));
        assert!(!BoneFilter::Body.includes("GR_08_mouth", true));
        assert!(!BoneFilter::Body.includes("Bip01 L Finger12", true));
        assert!(BoneFilter::LeftHand.includes("Bip01 L Finger12", true));
        assert!(!BoneFilter::RightHand.includes("Bip01 L Finger12", true));
        assert!(BoneFilter::RightHand.includes("Bip01RHand", true));
        assert!(BoneFilter::Details.includes("PORT_MGUN1", true));
        assert!(BoneFilter::Body.includes("Wheel_Front", false));
        assert_eq!(friendly_bone("Bip01 L Forearm"), "Л. Предплечье");
    }
}

/// Game-native right-hand prop socket, conventional hand bones as fallback.
pub fn hand_socket(info: &[(String, Option<usize>)], right: bool) -> Option<(usize, String)> {
    if right {
        if let Some((i, (name, _))) = info
            .iter()
            .enumerate()
            .find(|(_, (n, _))| clean(n) == "portmgun1")
        {
            return Some((i, name.clone()));
        }
    }
    let pattern = if right { "rhand" } else { "lhand" };
    info.iter()
        .enumerate()
        .find(|(_, (n, _))| {
            let v = clean(n);
            v.ends_with(pattern) || v.ends_with(if right { "righthand" } else { "lefthand" })
        })
        .map(|(i, (name, _))| (i, name.clone()))
}
#[cfg(test)]
mod hand_tests {
    use super::*;
    #[test]
    fn native_right_port_has_priority() {
        let info = vec![
            ("Bip01 L Hand".into(), None),
            ("Bip01RHand".into(), None),
            ("PORT_MGUN1".into(), Some(1)),
        ];
        assert_eq!(hand_socket(&info, true), Some((2, "PORT_MGUN1".into())));
        assert_eq!(hand_socket(&info, false), Some((0, "Bip01 L Hand".into())));
        assert_eq!(
            hand_socket(&info[..2], true),
            Some((1, "Bip01RHand".into()))
        );
    }
}

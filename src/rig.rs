use crate::project::ActorTransform;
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
        a.edit.blend(b.edit, u * u * (3. - 2. * u))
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
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaterialOverride {
    pub batch: usize,
    pub relative: String,
    pub texture_only: bool,
}
impl Rig {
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
#[cfg(test)]
mod tests {
    use super::*;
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
                group == Self::LeftHand || n.contains("lhand") || n.contains("lforearm")
            }
            Self::RightHand => {
                group == Self::RightHand || n.contains("rhand") || n.contains("rforearm")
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
        && info.iter().any(|(n, _)| clean(n).contains("upperarm"))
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
            "pelvis", "spine", "torse", "neck", "head", "clavicle", "upperarm", "forearm", "hand",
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
        "lclavicle",
        "lupperarm",
        "lforearm",
        "lhand",
        "lthigh",
        "lcalf",
        "lfoot",
        "ltoe",
        "lfinger",
    ]
    .iter()
    .any(|x| n.contains(x))
    {
        "Л. "
    } else if [
        "rclavicle",
        "rupperarm",
        "rforearm",
        "rhand",
        "rthigh",
        "rcalf",
        "rfoot",
        "rtoe",
        "rfinger",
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
    } else if n.contains("clavicle") {
        "Ключица"
    } else if n.contains("upperarm") {
        "Плечо"
    } else if n.contains("forearm") {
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

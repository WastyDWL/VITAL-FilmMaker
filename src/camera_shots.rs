/*!
Director cameras and a hard-cut timeline. The original project's camera key list
is still the main camera (ID 0); this data only adds named camera tracks and lenses.
*/
use crate::project::CameraKey;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub type CameraId = u32;
pub const MAIN_CAMERA: CameraId = 0;
const TIME_EPS: f32 = 0.0001;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraLens {
    /// Focal plane in world metres. DoF is disabled when strength is zero.
    pub focus_distance: f32,
    /// Artist-controlled blur amount (0..1), independent of focus distance.
    pub dof_strength: f32,
}
impl Default for CameraLens {
    fn default() -> Self {
        Self {
            focus_distance: 8.,
            dof_strength: 0.,
        }
    }
}
impl CameraLens {
    pub fn clean(self) -> Self {
        let d = if self.focus_distance.is_finite() {
            self.focus_distance.clamp(0.1, 40000.)
        } else {
            Self::default().focus_distance
        };
        let b = if self.dof_strength.is_finite() {
            self.dof_strength.clamp(0., 1.)
        } else {
            0.
        };
        Self {
            focus_distance: d,
            dof_strength: b,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShotCamera {
    pub id: CameraId,
    pub name: String,
    #[serde(default)]
    pub keys: Vec<CameraKey>,
    #[serde(default)]
    pub lens: CameraLens,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraCut {
    pub t: f32,
    pub camera_id: CameraId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Director {
    pub main_name: String,
    pub main_lens: CameraLens,
    pub cameras: Vec<ShotCamera>,
    pub cuts: Vec<CameraCut>,
    next_id: CameraId,
}
impl Default for Director {
    fn default() -> Self {
        Self {
            main_name: "Основная камера".into(),
            main_lens: CameraLens::default(),
            cameras: Vec::new(),
            cuts: Vec::new(),
            next_id: 1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DirectorSample {
    pub camera_id: CameraId,
    pub pose: CameraKey,
    pub lens: CameraLens,
}

pub(crate) fn valid_camera_key(k: &CameraKey) -> bool {
    k.t.is_finite()
        && k.hfov_deg.is_finite()
        && k.position
            .iter()
            .chain(k.forward.iter())
            .all(|v| v.is_finite())
        && k.up
            .as_ref()
            .map_or(true, |v| v.iter().all(|x| x.is_finite()))
}
pub(crate) fn clean_camera_keys(keys: &mut Vec<CameraKey>) {
    keys.retain(valid_camera_key);
    keys.sort_by(|a, b| a.t.total_cmp(&b.t));
}

fn name_ok(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 128
}

impl Director {
    pub fn contains(&self, id: CameraId) -> bool {
        id == MAIN_CAMERA || self.cameras.iter().any(|c| c.id == id)
    }
    pub fn name(&self, id: CameraId) -> Option<&str> {
        if id == MAIN_CAMERA {
            Some(&self.main_name)
        } else {
            self.cameras
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.name.as_str())
        }
    }
    pub fn lens(&self, id: CameraId) -> Option<CameraLens> {
        if id == MAIN_CAMERA {
            Some(self.main_lens.clean())
        } else {
            self.cameras
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.lens.clean())
        }
    }
    pub fn set_lens(&mut self, id: CameraId, lens: CameraLens) -> bool {
        if id == MAIN_CAMERA {
            self.main_lens = lens.clean();
        } else if let Some(c) = self.cameras.iter_mut().find(|c| c.id == id) {
            c.lens = lens.clean();
        } else {
            return false;
        }
        true
    }
    pub fn rename(&mut self, id: CameraId, name: String) -> bool {
        if !name_ok(&name) {
            return false;
        }
        let name = name.trim().to_owned();
        if id == MAIN_CAMERA {
            self.main_name = name;
        } else if let Some(c) = self.cameras.iter_mut().find(|c| c.id == id) {
            c.name = name;
        } else {
            return false;
        }
        true
    }
    pub fn create(&mut self, name: String, key: CameraKey) -> Option<CameraId> {
        if !name_ok(&name) || !valid_camera_key(&key) {
            return None;
        }
        let max = self.cameras.iter().map(|c| c.id).max().unwrap_or(0);
        let id = self.next_id.max(max.checked_add(1)?).max(1);
        self.next_id = id.checked_add(1)?;
        self.cameras.push(ShotCamera {
            id,
            name: name.trim().to_owned(),
            keys: vec![key],
            lens: CameraLens::default(),
        });
        Some(id)
    }
    pub fn delete(&mut self, id: CameraId) -> bool {
        if id == MAIN_CAMERA {
            return false;
        }
        let len = self.cameras.len();
        self.cameras.retain(|c| c.id != id);
        if self.cameras.len() == len {
            return false;
        }
        self.cuts.retain(|c| c.camera_id != id);
        true
    }
    /// Hard cut at exactly this time; no interpolation between camera tracks.
    pub fn set_cut(&mut self, t: f32, camera_id: CameraId) -> bool {
        if !t.is_finite() || !(0. ..=36000.).contains(&t) || !self.contains(camera_id) {
            return false;
        }
        self.cuts.retain(|c| (c.t - t).abs() > TIME_EPS);
        self.cuts.push(CameraCut { t, camera_id });
        self.cuts.sort_by(|a, b| a.t.total_cmp(&b.t));
        true
    }
    pub fn remove_cut_at(&mut self, t: f32) -> bool {
        if !t.is_finite() {
            return false;
        }
        let len = self.cuts.len();
        self.cuts.retain(|c| (c.t - t).abs() > TIME_EPS);
        len != self.cuts.len()
    }
    pub fn camera_at(&self, t: f32) -> CameraId {
        if !t.is_finite() {
            return MAIN_CAMERA;
        }
        self.cuts
            .partition_point(|c| c.t <= t)
            .checked_sub(1)
            .and_then(|i| self.cuts.get(i))
            .map(|c| c.camera_id)
            .filter(|&id| self.contains(id))
            .unwrap_or(MAIN_CAMERA)
    }
    /// Defensive cleanup of loaded data. Keep cuts outside manually locked project duration.
    pub fn clean(&mut self) {
        self.main_lens = self.main_lens.clean();
        if !name_ok(&self.main_name) {
            self.main_name = Self::default().main_name;
        }
        let mut ids = HashSet::new();
        ids.insert(MAIN_CAMERA);
        self.cameras.retain_mut(|c| {
            if !ids.insert(c.id) {
                return false;
            }
            if !name_ok(&c.name) {
                c.name = format!("Камера {}", c.id);
            }
            c.lens = c.lens.clean();
            clean_camera_keys(&mut c.keys);
            true
        });
        self.cuts.retain(|c| {
            c.t.is_finite() && (0. ..=36000.).contains(&c.t) && ids.contains(&c.camera_id)
        });
        self.cuts.sort_by(|a, b| a.t.total_cmp(&b.t));
        // Retain the last cut on duplicate time, matching set_cut behavior.
        let mut cuts: Vec<CameraCut> = Vec::with_capacity(self.cuts.len());
        for c in self.cuts.drain(..) {
            if cuts
                .last()
                .is_some_and(|last| (last.t - c.t).abs() <= TIME_EPS)
            {
                cuts.pop();
            }
            cuts.push(c);
        }
        self.cuts = cuts;
        let max = self.cameras.iter().map(|c| c.id).max().unwrap_or(0);
        self.next_id = self.next_id.max(max.saturating_add(1)).max(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{CameraInterpolation, Project};

    fn pose(t: f32, x: f32, fov: f32) -> CameraKey {
        CameraKey {
            t,
            position: [x, 0., 0.],
            forward: [0., 0., 1.],
            hfov_deg: fov,
            interpolation: CameraInterpolation::Linear,
            up: None,
        }
    }

    #[test]
    fn director_cuts_hold_and_interpolate_only_within_camera() {
        let mut p = Project::default();
        p.key(pose(0., 0., 60.));
        p.key(pose(10., 10., 60.));
        let b = p
            .director
            .create("Вторая".into(), pose(0., 100., 40.))
            .unwrap();
        assert!(p.key_camera(b, pose(10., 120., 80.)));
        assert!(p.director.set_cut(4., b));
        assert!(p.director.set_cut(8., MAIN_CAMERA));
        assert_eq!(p.director.camera_at(3.999), MAIN_CAMERA);
        assert_eq!(p.director.camera_at(4.), b);
        assert_eq!(p.sample(4.).unwrap().position[0], 108.);
        assert_eq!(p.sample(4.).unwrap().hfov_deg, 56.);
        assert_eq!(p.sample(8.).unwrap().position[0], 8.);
        let lens = CameraLens {
            focus_distance: 2.,
            dof_strength: 0.75,
        };
        assert!(p.director.set_lens(b, lens));
        let s = p.directed_sample(6.).unwrap();
        assert_eq!(s.camera_id, b);
        assert_eq!(s.lens, lens);
        assert_eq!(p.directed_sample(8.).unwrap().lens, CameraLens::default());
        let serialized = serde_json::to_string(&p).unwrap();
        let q: Project = serde_json::from_str(&serialized).unwrap();
        assert_eq!(q.directed_sample(6.).unwrap().lens, lens);
        assert_eq!(q.sample(6.).unwrap().position[0], 112.);
        assert!(p.director.delete(b));
        assert!(!p.director.delete(MAIN_CAMERA));
        assert_eq!(p.director.camera_at(6.), MAIN_CAMERA);
        assert!(p.director.cameras.is_empty());
    }
    #[test]
    fn director_legacy_defaults_and_validation() {
        let mut p = Project::default();
        p.key(pose(0., 4., 50.));
        let mut data = serde_json::to_value(&p).unwrap();
        data.as_object_mut().unwrap().remove("director");
        let p: Project = serde_json::from_value(data).unwrap();
        assert_eq!(p.sample(1.).unwrap().position[0], 4.);
        assert!(p.director.cameras.is_empty());
        assert!(p.director.cuts.is_empty());
        let mut d = Director::default();
        assert!(!d.set_cut(1., 100));
        assert!(!d.set_cut(f32::NAN, MAIN_CAMERA));
        assert!(d.create("".into(), pose(0., 0., 60.)).is_none());
        let id = d.create("Two".into(), pose(0., 0., 60.)).unwrap();
        assert!(d.set_cut(3., id));
        assert!(d.set_cut(3., MAIN_CAMERA));
        assert_eq!(d.cuts.len(), 1);
        assert!(!d.remove_cut_at(f32::NAN));
        assert_eq!(d.camera_at(3.), MAIN_CAMERA);
        assert!(d.remove_cut_at(3.));
        assert!(!d.remove_cut_at(3.));
        assert!(d.delete(id));
        assert!(d.create("Three".into(), pose(0., 0., 60.)).unwrap() > id);
        assert_eq!(
            CameraLens {
                focus_distance: f32::NAN,
                dof_strength: 100.
            }
            .clean(),
            CameraLens {
                focus_distance: 8.,
                dof_strength: 1.
            }
        );
    }
    #[test]
    fn empty_shot_falls_back_to_main_and_cleanup_ignores_dangling_cuts() {
        let mut p = Project::default();
        p.key(pose(0., 3., 50.));
        let id = p.director.create("Two".into(), pose(0., 9., 70.)).unwrap();
        p.camera_keys_mut(id).unwrap().clear();
        assert!(p.director.set_cut(0., id));
        assert_eq!(p.directed_sample(1.).unwrap().camera_id, MAIN_CAMERA);
        p.director.cuts.push(CameraCut {
            t: 4.,
            camera_id: 500,
        });
        p.director.clean();
        assert_eq!(p.director.cuts.len(), 1);
    }
}

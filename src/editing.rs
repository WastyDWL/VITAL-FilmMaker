//! Non-destructive clipboard of timeline keys; offsets are relative to the earliest copied key.
use crate::{
    project::{CameraKey, Project, TransformKey},
    rig::BoneKey,
    timeline::Selection,
};
// f64 keeps integer frame identity exact even for long timelines; compare
// frame indices instead of a seconds epsilon that can span multiple frames.
fn frame(t: f32, fps: u32) -> f64 {
    (t as f64 * fps.max(1) as f64).round()
}
#[derive(Clone, Debug)]
enum Key {
    Camera(u32, CameraKey),
    Actor(u64, TransformKey),
    Bone(u64, usize, String, BoneKey),
}
impl Key {
    fn time(&self) -> f32 {
        match self {
            Self::Camera(_, k) => k.t,
            Self::Actor(_, k) => k.t,
            Self::Bone(_, _, _, k) => k.t,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct KeyClipboard {
    keys: Vec<Key>,
    origin: f32,
}
impl KeyClipboard {
    pub fn capture(p: &Project, selections: &[Selection]) -> Self {
        Self::capture_camera(p, selections, 0)
    }
    pub fn capture_camera(p: &Project, selections: &[Selection], camera_id: u32) -> Self {
        let mut keys = vec![];
        let mut unique = vec![];
        for &sel in selections {
            if unique.contains(&sel) {
                continue;
            }
            unique.push(sel);
            let k = match sel {
                Selection::Camera(j) => p
                    .camera_keys(camera_id)
                    .and_then(|keys| keys.get(j).cloned())
                    .map(|k| Key::Camera(camera_id, k)),
                Selection::ActorKey(i, j) => p.tracks.get(i).and_then(|t| {
                    t.actor_keys
                        .get(j)
                        .cloned()
                        .map(|k| Key::Actor(t.rig.uid, k))
                }),
                Selection::BoneKey(i, c, j) => p.tracks.get(i).and_then(|t| {
                    t.rig.channels.get(c).and_then(|ch| {
                        ch.keys
                            .get(j)
                            .cloned()
                            .map(|k| Key::Bone(t.rig.uid, ch.bone, ch.name.clone(), k))
                    })
                }),
                _ => None,
            };
            if let Some(k) = k {
                keys.push(k)
            }
        }
        let origin = keys
            .iter()
            .map(Key::time)
            .min_by(f32::total_cmp)
            .unwrap_or(0.);
        Self { keys, origin }
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    /// Legacy paste retains each source camera; UI should use paste_into_camera.
    pub fn paste(&self, p: &mut Project, at: f32) -> Result<usize, &'static str> {
        self.paste_impl(p, at, None)
    }
    /// Camera clipboard data is independent of its original track, but actor/bone
    /// keys stay bound to the copied object's UID and bone identity.
    pub fn paste_into_camera(
        &self,
        p: &mut Project,
        at: f32,
        target_camera: u32,
    ) -> Result<usize, &'static str> {
        self.paste_impl(p, at, Some(target_camera))
    }
    fn paste_impl(
        &self,
        p: &mut Project,
        at: f32,
        target_camera: Option<u32>,
    ) -> Result<usize, &'static str> {
        if !at.is_finite() || self.keys.is_empty() || !self.origin.is_finite() {
            return Err("Нет ключей в буфере");
        }
        let fps = p.fps.max(1);
        let at = frame(at, fps) / fps as f64;
        let times: Vec<f32> = self
            .keys
            .iter()
            .map(|k| {
                let time = at + k.time() as f64 - self.origin as f64;
                ((time * fps as f64).round() / fps as f64) as f32
            })
            .collect();
        if times
            .iter()
            .any(|t| !t.is_finite() || *t < 0. || *t > p.duration + 0.0001)
        {
            return Err("Ключи выходят за длительность проекта");
        }
        // Every mutation happens on a draft. This also catches two copied keys
        // that quantize to the same destination frame, not just existing keys.
        let mut q = p.clone();
        for (key, t) in self.keys.iter().zip(times) {
            let same_frame = |other: f32| other.is_finite() && frame(other, fps) == frame(t, fps);
            match key {
                Key::Camera(id, k) => {
                    let mut k = k.clone();
                    k.t = t;
                    let dest = target_camera.unwrap_or(*id);
                    let keys = q.camera_keys_mut(dest).ok_or("Камера назначения удалена")?;
                    if keys.iter().any(|v| same_frame(v.t)) {
                        return Err(
                            "В камере назначения уже есть ключ на этом кадре; вставка отменена",
                        );
                    }
                    keys.push(k);
                    keys.sort_by(|a, b| a.t.total_cmp(&b.t));
                }
                Key::Actor(uid, k) => {
                    let tr = q
                        .tracks
                        .iter_mut()
                        .find(|tr| tr.rig.uid == *uid && tr.actor.is_some())
                        .ok_or("Исходный объект удалён")?;
                    let mut k = k.clone();
                    k.t = t;
                    if tr.actor_keys.iter().any(|v| same_frame(v.t)) {
                        return Err("У объекта уже есть ключ на этом кадре; вставка отменена");
                    }
                    tr.actor_keys.push(k);
                    tr.actor_keys.sort_by(|a, b| a.t.total_cmp(&b.t));
                }
                Key::Bone(uid, bone, name, k) => {
                    let tr = q
                        .tracks
                        .iter_mut()
                        .find(|tr| tr.rig.uid == *uid && tr.actor.is_some())
                        .ok_or("Исходный объект удалён")?;
                    let ch = tr
                        .rig
                        .channels
                        .iter_mut()
                        .find(|ch| ch.bone == *bone && ch.name == *name)
                        .ok_or("Исходная кость удалена")?;
                    let mut k = k.clone();
                    k.t = t;
                    if ch.keys.iter().any(|v| same_frame(v.t)) {
                        return Err("У кости уже есть ключ на этом кадре; вставка отменена");
                    }
                    ch.keys.push(k);
                    ch.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
                }
            }
        }
        *p = q;
        Ok(self.keys.len())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::CameraInterpolation;
    #[test]
    fn copies_relative_offsets_and_rejects_overflow() {
        let mut p = Project::default();
        for t in [1., 3.] {
            p.key(CameraKey {
                t,
                position: [0., 0., 0.],
                forward: [0., 0., 1.],
                hfov_deg: 70.,
                up: None,
                interpolation: CameraInterpolation::Linear,
            });
        }
        let c = KeyClipboard::capture(
            &p,
            &[
                Selection::Camera(0),
                Selection::Camera(1),
                Selection::Camera(0),
            ],
        );
        assert_eq!(c.len(), 2);
        assert_eq!(c.paste(&mut p, 5.), Ok(2));
        assert_eq!(
            p.camera.iter().map(|k| k.t).collect::<Vec<_>>(),
            vec![1., 3., 5., 7.]
        );
        assert!(c.paste(&mut p, 29.).is_err());
        assert_eq!(p.camera.len(), 4);
    }

    fn cam(t: f32, x: f32) -> CameraKey {
        CameraKey {
            t,
            position: [x, 0., 0.],
            forward: [0., 0., 1.],
            hfov_deg: 70.,
            up: None,
            interpolation: CameraInterpolation::Linear,
        }
    }
    #[test]
    fn paste_named_camera_is_explicit_and_atomic_on_collision() {
        let mut p = Project::default();
        p.key(cam(0., 5.));
        let a = p.director.create("A".into(), cam(1., 10.)).unwrap();
        let b = p.director.create("B".into(), cam(0., 50.)).unwrap();
        assert!(p.key_camera(a, cam(3., 20.)));
        assert!(p.key_camera(b, cam(8., 99.)));
        let copied =
            KeyClipboard::capture_camera(&p, &[Selection::Camera(0), Selection::Camera(1)], a);
        let before = serde_json::to_value(&p).unwrap();
        // 6s would succeed but 8s collides. Neither insertion may reach p.
        assert!(copied.paste_into_camera(&mut p, 6., b).is_err());
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
        assert!(copied.paste_into_camera(&mut p, 5., u32::MAX).is_err());
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
        assert_eq!(copied.paste_into_camera(&mut p, 4., b), Ok(2));
        let dst = p.camera_keys(b).unwrap();
        assert_eq!(
            dst.iter().map(|k| k.t).collect::<Vec<_>>(),
            vec![0., 4., 6., 8.]
        );
        assert_eq!(dst[1].position[0], 10.);
        assert_eq!(dst[2].position[0], 20.);
        assert_eq!(p.camera_keys(a).unwrap().len(), 2);
        assert_eq!(p.camera.len(), 1);
        // Clipboard is a value copy; deleting source camera does not invalidate
        // an explicit paste into an existing different camera.
        assert!(p.director.delete(a));
        assert_eq!(copied.paste_into_camera(&mut p, 10., b), Ok(2));
    }
    #[test]
    fn pasted_subframe_keys_cannot_collapse_or_hit_existing_frame() {
        let mut p = Project::default();
        p.fps = 30;
        let a = p.director.create("A".into(), cam(1., 10.)).unwrap();
        assert!(p.key_camera(a, cam(1.005, 20.)));
        let b = p.director.create("B".into(), cam(0., 50.)).unwrap();
        let c = KeyClipboard::capture_camera(&p, &[Selection::Camera(0), Selection::Camera(1)], a);
        let before = serde_json::to_value(&p).unwrap();
        assert!(c.paste_into_camera(&mut p, 5., b).is_err());
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
        let one = KeyClipboard::capture_camera(&p, &[Selection::Camera(0)], a);
        assert!(p.key_camera(b, cam(7.005, 51.)));
        let before = serde_json::to_value(&p).unwrap();
        assert!(one.paste_into_camera(&mut p, 7., b).is_err());
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
    }
}

use crate::asset::{safe_relative, Asset, ClipInfo, Kind};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActorTransform {
    pub position: [f32; 3],
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
    #[serde(default)]
    pub roll: f32,
    pub scale: f32,
}
impl Default for ActorTransform {
    fn default() -> Self {
        Self {
            position: [0.; 3],
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            scale: 1.,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransformKey {
    pub t: f32,
    pub transform: ActorTransform,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnimationSegment {
    pub start: f32,
    pub end: f32,
    pub clip: ClipInfo,
    #[serde(default)]
    pub source_in: f32,
    #[serde(default = "unit_rate")]
    pub rate: f32,
    #[serde(default)]
    pub repeat: bool,
}
fn unit_rate() -> f32 {
    1.
}
impl AnimationSegment {
    pub fn frame_at(&self, t: f32) -> u16 {
        let elapsed = (t - self.start).clamp(0., (self.end - self.start).max(0.));
        let rate = if self.rate.is_finite() && self.rate > 0. {
            self.rate
        } else {
            1.
        };
        let mut source = (self.source_in + elapsed * rate).max(0.);
        if self.repeat {
            let duration = self.clip.duration().max(0.001);
            if t >= self.end && elapsed > 0. {
                source = (source - 0.00001).max(0.);
            }
            source = source.rem_euclid(duration);
        }
        let step = (source * self.clip.fps.max(1) as f32) as u16;
        let step = step.min(self.clip.first.abs_diff(self.clip.last));
        if self.clip.last >= self.clip.first {
            self.clip.first + step
        } else {
            self.clip.first - step
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub kind: Kind,
    pub key: String,
    pub relative: Option<String>,
    pub start: f32,
    pub end: f32,
    #[serde(default)]
    pub actor: Option<ActorTransform>,
    #[serde(default)]
    pub animation: Option<ClipInfo>,
    #[serde(default)]
    pub actor_keys: Vec<TransformKey>,
    #[serde(default)]
    pub segments: Vec<AnimationSegment>,
    #[serde(default)]
    pub rig: crate::rig::Rig,
    #[serde(default)]
    pub audio: Option<crate::audio::AudioClip>,
}
impl Track {
    pub fn insert_clip(&mut self, clip: ClipInfo, t: f32) -> Option<AnimationSegment> {
        if t < self.start || t >= self.end {
            return None;
        }
        let segment = AnimationSegment {
            start: t,
            end: (t + clip.duration()).min(self.end),
            clip: clip.clone(),
            source_in: 0.,
            rate: 1.,
            repeat: false,
        };
        self.segments.retain(|s| (s.start - t).abs() > 0.0001);
        self.segments.push(segment.clone());
        self.segments.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.animation = Some(clip);
        Some(segment)
    }

    pub fn key_actor(&mut self, t: f32) {
        if let Some(transform) = self.actor.clone() {
            self.actor_keys.retain(|k| (k.t - t).abs() > 0.0001);
            self.actor_keys.push(TransformKey { t, transform });
            self.actor_keys.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
    }
    pub fn sample_actor(&self, t: f32) -> Option<ActorTransform> {
        let base = self.actor.as_ref()?;
        let Some(first) = self.actor_keys.first() else {
            return Some(base.clone());
        };
        if t <= first.t {
            return Some(first.transform.clone());
        }
        let last = self.actor_keys.last()?;
        if t >= last.t {
            return Some(last.transform.clone());
        }
        let w = self
            .actor_keys
            .windows(2)
            .find(|w| w[0].t <= t && t <= w[1].t)?;
        let a = &w[0];
        let b = &w[1];
        let u = ((t - a.t) / (b.t - a.t)).clamp(0., 1.);
        let s = u * u * (3. - 2. * u);
        let angle =
            |a: f32, b: f32| (a + ((b - a + 180.).rem_euclid(360.) - 180.) * s).rem_euclid(360.);
        Some(ActorTransform {
            position: std::array::from_fn(|i| {
                a.transform.position[i] + (b.transform.position[i] - a.transform.position[i]) * s
            }),
            yaw: angle(a.transform.yaw, b.transform.yaw),
            pitch: angle(a.transform.pitch, b.transform.pitch),
            roll: angle(a.transform.roll, b.transform.roll),
            scale: a.transform.scale + (b.transform.scale - a.transform.scale) * s,
        })
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CameraInterpolation {
    Linear,
    Ease,
    #[default]
    Smooth,
    Cut,
}
impl CameraInterpolation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Линейно",
            Self::Ease => "Разгон/стоп",
            Self::Smooth => "Кинопролёт",
            Self::Cut => "Склейка",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CameraKey {
    pub t: f32,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub hfov_deg: f32,
    #[serde(default)]
    pub up: Option<[f32; 3]>,
    /// Interpolation from this key to the next.
    #[serde(default)]
    pub interpolation: CameraInterpolation,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub duration: f32,
    /// Explicit timeline boundary. Legacy projects still extend when importing media.
    #[serde(default)]
    pub duration_locked: bool,
    #[serde(default)]
    pub environment: crate::environment::Environment,
    pub fps: u32,
    pub tracks: Vec<Track>,
    pub camera: Vec<CameraKey>,
    #[serde(default)]
    pub native_captures: Vec<crate::bridge::NativePose>,
}
impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            name: "Новая сцена".into(),
            duration: 30.,
            duration_locked: false,
            environment: Default::default(),
            fps: 30,
            tracks: vec![],
            camera: vec![],
            native_captures: vec![],
        }
    }
}
impl Project {
    /// Set only the timeline/export boundary; content outside it remains intact.
    pub fn set_duration(&mut self, seconds: f32) -> io::Result<()> {
        if !seconds.is_finite() || seconds <= 0. || seconds > 3600. {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Длительность должна быть больше 0 и не более 3600 сек.",
            ));
        }
        // Ensure a nonempty frame interval even if the user enters a subframe duration.
        self.duration = seconds.max(1. / self.fps.max(1) as f32);
        self.duration_locked = true;
        Ok(())
    }

    /// Keep a full source track even when it extends beyond a manually locked end.
    pub fn include_time(&mut self, end: f32) {
        if !self.duration_locked && end.is_finite() {
            self.duration = self.duration.max(end.min(36000.));
        }
    }

    pub fn add_audio(&mut self, clip: crate::audio::AudioClip, name: String, t: f32) -> usize {
        let start = t.clamp(0., self.duration);
        let end = (start + (clip.duration - clip.source_in).max(0.01)).min(36000.);
        self.include_time(end);
        let i = self.tracks.len();
        self.tracks.push(Track {
            name,
            kind: Kind::Sound,
            key: format!("audio:{i}"),
            relative: None,
            start,
            end,
            actor: None,
            animation: None,
            actor_keys: vec![],
            segments: vec![],
            rig: Default::default(),
            audio: Some(clip),
        });
        self.ensure_track_ids();
        i
    }

    pub fn ensure_track_ids(&mut self) {
        let mut used = std::collections::HashSet::new();
        let mut next = self
            .tracks
            .iter()
            .map(|t| t.rig.uid)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        for t in &mut self.tracks {
            if t.rig.uid == 0 || !used.insert(t.rig.uid) {
                t.rig.uid = next;
                used.insert(next);
                next = next.saturating_add(1);
            }
        }
        let ids: std::collections::HashSet<_> = self.tracks.iter().map(|t| t.rig.uid).collect();
        for t in &mut self.tracks {
            if t.rig
                .binding
                .as_ref()
                .is_some_and(|b| b.parent_uid == t.rig.uid || !ids.contains(&b.parent_uid))
            {
                if let Some(b) = t.rig.binding.take() {
                    t.actor = Some(b.fallback);
                }
            }
        }
    }
    pub fn remove_track(&mut self, i: usize) -> Option<Track> {
        if i >= self.tracks.len() {
            return None;
        }
        let removed = self.tracks.remove(i);
        for t in &mut self.tracks {
            if t.rig
                .binding
                .as_ref()
                .is_some_and(|b| b.parent_uid == removed.rig.uid)
            {
                if let Some(b) = t.rig.binding.take() {
                    t.actor = Some(b.fallback);
                }
            }
        }
        Some(removed)
    }
    pub fn can_bind(&self, child: usize, parent: usize) -> bool {
        if child == parent
            || self
                .tracks
                .get(child)
                .and_then(|t| t.actor.as_ref())
                .is_none()
            || self
                .tracks
                .get(parent)
                .and_then(|t| t.actor.as_ref())
                .is_none()
        {
            return false;
        }
        let target = self.tracks[child].rig.uid;
        let mut uid = self.tracks[parent].rig.uid;
        if target == 0 || uid == 0 {
            return false;
        }
        for _ in 0..=self.tracks.len() {
            if uid == target {
                return false;
            }
            let Some(t) = self.tracks.iter().find(|t| t.rig.uid == uid) else {
                return false;
            };
            if let Some(b) = &t.rig.binding {
                uid = b.parent_uid
            } else {
                return true;
            }
        }
        false
    }
    pub fn add(&mut self, a: &Asset, t: f32) {
        if a.relative.as_ref().is_some_and(|x| !safe_relative(x)) {
            return;
        }
        self.tracks.push(Track {
            name: a.name.clone(),
            kind: a.kind,
            key: a.key.clone(),
            relative: a.relative.clone(),
            start: t.clamp(0., self.duration),
            end: (t + a.clip.as_ref().map(|x| x.duration()).unwrap_or(5.)).clamp(0., self.duration),
            actor: None,
            animation: None,
            actor_keys: vec![],
            audio: None,
            rig: Default::default(),
            segments: vec![],
        })
    }
    pub fn add_actor(&mut self, a: &Asset, t: f32, transform: ActorTransform) -> usize {
        let i = self.tracks.len();
        self.tracks.push(Track {
            name: a.name.clone(),
            kind: a.kind,
            key: a.key.clone(),
            relative: a.relative.clone(),
            start: t.clamp(0., self.duration),
            end: self.duration,
            actor: Some(transform),
            animation: None,
            actor_keys: vec![],
            audio: None,
            rig: Default::default(),
            segments: vec![],
        });
        self.ensure_track_ids();
        i
    }
    pub fn add_capture(&mut self, data: crate::bridge::NativePose, t: f32) {
        let index = self.native_captures.len();
        self.tracks.push(Track {
            name: format!("SID {} · {} поз (без тайминга)", data.sid, data.distinct),
            kind: Kind::Animation,
            key: format!("capture:{}", index),
            relative: None,
            start: t.clamp(0., self.duration),
            end: t.clamp(0., self.duration),
            actor: None,
            animation: None,
            actor_keys: vec![],
            audio: None,
            rig: Default::default(),
            segments: vec![],
        });
        self.native_captures.push(data);
    }
    pub fn key(&mut self, mut k: CameraKey) {
        if !k.t.is_finite()
            || !k
                .position
                .iter()
                .chain(k.forward.iter())
                .all(|v| v.is_finite())
        {
            return;
        }
        if let Some(old) = self.camera.iter().find(|x| (x.t - k.t).abs() <= 0.0001) {
            k.interpolation = old.interpolation;
        }
        self.camera.retain(|x| (x.t - k.t).abs() > 0.0001);
        self.camera.push(k);
        self.camera.sort_by(|a, b| a.t.total_cmp(&b.t));
    }
    pub fn sample(&self, t: f32) -> Option<CameraKey> {
        let first = self.camera.first()?;
        if t <= first.t {
            return Some(first.clone());
        }
        let last = self.camera.last()?;
        if t >= last.t {
            return Some(last.clone());
        }
        let i = self.camera.partition_point(|k| k.t <= t).saturating_sub(1);
        let a = &self.camera[i];
        let b = &self.camera[i + 1];
        let dt = (b.t - a.t).max(0.0001);
        let u = ((t - a.t) / dt).clamp(0., 1.);
        if a.interpolation == CameraInterpolation::Cut {
            let mut k = a.clone();
            k.t = t;
            return Some(k);
        }
        let prev = i
            .checked_sub(1)
            .map(|j| &self.camera[j])
            .filter(|k| k.interpolation == CameraInterpolation::Smooth);
        let next = self
            .camera
            .get(i + 2)
            .filter(|_| b.interpolation == CameraInterpolation::Smooth);
        // Weighted harmonic tangents keep the spline monotone and C1 through adjacent smooth keys.
        // No component overshoot; unequal key times are accounted for.
        let sample_scalar =
            |av: f32, bv: f32, pv: Option<f32>, nv: Option<f32>| match a.interpolation {
                CameraInterpolation::Linear => av + (bv - av) * u,
                CameraInterpolation::Ease => av + (bv - av) * u * u * (3. - 2. * u),
                CameraInterpolation::Smooth => {
                    let slope = (bv - av) / dt;
                    let tangent = |d0: f32, d1: f32, h0: f32, h1: f32| {
                        if d0 * d1 <= 0. {
                            0.
                        } else {
                            let w1 = 2. * h1 + h0;
                            let w2 = h1 + 2. * h0;
                            (w1 + w2) / (w1 / d0 + w2 / d1)
                        }
                    };
                    let m0 = prev
                        .zip(pv)
                        .map(|(p, v)| {
                            let h = (a.t - p.t).max(0.0001);
                            tangent((av - v) / h, slope, h, dt)
                        })
                        .unwrap_or(0.);
                    let m1 = next
                        .zip(nv)
                        .map(|(n, v)| {
                            let h = (n.t - b.t).max(0.0001);
                            tangent(slope, (v - bv) / h, dt, h)
                        })
                        .unwrap_or(0.);
                    let u2 = u * u;
                    let u3 = u2 * u;
                    ((2. * u3 - 3. * u2 + 1.) * av
                        + (u3 - 2. * u2 + u) * dt * m0
                        + (-2. * u3 + 3. * u2) * bv
                        + (u3 - u2) * dt * m1)
                        .clamp(av.min(bv), av.max(bv))
                }
                CameraInterpolation::Cut => av,
            };
        let p = std::array::from_fn(|j| {
            sample_scalar(
                a.position[j],
                b.position[j],
                prev.map(|k| k.position[j]),
                next.map(|k| k.position[j]),
            )
        });
        let angles = |f: [f32; 3]| {
            let horizontal = (f[0] * f[0] + f[2] * f[2]).sqrt();
            (f[0].atan2(f[2]), f[1].atan2(horizontal))
        };
        let wrap = |delta: f32| {
            (delta + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
        };
        let (yaw0, pitch0) = angles(a.forward);
        let (raw_yaw1, pitch1) = angles(b.forward);
        let yaw1 = yaw0 + wrap(raw_yaw1 - yaw0);
        let yaw = sample_scalar(
            yaw0,
            yaw1,
            prev.map(|k| yaw0 + wrap(angles(k.forward).0 - yaw0)),
            next.map(|k| yaw1 + wrap(angles(k.forward).0 - raw_yaw1)),
        );
        let pitch = sample_scalar(
            pitch0,
            pitch1,
            prev.map(|k| angles(k.forward).1),
            next.map(|k| angles(k.forward).1),
        );
        let f = [
            yaw.sin() * pitch.cos(),
            pitch.sin(),
            yaw.cos() * pitch.cos(),
        ];
        Some(CameraKey {
            t,
            position: p,
            forward: f,
            hfov_deg: sample_scalar(
                a.hfov_deg,
                b.hfov_deg,
                prev.map(|k| k.hfov_deg),
                next.map(|k| k.hfov_deg),
            ),
            up: a.up,
            interpolation: a.interpolation,
        })
    }
    pub fn save(&self, p: &Path) -> io::Result<()> {
        let data = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = p.with_extension("vfs.tmp");
        fs::write(&tmp, data)?;
        fs::rename(tmp, p)
    }
    pub fn load(p: &Path) -> io::Result<Self> {
        if fs::metadata(p)?.len() > 128 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Проект слишком большой",
            ));
        }
        let mut a: Self = serde_json::from_slice(&fs::read(p)?).map_err(io::Error::other)?;
        for capture in &mut a.native_captures {
            *capture = crate::bridge::NativePose::from_bytes(std::mem::take(&mut capture.bytes))?;
        }
        if a.version != 1
            || !a.duration.is_finite()
            || a.duration <= 0.
            || a.duration > 36000.
            || a.tracks.iter().any(|t| {
                t.actor.as_ref().is_some_and(|x| {
                    !x.position
                        .iter()
                        .chain([&x.yaw, &x.pitch, &x.roll, &x.scale])
                        .all(|v| v.is_finite())
                        || !(0.01..=100.).contains(&x.scale)
                })
            })
            || a.tracks
                .iter()
                .any(|t| t.relative.as_ref().is_some_and(|p| !safe_relative(p)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Несовместимый проект",
            ));
        }
        a.camera.sort_by(|a, b| a.t.total_cmp(&b.t));
        for t in &mut a.tracks {
            for c in &mut t.rig.channels {
                c.keys.retain(|k| k.t.is_finite() && k.edit.valid());
                c.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
            }
        }
        a.environment = a.environment.clean();
        a.ensure_track_ids();
        Ok(a)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cam(t: f32, x: f32, yaw: f32, mode: CameraInterpolation) -> CameraKey {
        CameraKey {
            t,
            position: [x, 0., 0.],
            forward: [yaw.to_radians().sin(), 0., yaw.to_radians().cos()],
            hfov_deg: 75.,
            interpolation: mode,
            up: None,
        }
    }
    #[test]
    fn camera_modes_and_shortest_turn() {
        let mut p = Project::default();
        for (t, x, yaw) in [(0., 0., 170.), (2., 2., -170.), (5., 5., -140.)] {
            p.key(cam(t, x, yaw, CameraInterpolation::Smooth));
        }
        let at = p.sample(2.).unwrap();
        assert!((at.position[0] - 2.).abs() < 1e-5);
        let left = (at.position[0] - p.sample(1.999).unwrap().position[0]) / 0.001;
        let right = (p.sample(2.001).unwrap().position[0] - at.position[0]) / 0.001;
        assert!((left - right).abs() < 0.01 && left > 0.9);
        assert!(p.sample(1.).unwrap().forward[2] < -0.98);
        p.camera[0].interpolation = CameraInterpolation::Linear;
        assert!((p.sample(0.5).unwrap().position[0] - 0.5).abs() < 1e-5);
        p.camera[0].interpolation = CameraInterpolation::Ease;
        assert!(p.sample(0.5).unwrap().position[0] < 0.5);
        p.camera[0].interpolation = CameraInterpolation::Cut;
        assert_eq!(p.sample(1.999).unwrap().position[0], 0.);
        assert_eq!(p.sample(2.).unwrap().position[0], 2.);
        let json = r#"{"t":0,"position":[0,0,0],"forward":[0,0,1],"hfov_deg":75}"#;
        assert_eq!(
            serde_json::from_str::<CameraKey>(json)
                .unwrap()
                .interpolation,
            CameraInterpolation::Smooth
        );
    }
    #[test]
    fn sample() {
        let mut p = Project::default();
        p.key(CameraKey {
            t: 0.,
            position: [0., 0., 0.],
            forward: [1., 0., 0.],
            hfov_deg: 70.,
            up: None,
            interpolation: CameraInterpolation::Smooth,
        });
        p.key(CameraKey {
            t: 10.,
            position: [10., 0., 0.],
            forward: [0., 0., 1.],
            hfov_deg: 80.,
            up: None,
            interpolation: CameraInterpolation::Smooth,
        });
        let a = p.sample(5.).unwrap();
        assert_eq!(a.position, [5., 0., 0.]);
        assert_eq!(a.hfov_deg, 75.);
        assert_eq!(p.sample(99.).unwrap().position[0], 10.)
    }
}

#[cfg(test)]
mod transform_tests {
    use super::*;
    #[test]
    fn legacy_actor_transform_defaults_to_upright() {
        let v: ActorTransform =
            serde_json::from_str(r#"{"position":[0,0,0],"yaw":35,"scale":1}"#).unwrap();
        assert_eq!((v.pitch, v.yaw, v.roll), (0., 35., 0.));
    }
    #[test]
    fn interpolate_transform_shortest_yaw() {
        let mut t = Track {
            name: "actor".into(),
            kind: Kind::Sid,
            key: "sid:1".into(),
            relative: None,
            start: 0.,
            end: 10.,
            actor: Some(ActorTransform {
                position: [0., 0., 0.],
                yaw: 350.,
                pitch: 0.,
                roll: 0.,
                scale: 1.,
            }),
            animation: None,
            actor_keys: vec![],
            audio: None,
            rig: Default::default(),
            segments: vec![],
        };
        t.key_actor(0.);
        t.actor = Some(ActorTransform {
            position: [10., 2., 0.],
            yaw: 10.,
            pitch: 0.,
            roll: 0.,
            scale: 2.,
        });
        t.key_actor(10.);
        let m = t.sample_actor(5.).unwrap();
        assert_eq!(m.position, [5., 1., 0.]);
        assert_eq!(m.yaw, 0.);
        assert_eq!(m.scale, 1.5);
    }
}

#[cfg(test)]
mod segment_tests {
    use super::*;
    #[test]
    fn source_clip_frame_and_hold() {
        let c = ClipInfo {
            model_id: 124,
            clip_id: 10,
            first: 360,
            last: 383,
            fps: 40,
            class: 35,
            parts: 0,
            sound: 0,
        };
        let s = AnimationSegment {
            start: 2.,
            end: 2.6,
            clip: c.clone(),
            source_in: 0.,
            rate: 1.,
            repeat: false,
        };
        assert_eq!(s.frame_at(2.), 360);
        assert_eq!(s.frame_at(2.25), 370);
        assert_eq!(s.frame_at(99.), 383);
        let s = AnimationSegment {
            start: 0.,
            end: 0.6,
            source_in: 0.,
            rate: 1.,
            repeat: false,
            clip: ClipInfo {
                first: 383,
                last: 360,
                ..c
            },
        };
        assert_eq!(s.frame_at(1.), 360);
    }
}

#[cfg(test)]
mod duration_tests {
    use super::*;
    use crate::{
        audio::{AudioClip, AudioPath},
        timeline::Snapshot,
    };

    fn test_clip() -> AudioClip {
        AudioClip {
            path: AudioPath::Game("sounds/test.wav".into()),
            duration: 25.,
            source_in: 0.,
            gain: 1.,
            fade_in: 0.,
            fade_out: 0.,
        }
    }

    #[test]
    fn exact_end_hides_without_trimming_and_undo_restores_lock() {
        let mut p = Project::default();
        p.add_audio(test_clip(), "Sound".into(), 5.);
        let key = CameraKey {
            t: 24.,
            position: [0.; 3],
            forward: [0., 0., 1.],
            hfov_deg: 75.,
            interpolation: Default::default(),
            up: None,
        };
        p.key(key);
        let before = Snapshot::take(&p);
        let tracks = serde_json::to_value(&p.tracks).unwrap();
        let camera = serde_json::to_value(&p.camera).unwrap();
        p.set_duration(15.).unwrap();
        assert_eq!(p.duration, 15.);
        assert!(p.duration_locked);
        assert_eq!(serde_json::to_value(&p.tracks).unwrap(), tracks);
        assert_eq!(serde_json::to_value(&p.camera).unwrap(), camera);
        p.add_audio(test_clip(), "New".into(), 12.);
        assert_eq!(p.duration, 15.);
        assert_eq!(p.tracks[1].end, 37.);
        p.include_time(80.);
        assert_eq!(p.duration, 15.);
        p.set_duration(30.).unwrap();
        assert_eq!(p.tracks[0].end, 30.);
        before.restore(&mut p);
        assert!(!p.duration_locked);
        assert_eq!(p.duration, 30.);
        p.include_time(40.);
        assert_eq!(p.duration, 40.);
    }
    #[test]
    fn saved_lock_and_legacy_default() {
        let mut p = Project::default();
        p.set_duration(15.25).unwrap();
        let mut v = serde_json::to_value(&p).unwrap();
        let q: Project = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(q.duration, 15.25);
        assert!(q.duration_locked);
        v.as_object_mut().unwrap().remove("duration_locked");
        let q: Project = serde_json::from_value(v).unwrap();
        assert!(!q.duration_locked);
    }
    #[test]
    fn invalid_duration_leaves_project_unchanged() {
        let mut p = Project::default();
        for t in [f32::NAN, f32::INFINITY, -1., 0., 3601.] {
            assert!(p.set_duration(t).is_err());
            assert_eq!(p.duration, 30.);
            assert!(!p.duration_locked);
        }
        p.set_duration(0.001).unwrap();
        assert_eq!(p.duration, 1. / 30.);
    }
}

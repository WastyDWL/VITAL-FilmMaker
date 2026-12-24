//! Timeline edits operate on real source-time intervals; no media is stretched or recreated.
use crate::{
    asset::Kind,
    project::{AnimationSegment, CameraKey, Project, Track},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Camera(usize),
    ActorKey(usize, usize),
    BoneKey(usize, usize, usize),
    Clip(usize, usize),
    Track(usize),
}
impl Selection {
    pub fn track(self) -> Option<usize> {
        match self {
            Self::Camera(_) => None,
            Self::ActorKey(i, _) | Self::BoneKey(i, _, _) | Self::Clip(i, _) | Self::Track(i) => {
                Some(i)
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Move,
    TrimIn,
    TrimOut,
    StretchIn,
    StretchOut,
}
#[derive(Clone)]
pub struct Snapshot {
    pub duration: f32,
    pub duration_locked: bool,
    pub environment: crate::environment::Environment,
    pub tracks: Vec<Track>,
    pub camera: Vec<CameraKey>,
}
impl Snapshot {
    pub fn take(p: &Project) -> Self {
        Self {
            duration: p.duration,
            duration_locked: p.duration_locked,
            environment: p.environment,
            tracks: p.tracks.clone(),
            camera: p.camera.clone(),
        }
    }
    pub fn restore(self, p: &mut Project) {
        p.duration = self.duration;
        p.duration_locked = self.duration_locked;
        p.environment = self.environment;
        p.tracks = self.tracks;
        p.camera = self.camera;
    }
}
#[derive(Clone, Debug)]
pub struct View {
    pub zoom: f32,
    pub offset: f32,
    pub scroll: usize,
}
impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.,
            offset: 0.,
            scroll: 0,
        }
    }
}
impl View {
    pub fn visible(&self, d: f32) -> f32 {
        d / self.zoom.clamp(1., 64.)
    }
    pub fn at(&self, x: f32, left: f32, width: f32, d: f32) -> f32 {
        (self.offset + (x - left) / width.max(1.) * self.visible(d)).clamp(0., d)
    }
    pub fn x(&self, t: f32, left: f32, width: f32, d: f32) -> f32 {
        left + (t - self.offset) / self.visible(d).max(0.001) * width
    }
    pub fn pan(&mut self, seconds: f32, d: f32) {
        self.offset = (self.offset + seconds).clamp(0., (d - self.visible(d)).max(0.));
    }
    pub fn thumb(&self, width: f32, d: f32) -> (f32, f32) {
        let w = (width * self.visible(d) / d.max(0.001)).clamp(20f32.min(width), width);
        let travel = (width - w).max(0.);
        let max = (d - self.visible(d)).max(0.001);
        (travel * (self.offset / max).clamp(0., 1.), w)
    }
    pub fn move_thumb(&mut self, pixel: f32, width: f32, d: f32) {
        let (_, w) = self.thumb(width, d);
        let travel = width - w;
        self.offset = if travel > 0. {
            (pixel / travel).clamp(0., 1.) * (d - self.visible(d)).max(0.)
        } else {
            0.
        };
    }
    pub fn zoom_at(&mut self, ratio: f32, fraction: f32, d: f32) {
        let f = fraction.clamp(0., 1.);
        let at = self.offset + f * self.visible(d);
        self.zoom = (self.zoom * ratio).clamp(1., 64.);
        self.offset = (at - f * self.visible(d)).clamp(0., (d - self.visible(d)).max(0.));
    }
}
fn snap(t: f32, fps: u32) -> f32 {
    (t * fps.max(1) as f32).round() / fps.max(1) as f32
}
fn minframe(fps: u32) -> f32 {
    1. / fps.max(1) as f32
}
fn clamp(v: f32, a: f32, b: f32) -> f32 {
    v.clamp(a, b.max(a))
}
fn locked(t: &Track) -> bool {
    matches!(t.kind, Kind::Cell | Kind::Level)
}
pub struct Drag {
    pub sel: Selection,
    pub mode: Mode,
    pub origin: f32,
    pub before: Snapshot,
    pub changed: bool,
}
impl Drag {
    pub fn new(p: &Project, sel: Selection, mode: Mode, origin: f32) -> Self {
        Self {
            sel,
            mode,
            origin,
            before: Snapshot::take(p),
            changed: false,
        }
    }
    pub fn apply(&mut self, p: &mut Project, now: f32) {
        let delta = snap(now - self.origin, p.fps);
        self.changed = false;
        let step = minframe(p.fps);
        match self.sel {
            Selection::Camera(i) => {
                if let Some(old) = self.before.camera.get(i) {
                    let lo = if i > 0 {
                        self.before.camera[i - 1].t + step
                    } else {
                        0.
                    };
                    let hi = self
                        .before
                        .camera
                        .get(i + 1)
                        .map(|k| k.t - step)
                        .unwrap_or(p.duration);
                    let t = clamp(old.t + delta, lo, hi);
                    if let Some(k) = p.camera.get_mut(i) {
                        k.t = t;
                        self.changed = (old.t - t).abs() > 1e-5
                    }
                }
            }
            Selection::ActorKey(i, j) => {
                if let (Some(old), Some(t)) = (self.before.tracks.get(i), p.tracks.get_mut(i)) {
                    if let Some(k) = old.actor_keys.get(j) {
                        let lo = if j > 0 {
                            old.actor_keys[j - 1].t + step
                        } else {
                            old.start
                        };
                        let hi = old
                            .actor_keys
                            .get(j + 1)
                            .map(|k| k.t - step)
                            .unwrap_or(old.end);
                        let at = clamp(k.t + delta, lo, hi);
                        t.actor_keys[j].t = at;
                        self.changed = (k.t - at).abs() > 1e-5
                    }
                }
            }
            Selection::BoneKey(i, c, k) => {
                if let (Some(old), Some(t)) = (self.before.tracks.get(i), p.tracks.get_mut(i)) {
                    if let Some(keys) = old.rig.channels.get(c).map(|c| &c.keys) {
                        if let Some(key) = keys.get(k) {
                            let lo = if k > 0 {
                                keys[k - 1].t + step
                            } else {
                                old.start
                            };
                            let hi = keys.get(k + 1).map(|k| k.t - step).unwrap_or(old.end);
                            let at = clamp(key.t + delta, lo, hi);
                            t.rig.channels[c].keys[k].t = at;
                            self.changed = (at - key.t).abs() > 1e-5;
                        }
                    }
                }
            }
            Selection::Clip(i, j) => {
                if let (Some(old), Some(t)) = (self.before.tracks.get(i), p.tracks.get_mut(i)) {
                    if let Some(s) = old.segments.get(j) {
                        let mut v = s.clone();
                        let duration = (s.end - s.start).max(0.001);
                        let min = step.min(duration).min(s.clip.duration());
                        match self.mode {
                            Mode::Move => {
                                v.start = clamp(s.start + delta, old.start, old.end - duration);
                                v.end = v.start + duration
                            }
                            Mode::TrimIn => {
                                v.start = clamp(
                                    s.start + delta,
                                    old.start.max(s.start - s.source_in / s.rate.max(0.001)),
                                    s.end - min,
                                );
                                v.source_in = (s.source_in + (v.start - s.start) * s.rate).max(0.);
                            }
                            Mode::TrimOut => {
                                v.end = clamp(s.end + delta, s.start + min, old.end);
                                v.repeat = s.repeat
                                    || (v.source_in + (v.end - v.start) * v.rate
                                        > s.clip.duration() + 0.0001);
                                if v.source_in + (v.end - v.start) * v.rate
                                    <= s.clip.duration() + 0.0001
                                {
                                    v.repeat = false;
                                }
                            }
                            Mode::StretchIn => {
                                v.start = clamp(s.start + delta, old.start, s.end - min);
                                v.rate = (duration * s.rate / (v.end - v.start).max(0.001))
                                    .clamp(0.001, 100.);
                            }
                            Mode::StretchOut => {
                                v.end = clamp(s.end + delta, s.start + min, old.end);
                                v.rate = (duration * s.rate / (v.end - v.start).max(0.001))
                                    .clamp(0.001, 100.);
                            }
                        }
                        self.changed = (s.start - v.start).abs() > 1e-5
                            || (s.end - v.end).abs() > 1e-5
                            || (s.source_in - v.source_in).abs() > 1e-5
                            || (s.rate - v.rate).abs() > 1e-5
                            || s.repeat != v.repeat;
                        t.segments[j] = v;
                    }
                }
            }
            Selection::Track(i) => {
                if let (Some(old), Some(t)) = (self.before.tracks.get(i), p.tracks.get_mut(i)) {
                    if locked(old) {
                        return;
                    }
                    let mut v = old.clone();
                    let duration = (old.end - old.start).max(step);
                    match self.mode {
                        Mode::Move => {
                            v.start = clamp(old.start + delta, 0., p.duration - duration);
                            let d = v.start - old.start;
                            v.end = (old.end + d).min(p.duration);
                            for s in &mut v.segments {
                                s.start += d;
                                s.end += d;
                            }
                            for k in &mut v.actor_keys {
                                k.t += d;
                            }
                            for c in &mut v.rig.channels {
                                for k in &mut c.keys {
                                    k.t += d;
                                }
                            }
                        }
                        Mode::TrimIn | Mode::StretchIn => {
                            v.start = clamp(old.start + delta, 0., old.end - step)
                        }
                        Mode::TrimOut | Mode::StretchOut => {
                            v.end = clamp(old.end + delta, old.start + step, p.duration)
                        }
                    }
                    if let (Some(original), Some(audio)) = (&old.audio, &mut v.audio) {
                        match self.mode {
                            Mode::TrimIn | Mode::StretchIn => {
                                v.start =
                                    clamp(v.start, old.start - original.source_in, old.end - step);
                                audio.source_in = (original.source_in + v.start - old.start)
                                    .clamp(0., original.duration);
                            }
                            Mode::TrimOut | Mode::StretchOut => {
                                v.end = v.end.min(
                                    v.start + (original.duration - original.source_in).max(step),
                                );
                            }
                            _ => {}
                        }
                    }
                    self.changed =
                        (v.start - old.start).abs() > 1e-5 || (v.end - old.end).abs() > 1e-5;
                    *t = v;
                }
            }
        }
    }
    pub fn finish(self, p: &mut Project) -> Selection {
        match self.sel {
            Selection::Clip(i, j) => {
                let t = &mut p.tracks[i];
                let key = t.segments[j].start;
                let id = t.segments[j].clip.clip_id;
                t.segments.sort_by(|a, b| a.start.total_cmp(&b.start));
                Selection::Clip(
                    i,
                    t.segments
                        .iter()
                        .position(|s| s.start == key && s.clip.clip_id == id)
                        .unwrap_or(j),
                )
            }
            x => x,
        }
    }
}
pub fn delete(p: &mut Project, s: Selection) -> bool {
    match s {
        Selection::Camera(j) => {
            if j >= p.camera.len() {
                return false;
            }
            p.camera.remove(j);
            true
        }
        Selection::ActorKey(i, j) => {
            let Some(t) = p.tracks.get_mut(i) else {
                return false;
            };
            if j >= t.actor_keys.len() {
                return false;
            }
            t.actor_keys.remove(j);
            true
        }
        Selection::BoneKey(i, c, k) => {
            let Some(ch) = p.tracks.get_mut(i).and_then(|t| t.rig.channels.get_mut(c)) else {
                return false;
            };
            if k >= ch.keys.len() {
                return false;
            }
            ch.keys.remove(k);
            true
        }
        Selection::Clip(i, j) => {
            let Some(t) = p.tracks.get_mut(i) else {
                return false;
            };
            if j >= t.segments.len() {
                return false;
            }
            t.segments.remove(j);
            t.animation = t.segments.last().map(|s| s.clip.clone());
            true
        }
        Selection::Track(i) => {
            if p.tracks.get(i).is_none_or(locked) {
                return false;
            }
            p.remove_track(i);
            true
        }
    }
}
pub fn split(p: &mut Project, s: Selection, at: f32) -> Option<Selection> {
    let i = s.track()?;
    let t = p.tracks.get_mut(i)?;
    let at = snap(at, p.fps);
    let j = match s {
        Selection::Clip(_, j) => j,
        _ => t
            .segments
            .iter()
            .rposition(|s| s.start < at && at < s.end)?,
    };
    let v = t.segments.get(j)?.clone();
    let step = minframe(p.fps);
    if at <= v.start + step * 0.4 || at >= v.end - step * 0.4 {
        return None;
    }
    let left = AnimationSegment {
        end: at,
        ..v.clone()
    };
    let right = AnimationSegment {
        start: at,
        source_in: v.source_in + (at - v.start) * v.rate,
        ..v
    };
    t.segments[j] = left;
    t.segments.insert(j + 1, right);
    Some(Selection::Clip(i, j + 1))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{asset::ClipInfo, project::ActorTransform};
    fn scene() -> Project {
        let mut p = Project::default();
        p.tracks.push(Track {
            name: "actor".into(),
            kind: Kind::Sid,
            key: "sid:1".into(),
            relative: None,
            start: 0.,
            end: 30.,
            actor: Some(ActorTransform::default()),
            animation: None,
            actor_keys: vec![],
            audio: None,
            rig: Default::default(),
            segments: vec![AnimationSegment {
                start: 5.,
                end: 9.,
                clip: ClipInfo {
                    model_id: 1,
                    clip_id: 1,
                    first: 0,
                    last: 119,
                    fps: 30,
                    class: 0,
                    parts: 0,
                    sound: 0,
                },
                source_in: 0.,
                rate: 1.,
                repeat: false,
            }],
        });
        p
    }
    #[test]
    fn move_and_trim_preserve_source() {
        let mut p = scene();
        let mut d = Drag::new(&p, Selection::Clip(0, 0), Mode::Move, 5.);
        d.apply(&mut p, 7.);
        assert_eq!(p.tracks[0].segments[0].start, 7.);
        assert_eq!(p.tracks[0].segments[0].end, 11.);
        assert_eq!(p.tracks[0].segments[0].source_in, 0.);
        let mut d = Drag::new(&p, Selection::Clip(0, 0), Mode::TrimIn, 7.);
        d.apply(&mut p, 8.);
        assert_eq!(p.tracks[0].segments[0].source_in, 1.);
        assert_eq!(p.tracks[0].segments[0].frame_at(8.), 30);
        let mut d = Drag::new(&p, Selection::Clip(0, 0), Mode::TrimOut, 11.);
        d.apply(&mut p, 9.);
        assert_eq!(p.tracks[0].segments[0].frame_at(20.), 60);
    }
    #[test]
    fn repeat_and_speed_preserve_original_frames() {
        let mut p = scene();
        let mut d = Drag::new(&p, Selection::Clip(0, 0), Mode::TrimOut, 9.);
        d.apply(&mut p, 13.);
        let s = &p.tracks[0].segments[0];
        assert_eq!(s.end, 13.);
        assert!(s.repeat);
        assert_eq!(s.frame_at(9.), 0);
        assert_eq!(s.frame_at(10.), 30);
        assert_eq!(s.frame_at(13.1), 119);
        let mut p = scene();
        let mut d = Drag::new(&p, Selection::Clip(0, 0), Mode::StretchOut, 9.);
        d.apply(&mut p, 13.);
        let s = &p.tracks[0].segments[0];
        assert!(!s.repeat);
        assert_eq!(s.rate, 0.5);
        assert_eq!(s.frame_at(9.), 60);
        assert_eq!(s.frame_at(13.), 119);
        let s2 = split(&mut p, Selection::Clip(0, 0), 9.).unwrap();
        assert_eq!(p.tracks[0].segments[1].source_in, 2.);
        assert_eq!(p.tracks[0].segments[1].frame_at(11.), 90);
        assert_eq!(s2, Selection::Clip(0, 1));
    }
    #[test]
    fn split_and_delete() {
        let mut p = scene();
        let s = split(&mut p, Selection::Clip(0, 0), 7.).unwrap();
        assert_eq!(p.tracks[0].segments[1].source_in, 2.);
        assert_eq!(p.tracks[0].segments[1].frame_at(7.), 60);
        assert!(delete(&mut p, s));
        assert_eq!(p.tracks[0].segments.len(), 1);
    }
    #[test]
    fn zoom_keeps_pointer_time() {
        let mut v = View::default();
        let a = v.at(250., 0., 1000., 30.);
        v.zoom_at(2., 0.25, 30.);
        assert!((v.at(250., 0., 1000., 30.) - a).abs() < 0.001);
    }
}

#[cfg(test)]
mod scrolling_tests {
    use super::*;
    #[test]
    fn scrollbar_reaches_ends_and_zoom_clamps() {
        let mut v = View::default();
        v.zoom = 4.;
        v.move_thumb(75., 100., 40.);
        assert_eq!(v.offset, 30.);
        v.pan(-10., 40.);
        assert_eq!(v.offset, 20.);
        let (x, w) = v.thumb(100., 40.);
        assert_eq!((x, w), (50., 25.));
        v.move_thumb(-5., 100., 40.);
        assert_eq!(v.offset, 0.);
        v.zoom = 1.;
        v.move_thumb(80., 100., 40.);
        assert_eq!(v.offset, 0.);
    }
}

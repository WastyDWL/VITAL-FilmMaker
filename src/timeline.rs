//! Timeline edits operate on real source-time intervals; no media is stretched or recreated.
use crate::{
    asset::Kind,
    project::{AnimationSegment, Project, Track},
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
pub struct Snapshot(Project);
impl std::ops::Deref for Snapshot {
    type Target = Project;
    fn deref(&self) -> &Project {
        &self.0
    }
}
impl Snapshot {
    pub fn take(p: &Project) -> Self {
        Self(p.clone())
    }
    pub fn restore(self, p: &mut Project) {
        let next_uid = p.next_track_uid.max(self.0.next_track_uid);
        *p = self.0;
        // Undo removes authored objects, not their allocated identities.
        p.next_track_uid = next_uid;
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
/// Keep the selected key index stable, including legacy imported keys that
/// are closer together than one current project frame. Never cross neighbours.
fn move_key_time(
    old: f32,
    delta: f32,
    prev: Option<f32>,
    next: Option<f32>,
    start: f32,
    end: f32,
    fps: u32,
) -> f32 {
    if !old.is_finite() || !delta.is_finite() || delta == 0. {
        return old;
    }
    let step = minframe(fps);
    let lo = prev
        .map(|v| v + step.min((old - v).max(0.)))
        .unwrap_or(start)
        .max(start)
        .min(old);
    let hi = next
        .map(|v| v - step.min((v - old).max(0.)))
        .unwrap_or(end)
        .min(end)
        .max(old);
    // lo <= old <= hi, including keys intentionally outside a trimmed duration.
    snap(old + delta, fps).clamp(lo, hi)
}
fn frame_index(t: f32, fps: u32) -> f64 {
    (t as f64 * fps.max(1) as f64).round()
}
/// A playhead-based deletion selects only the nearest key on that exact frame.
pub fn camera_key_near(p: &Project, camera_id: u32, at: f32) -> Option<usize> {
    if !at.is_finite() {
        return None;
    }
    let target = frame_index(at, p.fps);
    p.camera_keys(camera_id)?
        .iter()
        .enumerate()
        .filter(|(_, k)| k.t.is_finite() && frame_index(k.t, p.fps) == target)
        .min_by(|(_, a), (_, b)| (a.t - at).abs().total_cmp(&(b.t - at).abs()))
        .map(|(i, _)| i)
}
pub fn delete_camera_key_at(p: &mut Project, camera_id: u32, at: f32) -> bool {
    let Some(i) = camera_key_near(p, camera_id, at) else {
        return false;
    };
    delete_camera(p, Selection::Camera(i), camera_id)
}
/// Cut markers are deliberately separate from key selections.
pub fn remove_cut(p: &mut Project, index: usize) -> bool {
    if index >= p.director.cuts.len() {
        return false;
    }
    p.director.cuts.remove(index);
    true
}
/// Return the moved cut's new sorted index. Refuse occupied destination frames;
/// unlike adding/replacing a cut, dragging must never overwrite another cut.
pub fn move_cut(p: &mut Project, index: usize, at: f32) -> Result<usize, &'static str> {
    if !at.is_finite() || at < 0. || at > p.duration {
        return Err("Склейка выходит за длительность проекта");
    }
    let t = snap(at, p.fps);
    if t > p.duration + 0.0001 {
        return Err("Склейка выходит за длительность проекта");
    }
    let cut = *p.director.cuts.get(index).ok_or("Склейка не выбрана")?;
    let target = frame_index(t, p.fps);
    if p.director
        .cuts
        .iter()
        .enumerate()
        .any(|(i, c)| i != index && frame_index(c.t, p.fps) == target)
    {
        return Err("На этом кадре уже есть склейка");
    }
    p.director.cuts.remove(index);
    let new_index = p.director.cuts.partition_point(|c| c.t < t);
    p.director
        .cuts
        .insert(new_index, crate::camera_shots::CameraCut { t, ..cut });
    Ok(new_index)
}
/// Validate the entire selection then remove in descending index order, so
/// deleting a key never shifts the index of another selected key.
pub fn delete_selected_keys(
    p: &mut Project,
    selections: &[Selection],
    camera_id: u32,
) -> Result<usize, &'static str> {
    let mut list = Vec::new();
    for &sel in selections {
        if list.contains(&sel) {
            continue;
        }
        let exists = match sel {
            Selection::Camera(j) => p.camera_keys(camera_id).and_then(|v| v.get(j)).is_some(),
            Selection::ActorKey(i, j) => {
                p.tracks.get(i).and_then(|t| t.actor_keys.get(j)).is_some()
            }
            Selection::BoneKey(i, c, j) => p
                .tracks
                .get(i)
                .and_then(|t| t.rig.channels.get(c))
                .and_then(|ch| ch.keys.get(j))
                .is_some(),
            _ => false,
        };
        if !exists {
            return Err("Выделение ключей устарело; выберите их заново");
        }
        list.push(sel);
    }
    list.sort_by_key(|s| match *s {
        Selection::Camera(j) => (0, 0, 0, j),
        Selection::ActorKey(i, j) => (1, i, 0, j),
        Selection::BoneKey(i, c, j) => (2, i, c, j),
        _ => unreachable!(),
    });
    let count = list.len();
    for sel in list.into_iter().rev() {
        let deleted = delete_camera(p, sel, camera_id);
        debug_assert!(deleted);
    }
    Ok(count)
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
    pub camera_id: u32,
}
impl Drag {
    pub fn new(p: &Project, sel: Selection, mode: Mode, origin: f32) -> Self {
        Self {
            sel,
            mode,
            origin,
            before: Snapshot::take(p),
            changed: false,
            camera_id: 0,
        }
    }
    pub fn apply(&mut self, p: &mut Project, now: f32) {
        if !now.is_finite() || !self.origin.is_finite() {
            return;
        }
        let delta = snap(now - self.origin, p.fps);
        self.changed = false;
        let step = minframe(p.fps);
        match self.sel {
            Selection::Camera(i) => {
                let Some(keys) = self.before.camera_keys(self.camera_id) else {
                    return;
                };
                if let Some(old) = keys.get(i) {
                    let t = move_key_time(
                        old.t,
                        delta,
                        i.checked_sub(1).map(|j| keys[j].t),
                        keys.get(i + 1).map(|k| k.t),
                        0.,
                        p.duration,
                        p.fps,
                    );
                    if let Some(k) = p.camera_keys_mut(self.camera_id).and_then(|v| v.get_mut(i)) {
                        k.t = t;
                        self.changed = (old.t - t).abs() > 1e-5
                    }
                }
            }
            Selection::ActorKey(i, j) => {
                if let (Some(old), Some(t)) = (self.before.tracks.get(i), p.tracks.get_mut(i)) {
                    if old.rig.uid != t.rig.uid {
                        return;
                    }
                    if let (Some(k), Some(target)) =
                        (old.actor_keys.get(j), t.actor_keys.get_mut(j))
                    {
                        let at = move_key_time(
                            k.t,
                            delta,
                            j.checked_sub(1).map(|i| old.actor_keys[i].t),
                            old.actor_keys.get(j + 1).map(|k| k.t),
                            old.start,
                            old.end,
                            p.fps,
                        );
                        target.t = at;
                        self.changed = (k.t - at).abs() > 1e-5;
                    }
                }
            }
            Selection::BoneKey(i, c, k) => {
                if let (Some(old), Some(t)) = (self.before.tracks.get(i), p.tracks.get_mut(i)) {
                    if old.rig.uid != t.rig.uid {
                        return;
                    }
                    if let (Some(before), Some(target)) =
                        (old.rig.channels.get(c), t.rig.channels.get_mut(c))
                    {
                        if before.bone != target.bone || before.name != target.name {
                            return;
                        }
                        let keys = &before.keys;
                        if let (Some(key), Some(dest)) = (keys.get(k), target.keys.get_mut(k)) {
                            let at = move_key_time(
                                key.t,
                                delta,
                                k.checked_sub(1).map(|i| keys[i].t),
                                keys.get(k + 1).map(|k| k.t),
                                old.start,
                                old.end,
                                p.fps,
                            );
                            dest.t = at;
                            self.changed = (key.t - at).abs() > 1e-5;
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
                let Some(t) = p.tracks.get_mut(i) else {
                    return self.sel;
                };
                let Some(selected) = t.segments.get(j) else {
                    return self.sel;
                };
                let key = selected.start;
                // Rust's stable sort preserves original index order for equal
                // start times; rank the exact selected occurrence, even if a
                // duplicate clip ID/time is already present.
                let rank = t
                    .segments
                    .iter()
                    .enumerate()
                    .filter(|(n, s)| {
                        let ord = s.start.total_cmp(&key);
                        ord.is_lt() || (ord.is_eq() && *n < j)
                    })
                    .count();
                t.segments.sort_by(|a, b| a.start.total_cmp(&b.start));
                Selection::Clip(i, rank)
            }
            x => x,
        }
    }
}
pub fn delete(p: &mut Project, s: Selection) -> bool {
    delete_camera(p, s, 0)
}
pub fn delete_camera(p: &mut Project, s: Selection, camera_id: u32) -> bool {
    match s {
        Selection::Camera(j) => {
            let Some(keys) = p.camera_keys_mut(camera_id) else {
                return false;
            };
            if j >= keys.len() {
                return false;
            }
            keys.remove(j);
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
    fn cam(t: f32, x: f32) -> crate::project::CameraKey {
        crate::project::CameraKey {
            t,
            position: [x, 0., 0.],
            forward: [0., 0., 1.],
            hfov_deg: 70.,
            ..Default::default()
        }
    }
    #[test]
    fn exact_named_camera_deletion_preserves_adjacent_frames() {
        let mut p = Project::default();
        p.fps = 30;
        p.key(cam(1., 99.));
        let id = p
            .director
            .create("Second".into(), cam(29. / 30., 1.))
            .unwrap();
        p.key_camera(id, cam(1., 2.));
        p.key_camera(id, cam(31. / 30., 3.));
        assert!(delete_camera_key_at(&mut p, id, 1.001));
        let keys = p.camera_keys(id).unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].position[0], 1.);
        assert_eq!(keys[1].position[0], 3.);
        assert_eq!(p.camera.len(), 1);
        assert!(!delete_camera_key_at(&mut p, id, 1.));
    }
    #[test]
    fn close_subframe_drag_stays_ordered_and_keeps_selected_identity() {
        let mut p = Project::default();
        let id = p.director.create("Second".into(), cam(1., 1.)).unwrap();
        p.key_camera(id, cam(1.005, 2.));
        p.key_camera(id, cam(1.01, 3.));
        let mut drag = Drag::new(&p, Selection::Camera(1), Mode::Move, 1.005);
        drag.camera_id = id;
        drag.apply(&mut p, 2.);
        let keys = p.camera_keys(id).unwrap();
        assert_eq!(keys[1].t, 1.005);
        assert!(keys.windows(2).all(|w| w[0].t < w[1].t));
        assert_eq!(drag.finish(&mut p), Selection::Camera(1));
        assert_eq!(p.camera_keys(id).unwrap()[1].position[0], 2.);
    }
    #[test]
    fn cut_moves_reject_occupied_frames_and_keep_camera() {
        let mut p = Project::default();
        let a = p.director.create("A".into(), cam(0., 1.)).unwrap();
        let b = p.director.create("B".into(), cam(0., 2.)).unwrap();
        assert!(p.director.set_cut(1., a));
        assert!(p.director.set_cut(3., b));
        let before = p.director.cuts.clone();
        assert!(move_cut(&mut p, 0, 3.01).is_err());
        assert_eq!(p.director.cuts, before);
        assert_eq!(move_cut(&mut p, 0, 4.01), Ok(1));
        assert_eq!(p.director.cuts[1].camera_id, a);
        assert_eq!(p.director.cuts[1].t, 4.);
        assert!(remove_cut(&mut p, 0));
        assert_eq!(p.director.cuts.len(), 1);
        assert_eq!(p.director.cuts[0].camera_id, a);
    }
    #[test]
    fn undo_redo_preserve_track_uid_high_water_mark() {
        let mut p = Project::default();
        p.next_track_uid = 9;
        let before = Snapshot::take(&p);
        p.next_track_uid = 12;
        let after = Snapshot::take(&p);
        before.restore(&mut p);
        assert_eq!(p.next_track_uid, 12);
        p.next_track_uid = 15;
        after.restore(&mut p);
        assert_eq!(p.next_track_uid, 15);
    }
    #[test]
    fn multiple_key_deletion_is_validated_and_stable() {
        let mut p = Project::default();
        let a = p.director.create("A".into(), cam(1., 1.)).unwrap();
        p.key_camera(a, cam(2., 2.));
        p.key_camera(a, cam(3., 3.));
        let before = serde_json::to_value(&p).unwrap();
        assert!(
            delete_selected_keys(&mut p, &[Selection::Camera(0), Selection::Camera(42)], a)
                .is_err()
        );
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
        assert_eq!(
            delete_selected_keys(
                &mut p,
                &[
                    Selection::Camera(0),
                    Selection::Camera(2),
                    Selection::Camera(0)
                ],
                a
            ),
            Ok(2)
        );
        let v = p.camera_keys(a).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].t, 2.);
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

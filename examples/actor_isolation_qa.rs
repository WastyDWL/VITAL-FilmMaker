//! Hidden GPU isolation test: duplicate original RF2 resources must never share actor pose state.
use std::ptr::{null, null_mut};
use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{self, ActorModel},
    movie,
    project::{ActorTransform, Project},
    renderer::Renderer,
    rig::{BoneEdit, ConstraintTarget, LookAt},
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_numerics::Matrix4x4;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn matrix(m: Matrix4x4) -> [f32; 16] {
    [
        m.M11, m.M12, m.M13, m.M14, m.M21, m.M22, m.M23, m.M24, m.M31, m.M32, m.M33, m.M34, m.M41,
        m.M42, m.M43, m.M44,
    ]
}
fn pose(r: &Renderer, id: usize) -> Vec<[f32; 16]> {
    (0..r.bones(id).len())
        .map(|b| matrix(r.bone_matrix(id, b).unwrap()))
        .collect()
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn pixel_change(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .filter(|(a, b)| a[..3] != b[..3])
        .count()
}
fn main() {
    unsafe {
        let game = GameRoot::detect().unwrap();
        let cat = Catalog::load(&game).unwrap();
        let scene = world::load_level(&game, "lev/RDTONOTH.LV2").unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Native duplicate actors hidden QA").as_ptr(),
            WS_POPUP,
            0,
            0,
            480,
            270,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let mut r = Renderer::new(DxHwnd(hwnd), 480, 270, &scene).unwrap();
        r.preview_effects = false;
        r.use_game_light = false;
        let asset = cat
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == "sid:1578")
            .expect("original SDK CIA actor");
        let source = model::source(asset).unwrap();
        let clip = cat
            .assets
            .iter()
            .filter_map(|a| a.clip.as_ref())
            .find(|c| c.model_id == 124 && c.clip_id == 18)
            .unwrap()
            .clone();
        let mut p = Project::default();
        p.set_duration(4.).unwrap();
        let pos = r.spawn_point();
        let a = p.add_actor(
            asset,
            0.,
            ActorTransform {
                position: add(pos, [150., 0., 0.]),
                ..Default::default()
            },
        );
        let b = p.add_actor(
            asset,
            0.,
            ActorTransform {
                position: pos,
                ..Default::default()
            },
        );
        assert_ne!(a, b);
        let uid_a = p.tracks[a].rig.uid;
        let uid_b = p.tracks[b].rig.uid;
        assert_ne!(uid_a, uid_b);
        assert_ne!(uid_a, 0);
        assert_ne!(uid_b, 0);
        assert_eq!(p.tracks[a].key, p.tracks[b].key);
        for id in [a, b] {
            let model = ActorModel::load(&game, source.clone()).unwrap();
            let t = &mut p.tracks[id];
            t.insert_clip(clip.clone(), 0.).unwrap();
            r.add_actor(
                id,
                model,
                t.actor.clone().unwrap(),
                0.,
                4.,
                Some(clip.clone()),
            )
            .unwrap();
            r.sync_track(id, t);
        }
        r.set_time(0.).unwrap();
        r.focus_actor(b);
        r.camera.distance = 4.5;
        r.camera.pitch = 0.1;
        let camera = r.camera.clone();
        let mut target = r.movie_target(480, 270).unwrap();
        let info = r.bones(a);
        assert_eq!(info, r.bones(b));
        let hand = info
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().replace(' ', "").ends_with("rhand"))
            .unwrap();
        let pelvis = info
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().contains("pelvis"))
            .unwrap();
        let times = [0.1, 0.3, 0.6];
        let mut before = vec![];
        for time in times {
            movie::sample_pose(&mut r, &p, time, &camera).unwrap();
            before.push((
                pose(&r, a),
                pose(&r, b),
                r.preview_frame(&mut target).unwrap(),
                r.actor_visible_triangles(b).unwrap(),
            ));
        }
        // Only actor A receives keyframe edits, changed transform and another clip rate.
        p.tracks[a].rig.key(
            pelvis,
            &info[pelvis].0,
            0.,
            BoneEdit {
                rotation: [25., 15., -10.],
                translation: [0., 0.1, 0.],
            },
        );
        p.tracks[a].rig.key(
            hand,
            &info[hand].0,
            0.,
            BoneEdit {
                rotation: [70., 0., 0.],
                translation: [0.1, 0., 0.],
            },
        );
        p.tracks[a].key_actor(0.);
        {
            let t = p.tracks[a].actor.as_mut().unwrap();
            t.position = add(t.position, [1.5, 0., 0.]);
            t.yaw = 45.;
        }
        p.tracks[a].key_actor(1.);
        p.tracks[a].segments[0].rate = 0.6;
        r.sync_track(a, &p.tracks[a]);
        assert!(p.tracks[b].rig.channels.is_empty());
        r.selected = Some(a);
        for (i, time) in times.into_iter().enumerate() {
            movie::sample_pose(&mut r, &p, time, &camera).unwrap();
            assert_ne!(pose(&r, a), before[i].0, "test did not modify actor A");
            assert_eq!(pose(&r, b), before[i].1, "actor B bones coupled to A");
            assert_eq!(r.actor_visible_triangles(b).unwrap(), before[i].3);
            let image = r.preview_frame(&mut target).unwrap();
            assert_eq!(
                image, before[i].2,
                "isolated view of B changed: possible shared vertex buffer"
            );
        }
        // Positive image control: edit actor B itself, compare same camera/time. Ensures the
        // previous GPU equality checked visible actor geometry rather than an empty background.
        p.tracks[b].rig.key(
            pelvis,
            &info[pelvis].0,
            0.,
            BoneEdit {
                rotation: [45., 25., 0.],
                translation: [0., 0.2, 0.],
            },
        );
        r.sync_track(b, &p.tracks[b]);
        movie::sample_pose(&mut r, &p, 0.6, &camera).unwrap();
        let after = r.preview_frame(&mut target).unwrap();
        let changes = pixel_change(&after, &before[2].2);
        assert!(
            changes > 64,
            "positive GPU control did not render B's edit: {changes}"
        );
        // Retired target reference must never silently retarget to another instance of same model.
        let (head, name) = vital_filmmaker::rig::head_bone(&info).unwrap();
        p.tracks[a].rig.look_at.push(LookAt {
            bone: head,
            name,
            target: ConstraintTarget::Actor {
                uid: uid_b,
                offset: [0., 1.5, 0.],
            },
            axis: [0., -1., 0.],
            weight: 1.,
            max_angle: 80.,
        });
        p.remove_track(b).unwrap();
        r.delete_actor(b);
        let c = p.add_actor(
            asset,
            0.,
            ActorTransform {
                position: pos,
                ..Default::default()
            },
        );
        let uid_c = p.tracks[c].rig.uid;
        assert_ne!(uid_c, uid_a);
        assert!(
            uid_c != uid_b
                || p.tracks[a]
                    .rig
                    .look_at
                    .iter()
                    .all(|l| !matches!(l.target,ConstraintTarget::Actor{uid,..} if uid==uid_c)),
            "deleted target UID reused by live constraint"
        );
        println!("Native duplicate RF2 actor isolation: 3 playback samples with byte-identical B pixels/bones; positive GPU control changed {changes} pixels. UIDs {uid_a}/{uid_b}/{uid_c}");
        drop(target);
        drop(r);
        DestroyWindow(hwnd);
    }
}

//! Hidden-device regression for native crossfade, point pinning, actor-target aim and seek.
use std::ptr::{null, null_mut};
use vital_filmmaker::{
    asset::{ClipInfo, GameRoot},
    model::{ActorModel, ModelRef},
    project::{ActorTransform, AnimationSegment},
    renderer::Renderer,
    rig::{ConstraintTarget, CurveMode, LookAt, Rig, TwoBoneIk},
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn mul(a: [f32; 3], k: f32) -> [f32; 3] {
    a.map(|v| v * k)
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let v = sub(a, b);
    dot(v, v).sqrt()
}
fn source() -> ModelRef {
    ModelRef {
        rf2: "rf2/actors/kir_cia.rf2".into(),
        skin: None,
        model_id: None,
    }
}
fn segment(start: f32, end: f32, first: u16, last: u16) -> AnimationSegment {
    AnimationSegment {
        start,
        end,
        source_in: 0.,
        rate: 1.,
        repeat: false,
        clip: ClipInfo {
            model_id: 124,
            clip_id: 18,
            first,
            last,
            fps: 10,
            class: 0,
            parts: 0,
            sound: 0,
        },
    }
}
fn main() {
    unsafe {
        let game = GameRoot::detect().unwrap();
        let scene = world::load_level(&game, "lev/RDTONOTH.LV2").unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Rig animation QA hidden").as_ptr(),
            WS_POPUP,
            0,
            0,
            320,
            180,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let mut r = Renderer::new(DxHwnd(hwnd), 320, 180, &scene).unwrap();
        let model = ActorModel::load(&game, source()).unwrap();
        assert!(model.tape.as_ref().unwrap().frames() > 40);
        let pos = r.spawn_point();
        let mut transform = ActorTransform {
            position: pos,
            ..Default::default()
        };
        r.add_actor(0, model, transform.clone(), 0., 6., None)
            .unwrap();
        let info = r.bones(0);
        let hand = info
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().replace(' ', "").ends_with("rhand"))
            .unwrap();
        let ([root, middle, end], names) = r.actor_limb_chain(0, hand).unwrap();
        let mut rig = Rig {
            uid: 10,
            crossfade: 0.5,
            clip_curve: CurveMode::Linear,
            ..Default::default()
        };
        r.set_rig(0, rig.clone());
        r.set_actor_segments(0, vec![segment(0., 2., 0, 19), segment(2., 4., 20, 39)]);
        r.set_time(1.999).unwrap();
        let before = r.bone_position(0, hand).unwrap();
        r.set_time(2.).unwrap();
        assert!(distance(before, r.bone_position(0, hand).unwrap()) < 0.0001);
        r.set_time(2.25).unwrap();
        let mix = r.bone_position(0, hand).unwrap();
        r.set_time(3.).unwrap();
        r.set_time(2.25).unwrap();
        assert!(distance(mix, r.bone_position(0, hand).unwrap()) < 0.0001);
        let origin = r.bone_position(0, root).unwrap();
        let t = add(origin, mul(sub(mix, origin), 0.8));
        let kind = vital_filmmaker::rig::anatomical_kind(&names).unwrap();
        let pole = vital_filmmaker::rig::initial_pole(
            r.actor_bone_local_position(0, root).unwrap(),
            r.actor_bone_local_position(0, middle).unwrap(),
            r.actor_bone_local_position(0, end).unwrap(),
            kind,
        );
        let m = r.bone_matrix(0, end).unwrap();
        let orientation = vital_filmmaker::rig::orientation_rows([
            [m.M11, m.M12, m.M13],
            [m.M21, m.M22, m.M23],
            [m.M31, m.M32, m.M33],
        ])
        .unwrap();
        rig.ik.push(TwoBoneIk {
            root,
            middle,
            end,
            names,
            target: ConstraintTarget::World(t),
            pole,
            orientation: Some(orientation),
            weight: 1.,
        });
        r.set_rig(0, rig.clone());
        r.set_time(2.25).unwrap();
        assert!(
            distance(t, r.bone_position(0, hand).unwrap()) < 0.005,
            "world IK target unreachable at rest"
        );
        transform.position[0] += 0.02;
        r.transform_actor(0, transform);
        r.set_time(2.25).unwrap();
        assert!(
            distance(t, r.bone_position(0, hand).unwrap()) < 0.005,
            "world IK target moved with actor"
        );
        let m = r.bone_matrix(0, end).unwrap();
        let actual = vital_filmmaker::rig::orientation_rows([
            [m.M11, m.M12, m.M13],
            [m.M21, m.M22, m.M23],
            [m.M31, m.M32, m.M33],
        ])
        .unwrap();
        for i in 0..3 {
            assert!(
                distance(actual[i], orientation[i]) < 0.002,
                "pinned wrist orientation changed"
            );
        }
        // No selected bone required: resolve true SDK GR_01_Head and aim at target's named head.
        let (head, head_name) = vital_filmmaker::rig::head_bone(&info).unwrap();
        let head_pos = r.bone_position(0, head).unwrap();
        let axis = r.actor_bone_axis(0, head, [0., 0., 1.]).unwrap();
        let other = ActorModel::load(&game, source()).unwrap();
        r.add_actor(
            1,
            other,
            ActorTransform {
                position: add(head_pos, [2., -1.7, 1.]),
                ..Default::default()
            },
            0.,
            6.,
            None,
        )
        .unwrap();
        r.set_rig(
            1,
            Rig {
                uid: 20,
                ..Default::default()
            },
        );
        let (target_head, target_name) = vital_filmmaker::rig::head_bone(&r.bones(1)).unwrap();
        rig.look_at.push(LookAt {
            bone: head,
            name: head_name,
            target: ConstraintTarget::ActorBone {
                uid: 20,
                bone: target_head,
                bone_name: target_name,
                offset: [0., 0., 0.],
            },
            axis,
            weight: 1.,
            max_angle: 180.,
        });
        r.set_rig(0, rig);
        r.set_time(2.25).unwrap();
        let m = r.bone_matrix(0, head).unwrap();
        let head_pos = r.bone_position(0, head).unwrap();
        let target = r.bone_position(1, target_head).unwrap();
        let forward = [
            axis[0] * m.M11 + axis[1] * m.M21 + axis[2] * m.M31,
            axis[0] * m.M12 + axis[1] * m.M22 + axis[2] * m.M32,
            axis[0] * m.M13 + axis[1] * m.M23 + axis[2] * m.M33,
        ];
        let dir = sub(target, head_pos);
        let alignment = dot(forward, dir) / (dot(forward, forward) * dot(dir, dir)).sqrt();
        assert!(
            alignment > 0.999,
            "native look-at did not face target: {alignment}"
        );
        println!("Native crossfade/seek + world IK + actor aim passed, alignment {alignment:.6}");
        drop(r);
        DestroyWindow(hwnd);
    }
}

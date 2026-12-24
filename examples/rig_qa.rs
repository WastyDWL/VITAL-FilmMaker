use std::{
    path::Path,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{self, ActorModel, ModelRef},
    project::ActorTransform,
    renderer::Renderer,
    rig::{Binding, BoneEdit, Rig},
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        .sqrt()
}
fn main() {
    unsafe {
        let g = GameRoot::detect().unwrap();
        let cat = Catalog::load(&g).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Rig and FX QA hidden").as_ptr(),
            WS_POPUP,
            0,
            0,
            960,
            540,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let scene = world::load_level(&g, "lev/RDTONOTH.LV2").unwrap();
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &scene).unwrap();
        r.load_sky(&g).unwrap();
        r.use_game_light = false;
        let a = cat
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == "sid:1578")
            .unwrap();
        let model = ActorModel::load(&g, model::source(a).unwrap()).unwrap();
        let info = model.tape.as_ref().unwrap().bone_info();
        println!("Actual RF2 bones={}", info.len());
        assert!(info.len() > 20);
        for (i, (n, p)) in info.iter().enumerate() {
            if n.to_lowercase().contains("hand") {
                println!("hand {i} {n} parent {p:?}")
            }
        }
        let bone = info
            .iter()
            .position(|(n, _)| n.to_lowercase().contains("hand"))
            .or_else(|| info.iter().position(|(_, p)| p.is_some()))
            .unwrap();
        let name = info[bone].0.clone();
        let point = r.spawn_point();
        r.add_actor(
            0,
            model,
            ActorTransform {
                position: point,
                ..Default::default()
            },
            0.,
            30.,
            None,
        )
        .unwrap();
        r.focus_actor(0);
        r.set_time(0.).unwrap();
        let origin = r.bone_position(0, bone).unwrap();
        let mut rig = Rig {
            uid: 10,
            ..Default::default()
        };
        rig.key(bone, &name, 0., BoneEdit::default());
        rig.key(
            bone,
            &name,
            2.,
            BoneEdit {
                rotation: [20., 30., 0.],
                translation: [0.18, 0., 0.],
            },
        );
        r.set_rig(0, rig);
        let prop = ActorModel::load(
            &g,
            ModelRef {
                rf2: "rf2/Weapons/Low/DED_MIC-LOW.RF2".into(),
                skin: None,
                model_id: None,
            },
        )
        .unwrap();
        r.add_actor(1, prop, ActorTransform::default(), 0., 30., None)
            .unwrap();
        r.set_rig(
            1,
            Rig {
                uid: 11,
                binding: Some(Binding {
                    parent_uid: 10,
                    bone,
                    bone_name: name.clone(),
                    fallback: ActorTransform::default(),
                }),
                ..Default::default()
            },
        );
        r.set_time(0.).unwrap();
        r.selected = Some(0);
        r.bone_mode = true;
        r.selected_bone = Some(bone);
        let p0 = r.bone_position(0, bone).unwrap();
        let c0 = r.actor_world_origin(1).unwrap();
        assert!(distance(p0, c0) < 0.0001);
        assert!(distance(p0, origin) < 0.0001);
        r.capture_bmp(Path::new("qa/rig-start.bmp")).unwrap();
        r.set_time(2.).unwrap();
        let p1 = r.bone_position(0, bone).unwrap();
        let c1 = r.actor_world_origin(1).unwrap();
        println!(
            "bone {bone} {name} moved {:.4} m; attachment error {:.6}",
            distance(p0, p1),
            distance(p1, c1)
        );
        assert!(distance(p0, p1) > 0.05 && distance(p1, c1) < 0.0001);
        r.capture_bmp(Path::new("qa/rig-end.bmp")).unwrap();
        let (right, port) = vital_filmmaker::rig::hand_socket(&info, true).unwrap();
        assert_eq!(port, "PORT_MGUN1");
        r.delete_actor(1);
        let weapon = ActorModel::load(
            &g,
            ModelRef {
                rf2: "rf2/Weapons/Low/DED_COLT-LOW.RF2".into(),
                skin: None,
                model_id: None,
            },
        )
        .unwrap();
        r.set_rig(
            0,
            Rig {
                uid: 10,
                ..Default::default()
            },
        );
        let c = cat
            .assets
            .iter()
            .filter_map(|a| a.clip.as_ref())
            .find(|c| c.model_id == 124 && c.clip_id == 18)
            .cloned();
        if let Some(c) = c {
            let _ = r.assign_clip(0, c);
        }
        r.add_actor(1, weapon, ActorTransform::default(), 0., 30., None)
            .unwrap();
        r.set_rig(
            1,
            Rig {
                uid: 11,
                binding: Some(Binding {
                    parent_uid: 10,
                    bone: right,
                    bone_name: port.clone(),
                    fallback: Default::default(),
                }),
                ..Default::default()
            },
        );
        r.set_time(0.5).unwrap();
        let gun = r.actor_world_origin(1).unwrap();
        let socket = r.bone_position(0, right).unwrap();
        assert!(distance(gun, socket) < 0.0001);
        let count = r.visible_bone_count(0);
        assert!(count < info.len() / 2);
        println!(
            "0.7.1 clean body overlay: {count}/{} joints; original Colt port {port}, error {:.6}",
            info.len(),
            distance(gun, socket)
        );
        let grip = r
            .native_grip_transform(&g, 1, 0, right, true)
            .expect("native Colt grip");
        println!("native visual grip: {:?}", grip);
        r.transform_actor(1, grip);
        r.set_time(0.5).unwrap();
        r.selected = Some(0);
        r.selected_bone = Some(right);
        r.capture_bmp(Path::new("qa/rig-071-body-port.bmp"))
            .unwrap();
        r.bone_filter = vital_filmmaker::rig::BoneFilter::RightHand;
        r.focus_bone(0, right);
        r.capture_bmp(Path::new("qa/rig-071-hand-port.bmp"))
            .unwrap();
        r.focus_actor(0);

        r.bone_mode = false;
        r.selected = None;
        let effect = cat
            .assets
            .iter()
            .find(|a| a.kind == Kind::Particle && a.name.eq_ignore_ascii_case("BigExplosion"))
            .unwrap();
        let (d, w) = r
            .add_effect(
                &g,
                2,
                effect.relative.as_deref().unwrap(),
                ActorTransform {
                    position: [point[0] + 1.5, point[1] + 0.5, point[2]],
                    ..Default::default()
                },
                2.,
                Some(8.),
            )
            .unwrap();
        println!("PPR {} duration={d:.3} notes={w}", effect.name);
        r.set_time(2.4).unwrap();
        r.capture_bmp(Path::new("qa/rig-effect.bmp")).unwrap();
        drop(r);
        DestroyWindow(hwnd);
    }
}

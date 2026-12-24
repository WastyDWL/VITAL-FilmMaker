use std::{
    path::Path,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{self, ActorModel},
    project::ActorTransform,
    renderer::Renderer,
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn main() {
    unsafe {
        let g = GameRoot::detect().unwrap();
        let cat = Catalog::load(&g).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Vital QA hidden").as_ptr(),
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
        let scene =
            world::load_level(&g, "lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2").unwrap();
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &scene).unwrap();
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &cat, &scene);
        println!(
            "placed={} missing={} entities={}",
            r.placed_count, r.placed_missing, r.entity_count
        );
        let tree = scene
            .entities
            .iter()
            .find(|e| {
                e.model
                    .to_ascii_lowercase()
                    .contains("nature\\tree\\kir_tree")
            })
            .unwrap();
        r.camera.target = [tree.origin[0], tree.origin[1] + 4., tree.origin[2]];
        r.camera.distance = 13.;
        r.camera.pitch = 0.1;
        r.camera.yaw = 0.6;
        r.capture_bmp(Path::new("docs/qa-foliage.bmp")).unwrap();
        let a = cat
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == "sid:761")
            .unwrap();
        let model = ActorModel::load(&g, model::source(a).unwrap()).unwrap();
        drop(r);
        let clear = world::load_level(&g, "lev/RDTONOTH.LV2").unwrap();
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &clear).unwrap();
        r.load_sky(&g).unwrap();
        let point = r.spawn_point();
        println!(
            "Actor light at {:?}: {:?}",
            point,
            vital_filmmaker::lightgrid::sample_world(&clear.grids, point)
        );
        let mut t = ActorTransform {
            position: point,
            ..Default::default()
        };
        r.add_actor(0, model, t.clone(), 0., 30., None).unwrap();
        r.focus_actor(0);
        r.set_time(0.).unwrap();
        r.capture_bmp(Path::new("docs/qa-actor.bmp")).unwrap();
        let clip = cat
            .assets
            .iter()
            .filter(|a| a.kind == Kind::Animation)
            .find_map(|a| {
                a.clip
                    .as_ref()
                    .filter(|c| c.model_id == 126 && c.clip_id == 10)
            })
            .unwrap()
            .clone();
        r.assign_clip(0, clip).unwrap();
        r.set_time(0.3).unwrap();
        t.position[0] += 0.5;
        t.yaw = 30.;
        r.transform_actor(0, t);
        r.capture_bmp(Path::new("docs/qa-actor-moved.bmp")).unwrap();
        assert_eq!(r.actor_count(), 1);
        r.delete_actor(0);
        assert_eq!(r.actor_count(), 0);
        let bus = cat
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == "sid:78")
            .unwrap();
        let m = ActorModel::load(&g, model::source(bus).unwrap()).unwrap();
        r.add_actor(
            0,
            m,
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
        r.capture_bmp(Path::new("docs/qa-bus.bmp")).unwrap();
        r.delete_actor(0);
        let agent = cat
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == "sid:1578")
            .unwrap();
        let m = ActorModel::load(&g, model::source(agent).unwrap()).unwrap();
        let frame_count = m.tape.as_ref().unwrap().frames();
        let clips: Vec<_> = cat
            .assets
            .iter()
            .filter_map(|a| a.clip.as_ref())
            .filter(|c| c.model_id == 124 && c.first < frame_count && c.last < frame_count)
            .collect();
        assert_eq!(clips.len(), 114);
        let clip = clips
            .iter()
            .find(|c| c.clip_id == 10)
            .unwrap()
            .to_owned()
            .clone();
        r.add_actor(
            0,
            m,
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
        r.assign_clip(0, clip.clone()).unwrap();
        r.set_actor_segments(
            0,
            vec![vital_filmmaker::project::AnimationSegment {
                start: 1.,
                end: 1. + clip.duration(),
                clip: clip.clone(),
                source_in: 0.,
                rate: 1.,
                repeat: false,
            }],
        );
        r.set_time(1.).unwrap();
        r.capture_bmp(Path::new("docs/qa-thompson-start.bmp"))
            .unwrap();
        r.set_time(1.3).unwrap();
        r.capture_bmp(Path::new("docs/qa-thompson-motion.bmp"))
            .unwrap();
        r.selected = Some(0);
        r.rotate_gizmo = true;
        r.capture_bmp(Path::new("qa/rotation-060.bmp")).unwrap();
        let mut found = false;
        for y in (0..540).step_by(5) {
            for x in (0..960).step_by(5) {
                if matches!(
                    r.pick_gizmo(x as f32, y as f32),
                    Some(vital_filmmaker::renderer::GizmoHandle::Rotation(..))
                ) {
                    found = true;
                    break;
                }
            }
            if found {
                break;
            }
        }
        assert!(found, "rotation ring must be mouse selectable");
        r.transform_actor(
            0,
            ActorTransform {
                position: point,
                yaw: 45.,
                pitch: 12.,
                roll: 8.,
                ..Default::default()
            },
        );
        r.capture_bmp(Path::new("qa/rotation-060-moved.bmp"))
            .unwrap();
        r.selected = None;
        println!("Driver, Bus and Thompson actual RF2: 114 native valid clips; segment preview passed, no Xenus process required.");
        drop(r);
        let city = world::load_level(&g, "lev/cty_puerto_sombra/cty_puerto_sombra_p2.lv2").unwrap();
        let e = city
            .entities
            .iter()
            .find(|e| e.class == "andr" && e.sid == 443 && e.pid == 115)
            .unwrap();
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &city).unwrap();
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &cat, &city);
        r.use_game_light = false;
        r.camera.target = [e.origin[0], e.origin[1] + 0.4, e.origin[2]];
        r.camera.distance = 3.0;
        r.camera.pitch = 0.;
        r.camera.yaw = e.angles[1];
        r.capture_bmp(Path::new("docs/qa-door-front.bmp")).unwrap();
        r.camera.yaw += std::f32::consts::PI;
        r.capture_bmp(Path::new("docs/qa-door-back.bmp")).unwrap();
        println!(
            "Door scenery QA: {} rendered, {} excluded, {} unresolved",
            r.placed_count, r.hidden_gameplay, r.placed_missing
        );
        drop(r);
        DestroyWindow(hwnd);
    }
}

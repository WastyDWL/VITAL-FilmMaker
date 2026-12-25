use std::{
    path::Path,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{self, ActorModel},
    project::ActorTransform,
    renderer::Renderer,
    world::MeshScene,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn main() {
    unsafe {
        let game = GameRoot::detect().unwrap();
        let catalog = Catalog::load(&game).unwrap();
        let sid = |n: u32| {
            catalog
                .assets
                .iter()
                .find(|a| a.kind == Kind::Sid && a.key == format!("sid:{n}"))
                .unwrap()
        };
        let model = |n| ActorModel::load(&game, model::source(sid(n)).unwrap()).unwrap();
        let bandit = model(1662);
        assert_eq!(bandit.source.model_id, Some(15));
        assert_eq!(bandit.visible_parts(None), 0x3ff);
        assert_eq!(bandit.mesh.triangles, 4209);
        assert_eq!(bandit.visible_triangles(None), 3978);
        let bart = model(7);
        assert_eq!(bart.source.model_id, Some(40));
        assert_eq!(bart.visible_parts(None), 0x23ff);
        assert_eq!(bart.visible_triangles(None), 4102);
        println!(
            "SID1662 bandit: mask {:08x}, {}→{} tris",
            bandit.visible_parts(None),
            bandit.mesh.triangles,
            bandit.visible_triangles(None)
        );
        println!(
            "SID7 bartender: mask {:08x}, {}→{} tris",
            bart.visible_parts(None),
            bart.mesh.triangles,
            bart.visible_triangles(None)
        );
        let actor = model(1578);
        assert_eq!(actor.visible_triangles(None), actor.mesh.triangles);
        println!("SID1578 CIA unchanged {} tris", actor.mesh.triangles);
        let merc = model(122);
        let c = catalog
            .assets
            .iter()
            .find(|a| {
                a.kind == Kind::Animation
                    && a.clip
                        .as_ref()
                        .is_some_and(|c| c.model_id == 34 && c.clip_id == 189)
            })
            .unwrap()
            .clip
            .as_ref()
            .unwrap()
            .clone();
        let c0 = catalog
            .assets
            .iter()
            .find(|a| {
                a.kind == Kind::Animation
                    && a.clip
                        .as_ref()
                        .is_some_and(|c| c.model_id == 34 && c.parts == 0 && c.fps > 0)
            })
            .unwrap()
            .clip
            .as_ref()
            .unwrap()
            .clone();
        let base_tri = merc.visible_triangles(None);
        let clip_tri = merc.visible_triangles(Some(&c));
        assert!(clip_tri > base_tri);
        assert_eq!(merc.visible_parts(Some(&c)), 0x1fff);
        println!(
            "SID122 mercenary: native clip #189 {:08x}, {}→{} tris",
            c.parts, base_tri, clip_tri
        );
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("SID visibility hidden QA").as_ptr(),
            WS_POPUP,
            0,
            0,
            640,
            480,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let scene = MeshScene {
            name: "Parts QA".into(),
            batches: vec![],
            lightmaps: vec![],
            masks: vec![],
            min: [-2., 0., -2.],
            max: [2., 3., 2.],
            vertices: 0,
            triangles: 0,
            missing_mat: 0,
            cells: 0,
            entities: vec![],
            grids: vec![],
            detail_grids: vec![],
        };
        let mut r = Renderer::new(DxHwnd(hwnd), 640, 480, &scene).unwrap();
        r.use_game_light = false;
        r.background = 0xff405060;
        r.add_actor(0, bandit, ActorTransform::default(), 0., 20., None)
            .unwrap();
        assert_eq!(r.actor_visible_triangles(0), Some(3978));
        r.focus_actor(0);
        r.selected = None;
        r.camera.distance = 3.2;
        r.capture_bmp(Path::new("qa/sid-visibility-1662.bmp"))
            .unwrap();
        let idle = catalog
            .assets
            .iter()
            .find(|a| {
                a.kind == Kind::Animation
                    && a.clip
                        .as_ref()
                        .is_some_and(|c| c.model_id == 15 && c.clip_id == 1)
            })
            .unwrap()
            .clip
            .as_ref()
            .unwrap()
            .clone();
        r.assign_clip(0, idle).unwrap();
        r.set_time(0.5).unwrap();
        r.capture_bmp(Path::new("qa/sid-visibility-1662-idle.bmp"))
            .unwrap();

        r.clear_actors();
        r.add_actor(0, bart, ActorTransform::default(), 0., 20., None)
            .unwrap();
        assert_eq!(r.actor_visible_triangles(0), Some(4102));
        r.focus_actor(0);
        r.selected = None;
        r.camera.distance = 3.2;
        r.capture_bmp(Path::new("qa/sid-visibility-7.bmp")).unwrap();
        r.clear_actors();
        r.add_actor(0, merc, ActorTransform::default(), 0., 20., None)
            .unwrap();
        assert_eq!(r.actor_visible_triangles(0), Some(base_tri));
        r.assign_clip(0, c.clone()).unwrap();
        r.set_time(0.5).unwrap();
        assert_eq!(r.actor_visible_triangles(0), Some(clip_tri));
        r.focus_actor(0);
        r.selected = None;
        r.camera.distance = 3.2;
        r.capture_bmp(Path::new("qa/sid-visibility-122-clip189.bmp"))
            .unwrap();
        r.assign_clip(0, c0).unwrap();
        r.set_time(0.5).unwrap();
        assert_eq!(r.actor_visible_triangles(0), Some(base_tri));
        r.capture_bmp(Path::new("qa/sid-visibility-122-base.bmp"))
            .unwrap();
        drop(r);
        DestroyWindow(hwnd);
    }
}

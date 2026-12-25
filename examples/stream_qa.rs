//! Hidden SDK regression: fixed WORLD.MAP anchor, shared-cell swap, native actor and export target.
use std::{
    ptr::{null, null_mut},
    time::Instant,
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    model::{ActorModel, ModelRef},
    project::ActorTransform,
    renderer::{Camera, FrameTarget, Renderer},
    world_stream::WorldIndex,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn camera_at(x: f32) -> Camera {
    // Yaw 0, eye X unchanged by orbital offset, and exact Z=0.
    let distance = 40.;
    let pitch = 0.5_f32;
    Camera {
        target: [x, 25. - distance * pitch.sin(), -distance * pitch.cos()],
        distance,
        yaw: 0.,
        pitch,
        hfov: 66.,
        roll: 0.,
    }
}
fn check_camera(before: &Camera, after: &Camera) {
    assert_eq!(before.target, after.target);
    assert_eq!(
        (before.distance, before.yaw, before.pitch, before.hfov),
        (after.distance, after.yaw, after.pitch, after.hfov)
    );
    assert_eq!(before.position(), after.position());
}
unsafe fn capture(r: &mut Renderer, t: &mut FrameTarget) -> Vec<u8> {
    let data = r.movie_frame(t).unwrap();
    assert_eq!(data.len(), 320 * 180 * 4);
    // An actual native GPU frame should have substantial RGB variation, not only clear color.
    let mut colors = std::collections::BTreeSet::new();
    for px in data.chunks_exact(4).step_by(13) {
        colors.insert([px[0], px[1], px[2]]);
    }
    assert!(
        colors.len() > 64,
        "offscreen frame not populated: {} colors",
        colors.len()
    );
    data
}
fn main() {
    unsafe {
        let game = GameRoot::detect().unwrap();
        let catalog = Catalog::load(&game).unwrap();
        let index = WorldIndex::new(&catalog.cells, 3594).unwrap();
        let before_camera = camera_at(99.9);
        let crossed_camera = camera_at(100.1);
        let before_plan = index.plan(before_camera.position()).unwrap();
        let crossed_plan = index.plan(crossed_camera.position()).unwrap();
        assert_eq!(before_plan.focus_smid, 3594);
        assert_eq!(crossed_plan.focus_smid, 3595);
        assert_eq!(before_plan.origin_smid, crossed_plan.origin_smid);
        assert_eq!(before_plan.cells.len(), 9);
        assert_eq!(crossed_plan.cells.len(), 9);
        assert_eq!(
            before_plan
                .cells
                .iter()
                .filter(|id| crossed_plan.cells.contains(id))
                .count(),
            6
        );
        let original_loaded = index.load_detailed(&game, &before_plan).unwrap();
        let next_loaded = index.load_detailed(&game, &crossed_plan).unwrap();
        assert!(original_loaded.complete() && next_loaded.complete());
        let original_layout = original_loaded.layout;
        let next_layout = next_loaded.layout;
        let original = original_loaded.scene;
        let next = next_loaded.scene;
        // Check original native entity transform stability in all shared cells.
        let old: std::collections::BTreeMap<_, _> = original
            .entities
            .iter()
            .map(|e| ((e.smid, e.pid), e.origin))
            .collect();
        let mut shared = 0;
        for e in &next.entities {
            if let Some(p) = old.get(&(e.smid, e.pid)) {
                assert_eq!(*p, e.origin);
                shared += 1;
            }
        }
        assert!(shared > 100, "shared native placements unexpectedly absent");
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Native stream QA hidden").as_ptr(),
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
        let mut r = Renderer::new(DxHwnd(hwnd), 320, 180, &original).unwrap();
        r.load_sky(&game).unwrap();
        r.load_placed(&game, &catalog, &original);
        r.seed_region_layout(&game, &original, original_layout.clone())
            .unwrap();
        let model = ActorModel::load(
            &game,
            ModelRef {
                rf2: "rf2/actors/kir_cia.rf2".into(),
                skin: None,
                model_id: None,
            },
        )
        .unwrap();
        r.add_actor(
            0,
            model,
            ActorTransform {
                position: [99.5, 2., -3.],
                ..Default::default()
            },
            0.,
            5.,
            None,
        )
        .unwrap();
        let bones = r.bones(0);
        assert!(bones.len() > 20);
        let hand = bones
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().replace(' ', "").ends_with("rhand"))
            .unwrap();
        r.set_time(0.42).unwrap();
        r.selected = Some(0);
        r.selected_bone = Some(hand);
        r.preview_effects = false;
        r.camera = before_camera.clone();
        let initial_actor = r.actor_world_origin(0).unwrap();
        let initial_hand = r.bone_position(0, hand).unwrap();
        // The target survives every replacement: same D3D device, no renderer rebuild.
        let mut target = r.movie_target(320, 180).unwrap();
        let first = capture(&mut r, &mut target);
        assert_eq!(r.selected, Some(0));
        let first_textures = r.textures;
        r.camera = crossed_camera.clone();
        let sw = Instant::now();
        r.replace_world_with_layout(&game, &catalog, &next, &next_layout)
            .unwrap();
        assert!(r.streamed_reused_batches > 0 && r.streamed_uploaded_batches > 0);
        let first_swap = sw.elapsed();
        println!(
            "Reused {} GPU batches, uploaded {}",
            r.streamed_reused_batches, r.streamed_uploaded_batches
        );
        check_camera(&crossed_camera, &r.camera);
        assert_eq!(r.cells, 9);
        assert_eq!(r.actor_count(), 1);
        assert_eq!(r.selected, Some(0));
        assert_eq!(r.selected_bone, Some(hand));
        assert_eq!(r.actor_world_origin(0).unwrap(), initial_actor);
        assert_eq!(r.bone_position(0, hand).unwrap(), initial_hand);
        let crossed = capture(&mut r, &mut target);
        assert_ne!(crossed, first);
        let crossed_textures = r.textures;
        let mut returns = vec![];
        for _ in 0..2 {
            r.camera = before_camera.clone();
            r.replace_world_with_layout(&game, &catalog, &original, &original_layout)
                .unwrap();
            assert!(r.streamed_reused_batches > 0 && r.streamed_uploaded_batches > 0);
            check_camera(&before_camera, &r.camera);
            assert_eq!(r.actor_count(), 1);
            assert_eq!(r.selected, Some(0));
            assert_eq!(r.selected_bone, Some(hand));
            assert_eq!(r.actor_world_origin(0).unwrap(), initial_actor);
            assert_eq!(r.bone_position(0, hand).unwrap(), initial_hand);
            let restored = capture(&mut r, &mut target);
            assert_eq!(restored, first, "Restored original area changed GPU pixels");
            returns.push(r.textures);
            r.camera = crossed_camera.clone();
            r.replace_world_with_layout(&game, &catalog, &next, &next_layout)
                .unwrap();
            assert!(r.streamed_reused_batches > 0 && r.streamed_uploaded_batches > 0);
            check_camera(&crossed_camera, &r.camera);
            let _ = capture(&mut r, &mut target);
            assert_eq!(r.actor_count(), 1);
            assert_eq!(r.selected, Some(0));
            assert!(!r.preview_effects);
        }
        let bound = first_textures.max(crossed_textures) + 64;
        assert!(returns.iter().all(|n|*n<=bound),"texture cache grows across cell swaps: {returns:?}, initial {first_textures}, crossed {crossed_textures}");
        assert_eq!(
            returns[0], returns[1],
            "returning to same region must not increase texture cache"
        );
        println!("Native stream GPU: 6 shared cells, {shared} positions unchanged, first swap {:?}; texture counts {first_textures}/{crossed_textures}/{returns:?}, retained actor/selection/camera/export target",first_swap);
        drop(target);
        drop(r);
        DestroyWindow(hwnd);
    }
}

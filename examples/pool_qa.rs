use std::{
    path::Path,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    environment::Environment,
    renderer::{Camera, Renderer},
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
        let mesh = world::load_region(&g, &cat.cells, 3594, 1).unwrap();
        let pool = mesh
            .batches
            .iter()
            .find(|b| {
                b.material.name.eq_ignore_ascii_case("WATER_FAKEREFL") && b.vertices.len() > 3
            })
            .unwrap();
        assert!(!pool.material.water_reflection);
        let n = pool.vertices.len() as f32;
        let center: [f32; 3] =
            std::array::from_fn(|i| pool.vertices.iter().map(|v| v.position[i]).sum::<f32>() / n);
        println!("Original pool {center:?}");
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Pool QA hidden").as_ptr(),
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
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &mesh).unwrap();
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &cat, &mesh);
        r.set_environment(Environment {
            minute: 780,
            rain: 1,
            ..Default::default()
        })
        .unwrap();
        r.camera = Camera {
            target: center,
            distance: 14.,
            yaw: 0.,
            pitch: 0.88,
            hfov: 66.,
            roll: 0.,
        };
        r.set_time(0.).unwrap();
        r.capture_bmp(Path::new("qa/pool-078-day.bmp")).unwrap();
        let mut t = r.movie_target(960, 540).unwrap();
        let p0 = r.movie_frame(&mut t).unwrap();
        r.set_time(1.0).unwrap();
        let p1 = r.movie_frame(&mut t).unwrap();
        assert_ne!(p0, p1, "Water must move with timeline");
        r.set_time(0.).unwrap();
        assert_eq!(p0, r.movie_frame(&mut t).unwrap());
        // Fast preview freezes ambient motion without affecting the authored time.
        r.preview_effects = false;
        let fast0 = r.preview_frame(&mut t).unwrap();
        r.set_time(1.).unwrap();
        let fast1 = r.preview_frame(&mut t).unwrap();
        assert_eq!(fast0, fast1, "Fast preview must freeze water and foliage");
        assert!(!r.bloom_active.get() && !r.shadow_active && !r.flare_visible.get());
        r.show_water = false;
        r.show_details = false;
        r.shadows_enabled = false;
        r.bloom_enabled = false;
        r.flares_enabled = false;
        r.use_game_light = false;
        assert_eq!(
            p1,
            r.movie_frame(&mut t).unwrap(),
            "MP4 frames must ignore all preview flags"
        );
        assert!(
            !r.preview_effects
                && !r.show_water
                && !r.show_details
                && !r.shadows_enabled
                && !r.bloom_enabled
                && !r.flares_enabled
                && !r.use_game_light
        );
        println!("Preview freezes ambient effects, all MP4 GPU pixels and motion unchanged, flags restored");
        r.preview_effects = true;
        r.show_water = true;
        r.show_details = true;
        r.camera.yaw = 0.8;
        r.capture_bmp(Path::new("qa/pool-078-angle.bmp")).unwrap();
        drop(t);
        drop(r);
        DestroyWindow(hwnd);
    }
}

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
        let scene =
            world::load_level(&g, "lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2").unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Native postfx hidden QA").as_ptr(),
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
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &scene).unwrap();
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &cat, &scene);
        r.set_environment(Environment {
            minute: 780,
            rain: 1,
            ..Default::default()
        })
        .unwrap();
        r.set_time(0.).unwrap();
        r.shadows_enabled = false;
        let mut t = r.movie_target(960, 540).unwrap();
        r.flares_enabled = false;
        r.bloom_enabled = false;
        let a = r.preview_frame(&mut t).unwrap();
        r.bloom_enabled = true;
        let b = r.preview_frame(&mut t).unwrap();
        assert!(
            r.bloom_active.get(),
            "Native bloom render passes must succeed"
        );
        let changed = a
            .chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(a, b)| a[..3] != b[..3])
            .count();
        println!("Bloom affects {changed} pixels");
        assert!(changed > 1000);
        assert_eq!(b, r.preview_frame(&mut t).unwrap());
        r.capture_bmp(Path::new("qa/post-078-bloom.bmp")).unwrap();
        let (ray, _) = vital_filmmaker::sky_luminary::sun_direction(780, 0, 0, 0.).unwrap();
        let dir = ray.map(|v| -v);
        let eye = [0., 200., 0.];
        r.camera = Camera {
            target: [
                dir[0] * 100. + eye[0],
                dir[1] * 100. + eye[1],
                dir[2] * 100. + eye[2],
            ],
            distance: 100.,
            yaw: ray[0].atan2(ray[2]),
            pitch: ray[1].asin(),
            hfov: 75.,
            roll: 0.,
        };
        r.bloom_enabled = false;
        let a = r.preview_frame(&mut t).unwrap();
        r.flares_enabled = true;
        let b = r.preview_frame(&mut t).unwrap();
        assert!(r.flare_visible.get());
        assert_ne!(a, b);
        assert_eq!(b, r.preview_frame(&mut t).unwrap());
        r.capture_bmp(Path::new("qa/post-078-lensflare.bmp"))
            .unwrap();
        println!("Original 8-element sun flare active, deterministic");
        drop(t);
        drop(r);
        DestroyWindow(hwnd);
    }
}

use std::{
    path::Path,
    ptr::{null, null_mut},
    time::Instant,
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    environment::Environment,
    renderer::Renderer,
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn bmp(path: &Path, pixels: &[u8], w: u32, h: u32) {
    let n = (w * h * 4) as u32;
    let mut out = Vec::with_capacity(n as usize + 54);
    out.extend(b"BM");
    out.extend((n + 54).to_le_bytes());
    out.extend([0; 4]);
    out.extend(54u32.to_le_bytes());
    out.extend(40u32.to_le_bytes());
    out.extend(w.to_le_bytes());
    out.extend((-(h as i32)).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend([0; 4]);
    out.extend(n.to_le_bytes());
    out.extend([0; 16]);
    out.extend(pixels);
    std::fs::write(path, out).unwrap();
}
fn main() {
    unsafe {
        let g = GameRoot::detect().unwrap();
        let cat = Catalog::load(&g).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Environment GPU QA hidden").as_ptr(),
            WS_POPUP,
            0,
            0,
            640,
            360,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let scene =
            world::load_level(&g, "lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2").unwrap();
        let mut r = Renderer::new(DxHwnd(hwnd), 640, 360, &scene).unwrap();
        let t = Instant::now();
        r.load_sky(&g).unwrap();
        assert_eq!(r.native_sky_count(), 10);
        assert!(r.rain_available());
        println!(
            "Native 10 sky pairs loaded {:.2}s",
            t.elapsed().as_secs_f32()
        );
        r.load_placed(&g, &cat, &scene);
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
        let mut target = r.movie_target(640, 360).unwrap();
        let mut hashes = std::collections::HashSet::new();
        for sky in 0..10u8 {
            r.set_environment(Environment {
                minute: match sky {
                    0..=2 => 780,
                    3..=4 => 1170,
                    5..=7 => 1380,
                    _ => 390,
                },
                sky: Some(sky),
                rain: 1,
                ..Default::default()
            })
            .unwrap();
            r.set_time(1.0).unwrap();
            let pixels = r.movie_frame(&mut target).unwrap();
            let hash = pixels
                .iter()
                .step_by(13)
                .fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(*b as u64));
            assert!(hashes.insert(hash), "duplicate sky {sky}");
            bmp(
                Path::new(&format!("qa/env-075-sky{sky:02}.bmp")),
                &pixels,
                640,
                360,
            );
            println!(
                "Sky{sky:02} fog {}..{} day {:?} night {:?} hash {hash:x}",
                r.atmosphere.fog_start, r.atmosphere.fog_end, r.atmosphere.day, r.atmosphere.night
            );
        }
        let dry = Environment {
            minute: 780,
            sky: Some(1),
            rain: 1,
            ..Default::default()
        };
        r.set_environment(dry).unwrap();
        r.set_time(1.).unwrap();
        let p0 = r.movie_frame(&mut target).unwrap();
        let wet = Environment { rain: 3, ..dry };
        r.set_environment(wet).unwrap();
        r.set_time(1.).unwrap();
        let p1 = r.movie_frame(&mut target).unwrap();
        assert_ne!(p0, p1, "rain must change real framebuffer");
        let changed = p0
            .chunks_exact(4)
            .zip(p1.chunks_exact(4))
            .filter(|(a, b)| a[..3] != b[..3])
            .count();
        assert!(changed > 50, "rain changed only {changed} pixels");
        bmp(Path::new("qa/env-075-rain.bmp"), &p1, 640, 360);
        r.set_time(1.1).unwrap();
        let p2 = r.movie_frame(&mut target).unwrap();
        assert_ne!(p1, p2);
        r.set_time(1.).unwrap();
        let p3 = r.movie_frame(&mut target).unwrap();
        assert_eq!(p1, p3, "repeat same time must be deterministic");
        r.set_environment(Environment {
            fog: 2,
            fog_start: 1.,
            fog_end: 30.,
            ..wet
        })
        .unwrap();
        let dense = r.movie_frame(&mut target).unwrap();
        assert_ne!(p1, dense);
        bmp(Path::new("qa/env-075-fog.bmp"), &dense, 640, 360);
        println!("RAIN changed {changed} pixels, deterministic on seek; custom fog verified");
        drop(target);
        r.draw().unwrap();
        drop(r);
        DestroyWindow(hwnd);
    }
}

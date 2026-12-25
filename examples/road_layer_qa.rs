use std::ptr::{null, null_mut};
use vital_filmmaker::{
    asset::GameRoot,
    renderer::{Camera, Renderer},
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn main() {
    let game = GameRoot::detect().unwrap();
    let mut scene =
        world::load_level(&game, "lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2").unwrap();
    let mut n = 0usize;
    let mut pos = [0.; 3];
    let mut count = 0;
    for b in &scene.batches {
        if b.material.name.eq_ignore_ascii_case("KIR_ROAD") && b.material.layer > 0 {
            assert!(!b.material.vertex_alpha);
            let id = b.material.mask_index.expect("Native road layer mask");
            assert!(id < scene.masks.len());
            if b.material.layer == 1 {
                n += b.indices.len() / 3;
                for v in &b.vertices {
                    for i in 0..3 {
                        pos[i] += v.position[i];
                    }
                    count += 1;
                }
            }
        }
    }
    assert!(n > 0);
    pos = pos.map(|x| x / count as f32);
    println!(
        "Native KIR_ROAD pass1 {} triangles use valid LV2 masks at {:?}",
        n, pos
    );
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Road layer QA").as_ptr(),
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
        let camera = Camera {
            target: pos,
            distance: 45.,
            yaw: 0.1,
            pitch: 0.9,
            hfov: 66.,
            roll: 0.,
        };
        let mut r = Renderer::new(DxHwnd(hwnd), 640, 360, &scene).unwrap();
        r.load_sky(&game).unwrap();
        r.camera = camera.clone();
        r.preview_effects = false;
        let mut t = r.movie_target(640, 360).unwrap();
        let corrected = r.preview_frame(&mut t).unwrap();
        r.capture_bmp(std::path::Path::new("qa/road-079-corrected.bmp"))
            .unwrap();
        drop(t);
        drop(r);
        for b in &mut scene.batches {
            if b.material.name.eq_ignore_ascii_case("KIR_ROAD") && b.material.layer == 1 {
                b.material.vertex_alpha = true;
                b.material.mask_index = None;
            }
        }
        let mut r = Renderer::new(DxHwnd(hwnd), 640, 360, &scene).unwrap();
        r.load_sky(&game).unwrap();
        r.camera = camera;
        r.preview_effects = false;
        let mut t = r.movie_target(640, 360).unwrap();
        let old = r.preview_frame(&mut t).unwrap();
        r.capture_bmp(std::path::Path::new("qa/road-079-old.bmp"))
            .unwrap();
        let changed = corrected
            .chunks_exact(4)
            .zip(old.chunks_exact(4))
            .filter(|(a, b)| a[..3] != b[..3])
            .count();
        println!("Restored mask pass changes {} actual GPU pixels", changed);
        assert!(changed > 0);
        drop(t);
        drop(r);
        DestroyWindow(hwnd);
    }
}

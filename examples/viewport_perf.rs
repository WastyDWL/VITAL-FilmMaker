use std::{
    path::Path,
    ptr::{null, null_mut},
    time::Instant,
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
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
        let cell = cat.cells.iter().find(|c| c.smid == 3594).unwrap();
        let scene = world::load_region(&g, &cat.cells, cell.smid, 1).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Viewport benchmark hidden").as_ptr(),
            WS_POPUP,
            0,
            0,
            1280,
            720,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        let mut r = Renderer::new(DxHwnd(hwnd), 1280, 720, &scene).unwrap();
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &cat, &scene);
        println!("props={} ground tris={}", r.placed_count, r.triangles);
        let initial = r.camera.clone();
        for (i, (dist, pitch, yaw)) in [
            (140., 0.4, 0.65),
            (25., 0.08, 0.1),
            (8., 0.05, 2.1),
            (45., -0.8, 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            r.camera = initial.clone();
            r.camera.distance = dist;
            r.camera.pitch = pitch;
            r.camera.yaw = yaw;
            for _ in 0..3 {
                r.draw().unwrap();
            }
            let mut ms = Vec::new();
            for j in 0..30 {
                r.camera.yaw = yaw + j as f32 * 0.004;
                let t = Instant::now();
                r.draw().unwrap();
                ms.push(t.elapsed().as_secs_f64() * 1000.);
            }
            println!("draw calls={}", r.draw_calls);
            ms.sort_by(f64::total_cmp);
            println!(
                "view {i}: p50={:.2}ms p95={:.2}ms mean={:.2}ms",
                ms[15],
                ms[28],
                ms.iter().sum::<f64>() / 30.
            );
            r.camera.yaw = yaw;
            let file = format!(
                "qa/viewport-{}-{}.bmp",
                std::env::args().nth(1).unwrap_or("before".to_string()),
                i
            );
            r.capture_bmp(Path::new(&file)).unwrap();
        }
        drop(r);
        DestroyWindow(hwnd);
    }
}

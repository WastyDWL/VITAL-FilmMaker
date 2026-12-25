use std::{
    path::Path,
    ptr::{null, null_mut},
    time::Instant,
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
        println!(
            "Native detail grids {}, marked cells {}",
            mesh.detail_grids.len(),
            mesh.detail_grids
                .iter()
                .map(|g| g.active_cells())
                .sum::<usize>()
        );
        assert!(!mesh.detail_grids.is_empty());
        let near = [0., 0., 230.];
        let distance = |p: &[f32; 3]| (p[0] - near[0]).powi(2) + (p[2] - near[2]).powi(2);
        let p = mesh
            .detail_grids
            .iter()
            .filter_map(|g| g.nearest_style_position(3, near))
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .or_else(|| {
                mesh.detail_grids
                    .iter()
                    .find_map(|g| g.first_style_position(2))
            })
            .unwrap();
        println!("Native grass cell position {p:?}");
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Detailobject QA hidden").as_ptr(),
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
        r.camera = Camera {
            target: [p[0], p[1] + 0.5, p[2]],
            distance: 5.,
            yaw: 0.4,
            pitch: 0.22,
            hfov: 66.,
            roll: 0.,
        };
        r.set_environment(Environment {
            minute: 780,
            rain: 1,
            ..Default::default()
        })
        .unwrap();
        r.set_time(0.).unwrap();
        let before = Instant::now();
        r.draw().unwrap();
        println!(
            "Rebuild {} instances {} triangles cap={} {:.2}ms",
            r.detail_instances,
            r.detail_triangles,
            r.detail_capped,
            before.elapsed().as_secs_f64() * 1000.
        );
        assert!(r.detail_instances > 0);
        r.capture_bmp(Path::new("qa/detail-078-grass.bmp")).unwrap();
        let mut t = r.movie_target(960, 540).unwrap();
        let a = r.movie_frame(&mut t).unwrap();
        r.set_time(1.0).unwrap();
        let b = r.movie_frame(&mut t).unwrap();
        assert_ne!(a, b);
        r.set_time(0.).unwrap();
        assert_eq!(a, r.movie_frame(&mut t).unwrap());
        let mut perf = vec![];
        for i in 0..15 {
            r.camera.target[0] += 0.15;
            let st = Instant::now();
            r.draw().unwrap();
            perf.push(st.elapsed().as_secs_f64() * 1000.);
            if i % 5 == 4 {
                println!(
                    "moved: {} instances, {} tris",
                    r.detail_instances, r.detail_triangles
                )
            }
        }
        perf.sort_by(f64::total_cmp);
        println!("moving camera p50 {:.2}ms p95 {:.2}ms", perf[7], perf[14]);
        r.preview_effects = false;
        r.draw().unwrap();
        let mut fast = vec![];
        for _ in 0..15 {
            r.camera.target[0] += 0.15;
            let start = Instant::now();
            r.draw().unwrap();
            fast.push(start.elapsed().as_secs_f64() * 1000.);
        }
        fast.sort_by(f64::total_cmp);
        println!(
            "fast preview p50 {:.2}ms p95 {:.2}ms; {} details",
            fast[7], fast[14], r.detail_instances
        );
        drop(t);
        drop(r);
        DestroyWindow(hwnd);
    }
}

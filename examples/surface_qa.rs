use std::{
    path::Path,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    environment::Environment,
    material_shader::Fx,
    renderer::{Camera, Renderer},
    world::{self, Batch, Material, MeshScene, TimeColor, Vertex},
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn main() {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Native surface QA hidden").as_ptr(),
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
        let material = Material {
            name: "synthetic".into(),
            texture: None,
            secondary: None,
            fx: Fx::default(),
            transparent: false,
            filtered: true,
            translucent: false,
            two_sided: true,
            layer: 0,
            vertex_alpha: false,
            mask_texture: None,
            mask_index: None,
            water: None,
            water_scale: [1.; 2],
            water_reflection: false,
            water_opacity: 255,
            sunflower: false,
            ignore_light: false,
            scale: [1.; 2],
        };
        let vs = vec![[-2., -2., 0.], [2., -2., 0.], [2., 2., 0.], [-2., 2., 0.]]
            .into_iter()
            .map(|position| Vertex {
                position,
                normal: [0., 0., 1.],
                color: 0xff4080c0,
                uv: [0.5; 2],
                light_uv: [0.5; 2],
                mask_uv: [0.5; 2],
            })
            .collect::<Vec<_>>();
        let scene = MeshScene {
            name: "shader reference swatch".into(),
            batches: vec![Batch {
                material,
                lightmap: None,
                vertices: vs,
                indices: vec![0, 1, 2, 0, 2, 3],
                time_colors: vec![TimeColor::from_streams(Some(0xff4080c0), None); 4],
            }],
            lightmaps: vec![],
            masks: vec![],
            min: [-2., -2., 0.],
            max: [2., 2., 0.],
            vertices: 4,
            triangles: 2,
            missing_mat: 0,
            cells: 1,
            entities: vec![],
            grids: vec![],
            detail_grids: vec![],
        };
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &scene).unwrap();
        r.camera = Camera {
            target: [0.; 3],
            distance: 5.,
            yaw: 0.,
            pitch: 0.,
            hfov: 75.,
            roll: 0.,
        };
        let mut target = r.movie_target(960, 540).unwrap();
        let pixels = r.movie_frame(&mut target).unwrap();
        let c = &pixels[(270 * 960 + 480) * 4..][..3];
        println!("Native 1.3 overbright swatch BGRA {:?}", c);
        for (v, expect) in c.iter().zip([250, 166, 83]) {
            assert!((*v as i32 - expect).abs() <= 2, "color swatch: {:?}", c)
        }
        drop(target);
        drop(r);
        let g = GameRoot::detect().unwrap();
        let cat = Catalog::load(&g).unwrap();
        let scene = world::load_region(&g, &cat.cells, 3594, 1).unwrap();
        let mut r = Renderer::new(DxHwnd(hwnd), 960, 540, &scene).unwrap();
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &cat, &scene);
        let mut target = r.movie_target(960, 540).unwrap();
        for (name, minute) in [("day", 780), ("night", 1380)] {
            r.set_environment(Environment {
                minute,
                rain: 1,
                ..Default::default()
            })
            .unwrap();
            r.set_time(1.).unwrap();
            r.capture_bmp(Path::new(&format!("qa/surface-077-{name}.bmp")))
                .unwrap();
            let a = r.movie_frame(&mut target).unwrap();
            let b = r.movie_frame(&mut target).unwrap();
            assert_eq!(a, b);
            let mut out = Vec::new();
            out.extend(b"BM");
            out.extend((54 + a.len() as u32).to_le_bytes());
            out.extend([0; 4]);
            out.extend(54u32.to_le_bytes());
            out.extend(40u32.to_le_bytes());
            out.extend(960u32.to_le_bytes());
            out.extend((-540i32).to_le_bytes());
            out.extend(1u16.to_le_bytes());
            out.extend(32u16.to_le_bytes());
            out.extend([0; 4]);
            out.extend((a.len() as u32).to_le_bytes());
            out.extend([0; 16]);
            out.extend(&a);
            std::fs::write(format!("qa/surface-077-reflected-{name}.bmp"), out).unwrap();
            r.draw().unwrap();
            assert!(r.reflection_active, "planar water reflection must render");
            println!(
                "{name} {}x{} placed={} missing={} drawcalls={}",
                r.width, r.height, r.placed_count, r.placed_missing, r.draw_calls
            );
        }
        drop(target);
        drop(r);
        DestroyWindow(hwnd);
    }
}

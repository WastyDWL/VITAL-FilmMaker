use std::{
    path::PathBuf,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    model::{ActorModel, ModelRef},
    project::Project,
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
        let p = Project::load(&PathBuf::from("qa/user-native-scene-10-2141.vfs.json")).unwrap();
        let (id, t) = p
            .tracks
            .iter()
            .enumerate()
            .find(|(_, t)| t.name == "HELI")
            .unwrap();
        let time = 599. / 30.;
        let tr = t.sample_actor(time).unwrap();
        let m = ActorModel::load(
            &g,
            ModelRef {
                rf2: t.relative.clone().unwrap(),
                skin: None,
                model_id: None,
            },
        )
        .unwrap();
        let poses = m.posed_vertices(600).unwrap();
        let mut points = vec![];
        for (b, vs) in m.mesh.batches.iter().zip(&poses) {
            if b.material
                .name
                .eq_ignore_ascii_case("STS_CH146_ROTATION_SURFACE")
            {
                println!(
                    "Rotor material: blend={:?}, alpha_test={} texture={:?} verts={}",
                    b.material.fx.blend,
                    b.material.transparent,
                    b.material.texture,
                    vs.len()
                );
                assert_eq!(
                    b.material.fx.blend,
                    vital_filmmaker::material_shader::Blend::Alpha
                );
                assert!(!b.material.transparent);
                for v in vs {
                    points.push([
                        v.position[0] + tr.position[0],
                        v.position[1] + tr.position[1],
                        v.position[2] + tr.position[2],
                    ])
                }
            }
        }
        assert!(!points.is_empty());
        let lo = std::array::from_fn::<f32, 3, _>(|i| {
            points.iter().map(|p| p[i]).fold(f32::INFINITY, f32::min)
        });
        let hi = std::array::from_fn::<f32, 3, _>(|i| {
            points
                .iter()
                .map(|p| p[i])
                .fold(f32::NEG_INFINITY, f32::max)
        });
        println!("Rotor vertices {:?}", points);
        let center = std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5);
        println!("Rotor world bounds {lo:?} {hi:?}");
        let scene = world::load_region(&g, &cat.cells, 1081, 1).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Rotor material QA").as_ptr(),
            WS_POPUP,
            0,
            0,
            800,
            600,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let mut r = Renderer::new(DxHwnd(hwnd), 800, 600, &scene).unwrap();
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &cat, &scene);
        r.add_actor(id, m, tr.clone(), t.start, t.end, t.animation.clone())
            .unwrap();
        r.sync_track(id, t);
        r.transform_actor(id, tr);
        r.camera = Camera {
            target: center,
            distance: 11.,
            yaw: 0.3,
            pitch: 1.02,
            hfov: 66.,
            roll: 0.,
        };
        r.set_time(time).unwrap();
        let name = std::env::args_os().nth(1).unwrap();
        r.capture_bmp(&PathBuf::from(name)).unwrap();
        drop(r);
        DestroyWindow(hwnd);
    }
}

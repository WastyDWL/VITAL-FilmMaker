use std::{
    path::Path,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    environment::Environment,
    model::{ActorModel, ModelRef},
    project::ActorTransform,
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
        let _cat = Catalog::load(&g).unwrap();
        let mut mesh =
            world::load_level(&g, "lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2").unwrap();
        mesh.batches
            .retain(|b| b.material.name.eq_ignore_ascii_case("KIR_ROAD"));
        let mut best = (0., [0.; 3]);
        for b in mesh.batches.iter().filter(|b| b.material.layer == 0) {
            for t in b.indices.chunks_exact(3) {
                let v = [
                    b.vertices[t[0] as usize].position,
                    b.vertices[t[1] as usize].position,
                    b.vertices[t[2] as usize].position,
                ];
                let area = ((v[1][0] - v[0][0]) * (v[2][2] - v[0][2])
                    - (v[2][0] - v[0][0]) * (v[1][2] - v[0][2]))
                    .abs();
                if area > best.0 {
                    best = (
                        area,
                        std::array::from_fn(|i| (v[0][i] + v[1][i] + v[2][i]) / 3.),
                    );
                }
            }
        }
        assert!(best.0 > 1.);
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Shadow QA hidden").as_ptr(),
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
        let p = best.1;
        let model = ActorModel::load(
            &g,
            ModelRef {
                rf2: "rf2/actors/kir_cia.rf2".into(),
                skin: None,
                model_id: None,
            },
        )
        .unwrap();
        assert!(vital_filmmaker::native_shadow::NativeShadowConfig::load(&g)
            .unwrap()
            .description(&model.source.rf2)
            .is_some());
        r.add_actor(
            0,
            model,
            ActorTransform {
                position: p,
                ..Default::default()
            },
            0.,
            30.,
            None,
        )
        .unwrap();
        r.camera = Camera {
            target: [p[0], p[1] + 0.5, p[2]],
            distance: 8.,
            yaw: 0.6,
            pitch: 0.6,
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
        let mut t = r.movie_target(960, 540).unwrap();
        r.bloom_enabled = false;
        r.shadows_enabled = false;
        let before = r.preview_frame(&mut t).unwrap();
        r.capture_bmp(Path::new("qa/shadow-078-off.bmp")).unwrap();
        r.shadows_enabled = true;
        let after = r.preview_frame(&mut t).unwrap();
        assert!(r.shadow_active, "Native sun shadow GPU pass must be active");
        let changed = before
            .chunks_exact(4)
            .zip(after.chunks_exact(4))
            .filter(|(a, b)| a[..3] != b[..3])
            .count();
        println!(
            "Shadow changed {changed} pixels, draw calls {}",
            r.draw_calls
        );
        assert!(
            changed > 20,
            "Native actor shadow must change the real scene image"
        );
        r.capture_bmp(Path::new("qa/shadow-078-on.bmp")).unwrap();
        assert_eq!(after, r.preview_frame(&mut t).unwrap());
        r.set_environment(Environment {
            minute: 1380,
            rain: 1,
            ..Default::default()
        })
        .unwrap();
        r.preview_frame(&mut t).unwrap();
        assert!(!r.shadow_active, "Night sky cannot cast solar shadows");
        drop(t);
        drop(r);
        DestroyWindow(hwnd);
    }
}

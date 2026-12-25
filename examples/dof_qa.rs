//! Hidden GPU QA: two identical-angular-size high-frequency stripe cards at
//! 5m and 20m. Focus must affect the relevant depth, not the whole image.
use std::ptr::{null, null_mut};
use vital_filmmaker::{
    camera_shots::CameraLens,
    material_shader::Fx,
    renderer::{Camera, Renderer},
    world::{Batch, Material, MeshScene, TimeColor, Vertex},
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn material() -> Material {
    Material {
        name: "DOF-qa".into(),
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
    }
}
fn card(z: f32, x0: f32, x1: f32) -> Batch {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut time_colors = Vec::new();
    // These are NDC x fractions for hfov=90; y covers centre 52% of viewport.
    for i in 0..56 {
        let a = (x0 + (x1 - x0) * i as f32 / 56.) * z;
        let b = (x0 + (x1 - x0) * (i + 1) as f32 / 56.) * z;
        let y = 0.28 * z;
        let color = if i % 2 == 0 { 0xffeeeeee } else { 0xff121212 };
        let start = vertices.len() as u32;
        for p in [[a, -y, z], [b, -y, z], [b, y, z], [a, y, z]] {
            vertices.push(Vertex {
                position: p,
                normal: [0., 0., -1.],
                color,
                uv: [0.5; 2],
                light_uv: [0.5; 2],
                mask_uv: [0.5; 2],
            });
            time_colors.push(TimeColor::from_streams(Some(color), None));
        }
        indices.extend([start, start + 1, start + 2, start, start + 2, start + 3]);
    }
    Batch {
        material: material(),
        lightmap: None,
        vertices,
        indices,
        time_colors,
    }
}
fn mean_delta(a: &[u8], b: &[u8], left: bool, w: usize, h: usize) -> f32 {
    let (x0, x1) = if left {
        (w * 22 / 100, w * 42 / 100)
    } else {
        (w * 58 / 100, w * 78 / 100)
    };
    let mut sum = 0u64;
    let mut count = 0;
    for y in h * 35 / 100..h * 65 / 100 {
        for x in x0..x1 {
            let i = (y * w + x) * 4;
            for k in 0..3 {
                sum += a[i + k].abs_diff(b[i + k]) as u64;
                count += 1;
            }
        }
    }
    sum as f32 / count as f32
}
fn main() {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Hidden DOF QA").as_ptr(),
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
        let batches = vec![card(5., -0.7, -0.1), card(20., 0.1, 0.7)];
        let scene = MeshScene {
            name: "DOF cards".into(),
            vertices: batches.iter().map(|b| b.vertices.len()).sum(),
            triangles: batches.iter().map(|b| b.indices.len() / 3).sum(),
            batches,
            lightmaps: vec![],
            masks: vec![],
            min: [-4., -6., 5.],
            max: [14., 6., 20.],
            missing_mat: 0,
            cells: 1,
            entities: vec![],
            grids: vec![],
            detail_grids: vec![],
        };
        let mut r = Renderer::new(DxHwnd(hwnd), 640, 360, &scene).unwrap();
        r.camera = Camera {
            target: [0., 0., 1.],
            distance: 1.,
            yaw: std::f32::consts::PI,
            pitch: 0.,
            hfov: 90.,
            roll: 0.,
        };
        let mut t = r.movie_target(640, 360).unwrap();
        let sharp = r.movie_frame(&mut t).unwrap();
        assert!(!r.dof_active.get());
        assert!(
            r.dof_supported(),
            "actual DOF shaders available on target GPU"
        );
        r.set_camera_lens(CameraLens {
            focus_distance: 5.,
            dof_strength: 1.,
        });
        let near = r.movie_frame(&mut t).unwrap();
        assert!(r.dof_active.get());
        r.set_camera_lens(CameraLens {
            focus_distance: 20.,
            dof_strength: 1.,
        });
        let far = r.movie_frame(&mut t).unwrap();
        assert!(r.dof_active.get());
        let nn = mean_delta(&sharp, &near, true, 640, 360);
        let nf = mean_delta(&sharp, &near, false, 640, 360);
        let fn_ = mean_delta(&sharp, &far, true, 640, 360);
        let ff = mean_delta(&sharp, &far, false, 640, 360);
        println!("focus 5m: left={nn:.3} right={nf:.3}; focus 20m: left={fn_:.3} right={ff:.3}");
        assert!(
            nf > 5. && fn_ > 5.,
            "actual blur must visibly change defocused geometry"
        );
        assert!(
            nn < nf * 0.25 && ff < fn_ * 0.25,
            "correct focal plane remains sharp"
        );
        r.preview_effects = false;
        assert_eq!(
            r.movie_frame(&mut t).unwrap(),
            far,
            "MP4 forces cinematic effects"
        );
        assert_eq!(
            r.preview_frame(&mut t).unwrap(),
            sharp,
            "fast preview omits DOF"
        );
        assert!(!r.dof_active.get());
        r.preview_effects = true;
        r.set_camera_lens(CameraLens::default());
        assert_eq!(
            r.movie_frame(&mut t).unwrap(),
            sharp,
            "DOF-disabled frame must be bit exact"
        );
        // Verify viewport target survives differing export resolution and resize.
        r.set_camera_lens(CameraLens {
            focus_distance: 5.,
            dof_strength: 0.8,
        });
        let mut t2 = r.movie_target(320, 180).unwrap();
        assert_eq!(r.movie_frame(&mut t2).unwrap().len(), 320 * 180 * 4);
        drop(t2);
        drop(t);
        r.resize(512, 288).unwrap();
        drop(r);
        DestroyWindow(hwnd);
    }
}

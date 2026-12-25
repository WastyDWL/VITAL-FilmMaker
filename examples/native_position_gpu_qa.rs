use std::{
    path::PathBuf,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{self, ActorModel},
    movie,
    project::Project,
    renderer::Renderer,
    rig::PoseSample,
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn main() {
    unsafe {
        let pfile = PathBuf::from("qa/user-native-scene-10-2141.vfs.json");
        let p = Project::load(&pfile).unwrap();
        let game = GameRoot::detect().unwrap();
        let cat = Catalog::load(&game).unwrap();
        let meta = p.native_scene.as_ref().unwrap();
        let scene = world::load_region(&game, &cat.cells, meta.smid, 1).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Native scene frame QA").as_ptr(),
            WS_POPUP,
            0,
            0,
            640,
            480,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let mut r = Renderer::new(DxHwnd(hwnd), 640, 480, &scene).unwrap();
        r.environment = p.environment;
        r.load_sky(&game).unwrap();
        r.load_placed(&game, &cat, &scene);
        let mut probes = vec![];
        for (i, t) in p.tracks.iter().enumerate() {
            if let Some(a) = t.actor.clone() {
                match t.kind {
                    Kind::Sid | Kind::Model => {
                        let asset = cat
                            .assets
                            .iter()
                            .find(|x| x.key == t.key && x.kind == t.kind)
                            .unwrap();
                        let src = model::source(asset).unwrap();
                        let native = vital_filmmaker::rf2::PoseTape::read(
                            &std::fs::read(game.0.join(&src.rf2)).unwrap(),
                        )
                        .ok();
                        if let Some(tape) = native {
                            let bones = tape.bone_info();
                            if let Some(z) = bones
                                .iter()
                                .position(|(n, _)| n.eq_ignore_ascii_case("PORT_ZERO"))
                            {
                                probes.push((i, tape, z));
                            }
                        }
                        let m = ActorModel::load(&game, src).unwrap();
                        r.add_actor(i, m, a, t.start, t.end, t.animation.clone())
                            .unwrap();
                        r.sync_track(i, t);
                    }
                    Kind::Particle => {
                        let _ = r.add_effect(
                            &game,
                            i,
                            t.relative.as_deref().unwrap(),
                            a,
                            t.start,
                            Some(t.end),
                        );
                    }
                    _ => {}
                }
            }
        }
        let fallback = r.camera.clone();
        let mut worst = 0f32;
        for f in [
            1., 150., 270., 400., 600., 900., 1200., 1500., 1800., 2100., 2200., 269.25, 599.5,
            1200.75,
        ] {
            let t = (f - 1.) / 30.;
            movie::sample_pose(&mut r, &p, t, &fallback).unwrap();
            let want = p.directed_sample(t).unwrap().pose;
            let actual = r.camera.key(t);
            let up = want.up.unwrap();
            let got = actual.up.unwrap();
            let align = up.iter().zip(got).map(|(a, b)| a * b).sum::<f32>();
            assert!(align > 0.97, "camera up mismatch f={f} {align}");
            for (i, tape, z) in &probes {
                let m = r.bone_matrix(*i, *z).unwrap();
                let err = (m.M41 * m.M41 + m.M42 * m.M42 + m.M43 * m.M43).sqrt();
                worst = worst.max(err);
                let expected = tape
                    .evaluate_sample(
                        PoseSample {
                            frame: f.min((tape.frames() - 1) as f32),
                            previous: None,
                            weight: 1.,
                        },
                        false,
                        &[],
                        &[],
                        &[],
                    )
                    .unwrap()
                    .1[*z];
                println!(
                    "frame={f} model={} PORT_ZERO world residual {:.4} m (native local {:?})",
                    p.tracks[*i].name,
                    err,
                    &expected[3][..3]
                );
            }
            if f.fract() == 0. {
                r.capture_bmp(&PathBuf::from(format!("qa/native-pos-{:04}.bmp", f as u32)))
                    .unwrap();
            }
        }
        println!("Worst native actor origin residual: {worst:.4}m");
        assert!(
            worst < 0.12,
            "Native origin mismatched with RF2 tape ({worst}m)"
        );
        drop(r);
        DestroyWindow(hwnd);
    }
}

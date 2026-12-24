use std::{
    path::Path,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    environment::Environment,
    model::{self, ActorModel},
    movie::{self, Event},
    project::Project,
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
        let source = std::env::args()
            .nth(1)
            .expect("authorized saved scene path");
        let original = Project::load(Path::new(&source)).unwrap();
        let mut p = original.clone();
        let content = serde_json::to_value((&p.tracks, &p.camera)).unwrap();
        let duration = p.duration;
        p.set_duration(15.).unwrap();
        p.set_duration(duration).unwrap();
        assert_eq!(
            content,
            serde_json::to_value((&p.tracks, &p.camera)).unwrap()
        );
        p.set_duration(15.).unwrap();
        p.environment = Environment {
            minute: 19 * 60 + 20,
            sky: None,
            weather: 1,
            rain: 3,
            fog: 0,
            ..Default::default()
        };
        let copy = std::env::current_dir()
            .unwrap()
            .join("qa/scene-075-environment-copy.vfs.json");
        p.save(&copy).unwrap();
        let p = Project::load(&copy).unwrap();
        assert_eq!(
            content,
            serde_json::to_value((&p.tracks, &p.camera)).unwrap()
        );
        assert_eq!(p.duration, 15.);
        assert_eq!(p.environment.minute, 1160);
        let g = GameRoot::detect().unwrap();
        let catalog = Catalog::load(&g).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("User scene copy QA hidden").as_ptr(),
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
        let world_track = p
            .tracks
            .iter()
            .find(|t| matches!(t.kind, Kind::Cell | Kind::Level))
            .unwrap();
        let asset = catalog
            .assets
            .iter()
            .find(|a| a.kind == world_track.kind && a.key == world_track.key)
            .unwrap();
        let scene = if let Some(id) = asset.key.strip_prefix("smid:").and_then(|n| n.parse().ok()) {
            world::load_region(&g, &catalog.cells, id, 1).unwrap()
        } else {
            world::load_level(&g, asset.relative.as_deref().unwrap()).unwrap()
        };
        let mut r = Renderer::new(DxHwnd(hwnd), 640, 360, &scene).unwrap();
        r.environment = p.environment;
        r.load_sky(&g).unwrap();
        r.load_placed(&g, &catalog, &scene);
        let mut loaded = 0;
        for (i, t) in p.tracks.iter().enumerate() {
            if t.kind == Kind::Particle {
                let _ = r
                    .add_effect(
                        &g,
                        i,
                        t.relative.as_deref().unwrap(),
                        t.actor.as_ref().unwrap().clone(),
                        t.start,
                        Some(t.end),
                    )
                    .unwrap();
                r.sync_track(i, t);
            } else if matches!(t.kind, Kind::Sid | Kind::Model) {
                let a = catalog
                    .assets
                    .iter()
                    .find(|a| a.kind == t.kind && a.key == t.key)
                    .unwrap();
                let mut src = model::source(a).unwrap();
                if let Some(s) = &t.rig.skin_override {
                    src.skin = Some(s.clone());
                }
                let mut m = ActorModel::load(&g, src).unwrap();
                m.apply_rig_materials(&g, &t.rig).unwrap();
                r.add_actor(
                    i,
                    m,
                    t.actor.as_ref().unwrap().clone(),
                    t.start,
                    t.end,
                    t.animation.clone(),
                )
                .unwrap();
                r.sync_track(i, t);
                loaded += 1;
            }
        }
        assert_eq!(
            loaded,
            p.tracks
                .iter()
                .filter(|t| matches!(t.kind, Kind::Sid | Kind::Model))
                .count()
        );
        println!("Copied saved project: {} actors/props, {} camera keys, {} audio clips, {} bindings, {} scenery. Source not written.",loaded,p.camera.len(),movie::timeline_audio(&p).len(),p.tracks.iter().filter(|t|t.rig.binding.is_some()).count(),r.placed_count);
        let preset = movie::PRESETS[0];
        let frame_count = preset.frames(p.duration);
        let mut target = r.movie_target(preset.width, preset.height).unwrap();
        let output = std::env::current_dir()
            .unwrap()
            .join("qa/user-scene-075-environment.mp4");
        let worker = movie::Worker::start(
            movie::find_ffmpeg().unwrap(),
            g,
            movie::timeline_audio(&p),
            preset,
            frame_count,
            output.clone(),
        )
        .unwrap();
        match worker.events.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::Ready => {}
            e => panic!("{e:?}"),
        }
        let t = Instant::now();
        let fallback = r.camera.clone();
        for n in 0..frame_count {
            movie::sample_pose(&mut r, &p, n as f32 / preset.fps as f32, &fallback).unwrap();
            worker
                .frames
                .send(r.movie_frame(&mut target).unwrap())
                .unwrap();
        }
        match worker.events.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::Finished(Ok(f)) => assert_eq!(f, output),
            e => panic!("{e:?}"),
        }
        println!("Native saved scene copy: {frame_count} frames of 15 seconds, {:.2}s encoding+, original timeline audio and rainy dusk environment.",t.elapsed().as_secs_f32());
        drop(target);
        drop(r);
        DestroyWindow(hwnd);
    }
}

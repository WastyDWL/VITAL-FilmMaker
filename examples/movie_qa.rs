use std::{
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{self, ActorModel},
    movie::{self, Event, Preset},
    project::{ActorTransform, Project},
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
        let game = GameRoot::detect().unwrap();
        let catalog = Catalog::load(&game).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Vital MP4 QA hidden").as_ptr(),
            WS_POPUP,
            0,
            0,
            480,
            270,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let scene =
            world::load_level(&game, "lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2").unwrap();
        let mut r = Renderer::new(DxHwnd(hwnd), 480, 270, &scene).unwrap();
        r.load_sky(&game).unwrap();
        r.load_placed(&game, &catalog, &scene);
        let asset = catalog
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == "sid:1578")
            .unwrap();
        let model = ActorModel::load(&game, model::source(asset).unwrap()).unwrap();
        let full = std::env::args().any(|a| a == "--full");
        let avi = std::env::args().any(|a| a == "--avi");
        let duration = if avi {
            4.0
        } else if full {
            15.
        } else {
            1.5
        };
        let mut project = Project::default();
        project.set_duration(duration).unwrap();
        let transform = ActorTransform {
            position: r.spawn_point(),
            ..Default::default()
        };
        let id = project.add_actor(asset, 0., transform.clone());
        let clip = catalog
            .assets
            .iter()
            .filter(|a| a.kind == Kind::Animation)
            .filter_map(|a| a.clip.as_ref())
            .find(|c| c.model_id == 124 && c.clip_id == 18)
            .unwrap()
            .clone();
        project.tracks[id].insert_clip(clip.clone(), 0.).unwrap();
        r.add_actor(id, model, transform, 0., duration, Some(clip))
            .unwrap();
        r.sync_track(id, &project.tracks[id]);
        r.focus_actor(id);
        r.camera.distance = 6.;
        r.camera.pitch = 0.15;
        let original = r.camera.clone();
        project.key(r.camera.key(0.));
        r.camera.orbit(65., 5.);
        project.key(r.camera.key(duration));
        r.camera = original.clone();
        let sound = vital_filmmaker::audio::AudioClip::game(&game, "sounds/amb/BIRD1.WAV").unwrap();
        project.add_audio(sound, "Original audio".into(), 0.55);
        assert_eq!(project.duration, duration);
        let preset = if avi {
            movie::AVI_PRESETS[0]
        } else if full {
            movie::PRESETS[0]
        } else {
            Preset {
                width: 640,
                height: 360,
                fps: 24,
            }
        };
        let count = preset.frames(project.duration);
        let path = std::env::current_dir().unwrap().join(if avi {
            "qa/movie-xenus-wmv3-2128.avi"
        } else if full {
            "qa/movie-079-15s.mp4"
        } else {
            "qa/movie-079.mp4"
        });
        r.preview_effects = false;
        r.show_water = false;
        r.show_details = false;
        r.shadows_enabled = false;
        r.bloom_enabled = false;
        r.flares_enabled = false;
        r.use_game_light = false;
        let mut target = r.movie_target(preset.width, preset.height).unwrap();
        let worker = movie::Worker::start(
            movie::find_ffmpeg().unwrap(),
            game.clone(),
            movie::timeline_audio(&project),
            preset,
            count,
            path.clone(),
        )
        .unwrap();
        match worker.events.recv_timeout(Duration::from_secs(30)).unwrap() {
            Event::Ready => {}
            e => panic!("{e:?}"),
        }
        let now = Instant::now();
        let mut previous = None;
        let mut changed = 0;

        for i in 0..count {
            movie::sample_pose(&mut r, &project, i as f32 / preset.fps as f32, &original).unwrap();
            let data = r.movie_frame(&mut target).unwrap();
            assert_eq!(
                data.len(),
                preset.width as usize * preset.height as usize * 4
            );
            assert_eq!((r.width, r.height), (480, 270));
            assert_eq!(r.selected, Some(id));
            assert!(
                !r.preview_effects
                    && !r.show_water
                    && !r.show_details
                    && !r.shadows_enabled
                    && !r.bloom_enabled
                    && !r.flares_enabled
                    && !r.use_game_light
            );
            let signature = data.chunks_exact(4).step_by(19).fold(0u64, |acc, p| {
                acc.wrapping_mul(31)
                    .wrapping_add(p[0] as u64 + 256 * p[1] as u64 + 65536 * p[2] as u64)
            });
            if previous.is_some_and(|s| s != signature) {
                changed += 1;
            }
            previous = Some(signature);
            worker.frames.send(data).unwrap();
        }
        assert!(changed >= count as usize / 2);
        match worker.events.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::Finished(Ok(p)) => assert_eq!(p, path),
            e => panic!("{e:?}"),
        }
        drop(target);
        r.camera = original;
        r.set_time(0.).unwrap();
        r.draw().unwrap();
        let reflection = r.reflection_active;
        println!("VIDEO OK: {} frames, {changed} successive visual changes, output resolution verified; working viewport restored; reflection={reflection}; {:.2}s; file {}",count,now.elapsed().as_secs_f32(),path.display());
        drop(r);
        DestroyWindow(hwnd);
    }
}

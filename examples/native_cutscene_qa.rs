//! Hidden SDK end-to-end: author camera + posed original actor + native sound, export mod package and read it back.
use std::{
    path::PathBuf,
    ptr::{null, null_mut},
};
use vital_filmmaker::{
    asset::{Asset, Catalog, ClipInfo, GameRoot, Kind},
    audio,
    cutscene::{self, NativeExportRequest, NativeSceneSettings, SceneAnchor},
    cutscene_actor,
    model::{ActorModel, ModelRef},
    movie,
    project::{ActorTransform, AnimationSegment, Project},
    renderer::{Camera, Renderer},
    rf2, world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn main() {
    unsafe {
        let game = GameRoot::detect().unwrap();
        let cat = Catalog::load(&game).unwrap();
        let cell = cat.cells.iter().find(|c| c.smid == 3594).unwrap();
        let anchor = SceneAnchor::for_cell(cell, cell);
        let scene = world::load_region(&game, &cat.cells, cell.smid, 0).unwrap();
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Native Cutscene QA").as_ptr(),
            WS_POPUP,
            0,
            0,
            320,
            180,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        let mut r = Renderer::new(DxHwnd(hwnd), 320, 180, &scene).unwrap();
        r.load_sky(&game).unwrap();
        let mut p = Project::default();
        p.fps = 30;
        p.set_duration(0.2).unwrap();
        let rf2path = "rf2/actors/kir_cia.rf2";
        let asset = Asset {
            kind: Kind::Model,
            key: rf2path.into(),
            name: "QA native actor".into(),
            relative: Some(rf2path.into()),
            size: 0,
            clip: None,
            details: vec![],
        };
        let model = ActorModel::load(
            &game,
            ModelRef {
                rf2: rf2path.into(),
                skin: None,
                model_id: None,
            },
        )
        .unwrap();
        let pos = r.spawn_point();
        let tr = ActorTransform {
            position: pos,
            ..Default::default()
        };
        let id = p.add_actor(&asset, 0., tr.clone());
        let clip = ClipInfo {
            model_id: 0,
            clip_id: 0,
            first: 12,
            last: 17,
            fps: 30,
            class: 0,
            parts: 0,
            sound: 0,
        };
        p.tracks[id].segments.push(AnimationSegment {
            start: 0.,
            end: p.duration,
            clip: clip.clone(),
            source_in: 0.,
            rate: 1.,
            repeat: false,
        });
        p.tracks[id].animation = Some(clip.clone());
        r.add_actor(id, model, tr, 0., p.duration, Some(clip))
            .unwrap();
        r.sync_track(id, &p.tracks[id]);
        let mut cam = Camera {
            target: [pos[0], pos[1] + 1.0, pos[2]],
            distance: 8.,
            yaw: 0.3,
            pitch: 0.5,
            hfov: 66.,
            roll: 0.,
        };
        p.key(cam.key(0.));
        cam.yaw += 0.1;
        cam.hfov = 55.;
        p.key(cam.key(p.duration));
        p.add_audio(
            audio::AudioClip::game(&game, "sounds/amb/BIRD1.WAV").unwrap(),
            "SDK ambience".into(),
            0.,
        );
        p.tracks[1].end = p.duration;
        let (model, bones) = r
            .native_actor_bake_info(id, &p.tracks[id], p.duration)
            .unwrap();
        let mut poses = vec![];
        let mut keys = vec![];
        let count = 7;
        for i in 0..count {
            let t = i as f32 / 30.;
            movie::sample_pose(&mut r, &p, t, &cam).unwrap();
            keys.push(p.sample(t).unwrap());
            poses.push(
                (0..bones)
                    .map(|bone| {
                        cutscene_actor::native_bone_matrix(
                            &anchor,
                            r.bone_matrix(id, bone).unwrap(),
                        )
                    })
                    .collect(),
            );
        }
        let source = std::fs::read(game.0.join(&model.rf2)).unwrap();
        let actor = cutscene_actor::bake_actor(
            "ACTOR_QA.RF2",
            &source,
            1,
            8,
            &poses,
            &cutscene_actor::read_skin_map(&game, model.skin.as_deref()).unwrap(),
        )
        .unwrap();
        let mut settings = NativeSceneSettings {
            first: 1,
            fps: 30,
            ..Default::default()
        };
        settings
            .event_definitions
            .insert(10000, "PARTICLES;cutscenes\\10\\heli_landing".into());
        let event = cutscene::NativeParticleCue {
            id: 10000,
            frame: 3,
            position_cm: anchor.native_point(pos),
            forward: [0., 0., 1.],
            up: [0., 1., 0.],
        };
        let events = cutscene::write_native_events(&game, None, 7, &[event]).unwrap();
        let wav = audio::native_cutscene_wav(&game, &movie::timeline_audio(&p), p.duration as f64)
            .unwrap();
        let dest = PathBuf::from("qa").canonicalize().unwrap().join(format!(
            "native-cutscene-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        ));
        let package = cutscene::export_native(
            &game,
            &dest,
            NativeExportRequest {
                name: "VITAL_QA",
                anchor,
                settings: &settings,
                source: None,
                preserve_original_actors: false,
                preserve_original_sound: false,
                editor_samples: &keys,
                actors: &[actor],
                events_rf2: Some(&events),
                sound_wav: Some(&wav),
            },
        )
        .unwrap();
        let package_game = GameRoot(package.path.clone());
        let read_spec = cutscene::scan(&package_game)
            .unwrap()
            .into_iter()
            .find(|s| s.name == "VITAL_QA")
            .unwrap();
        let particle = cutscene::read_native_particle_cues(&package_game, &read_spec).unwrap();
        assert_eq!(particle.len(), 1);
        assert_eq!(particle[0].cue.frame, 3);
        assert_eq!(particle[0].cue.id, 10000);
        let actual = rf2::camera_keys(
            &std::fs::read(package.scene_folder.join("CAMERA.RF2")).unwrap(),
            1,
            7,
            30,
        )
        .unwrap();
        assert_eq!(actual.len(), count);
        for (a, k) in actual.into_iter().zip(keys) {
            let a = anchor.to_editor(a);
            let error = (0..3)
                .map(|i| (a.position[i] - k.position[i]).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!(error < 0.1, "camera position roundtrip {error}");
            assert!((a.hfov_deg - k.hfov_deg).abs() < 0.5);
        }
        let tape =
            rf2::PoseTape::read(&std::fs::read(package.scene_folder.join("ACTOR_QA.RF2")).unwrap())
                .unwrap();
        assert_eq!(tape.frames(), 8);
        let wav = std::fs::read(package.path.join("SOUNDS/CUTSCENES/VITAL_QA.WAV")).unwrap();
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 22050);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        println!("Native cutscene package: {} | {} files, {} frames, original RF2 actor and camera readback; SDK WAV verified",package.path.display(),package.files,count);
        drop(r);
        DestroyWindow(hwnd);
    }
}

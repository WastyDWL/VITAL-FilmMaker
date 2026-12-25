//! Hidden native UI workflow regressions using original installed SDK assets.
use super::*;
use std::time::{Duration, Instant};
unsafe fn fixture() -> (HWND, App) {
    let hwnd = CreateWindowExW(
        0,
        w("STATIC").as_ptr(),
        w("Hidden VITAL studio workflow").as_ptr(),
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
    let game = GameRoot::detect().unwrap();
    let mut a = App::new(Ok(game));
    a.viewport = hwnd;
    let cell = a
        .catalog
        .assets
        .iter()
        .find(|x| x.key == "smid:3594")
        .unwrap()
        .clone();
    a.load(cell, true);
    assert!(a.renderer.is_some(), "{}", a.status);
    a.stream_enabled = false;
    a.preview_effects = false;
    if let Some(g) = a.renderer.as_mut() {
        g.preview_effects = false;
    }
    (hwnd, a)
}
fn close_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f32>()
        .sqrt()
}
fn head(id: usize, a: &App) -> usize {
    vital_filmmaker::rig::head_bone(&a.renderer.as_ref().unwrap().bones(id))
        .unwrap()
        .0
}
#[test]
#[ignore = "requires original SDK and hidden D3D9 workspace"]
fn sdk_actor_instances_ui_editing_ik_and_autosave() {
    unsafe {
        let (hwnd, mut a) = fixture();
        let actor_asset = a
            .catalog
            .assets
            .iter()
            .find(|x| {
                x.kind == Kind::Model
                    && x.relative
                        .as_deref()
                        .is_some_and(|r| r.eq_ignore_ascii_case("rf2/actors/kir_cia.rf2"))
            })
            .unwrap()
            .clone();
        a.add_scene_resource(actor_asset.clone());
        let first = a.actor.unwrap();
        a.add_scene_resource(actor_asset);
        let second = a.actor.unwrap();
        assert_ne!(first, second);
        assert_ne!(
            a.project.tracks[first].rig.uid,
            a.project.tracks[second].rig.uid
        );
        assert_ne!(a.project.tracks[first].name, a.project.tracks[second].name);
        let pos = a.project.tracks[first].actor.as_ref().unwrap().position;
        let tr = &mut a.project.tracks[second].actor.as_mut().unwrap();
        tr.position = [pos[0] + 3., pos[1], pos[2]];
        a.renderer
            .as_mut()
            .unwrap()
            .transform_actor(second, tr.clone());
        a.t = 0.25;
        a.apply_time();
        let second_before = serde_json::to_vec(&a.project.tracks[second]).unwrap();
        let second_head = a
            .renderer
            .as_ref()
            .unwrap()
            .bone_position(second, head(second, &a))
            .unwrap();
        a.select_actor(Some(first));
        a.set_bone_panel();
        let h = head(first, &a);
        a.select_bone(h);
        let head_before = a.renderer.as_ref().unwrap().bone_matrix(first, h).unwrap();
        a.action(hwnd, Action::BoneDelta(true, 1, 25.));
        a.apply_time();
        let head_after = a.renderer.as_ref().unwrap().bone_matrix(first, h).unwrap();
        assert_ne!(
            head_before, head_after,
            "Selected actor head did not update"
        );
        assert_eq!(
            second_before,
            serde_json::to_vec(&a.project.tracks[second]).unwrap()
        );
        assert!(
            close_distance(
                second_head,
                a.renderer
                    .as_ref()
                    .unwrap()
                    .bone_position(second, head(second, &a))
                    .unwrap()
            ) < 0.0001
        );
        let info = a.renderer.as_ref().unwrap().bones(first);
        let limb = (0..info.len())
            .filter_map(|i| vital_filmmaker::rig::limb_chain(&info, i))
            .find(|(_, n)| {
                vital_filmmaker::rig::anatomical_kind(n)
                    == Some(vital_filmmaker::rig::LimbKind::RightArm)
            })
            .unwrap()
            .0;
        let tip = a
            .renderer
            .as_ref()
            .unwrap()
            .bone_position(first, limb[2])
            .unwrap();
        a.set_ik_target(first, limb[2], None);
        assert_eq!(a.project.tracks[first].rig.ik.len(), 1);
        assert!(a.project.tracks[second].rig.ik.is_empty());
        let pelvis = info
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().contains("pelvis"))
            .expect("native pelvis");
        a.select_bone(pelvis);
        a.action(hwnd, Action::BoneDelta(true, 1, 10.));
        a.apply_time();
        let after = a
            .renderer
            .as_ref()
            .unwrap()
            .bone_position(first, limb[2])
            .unwrap();
        assert!(
            close_distance(tip, after) < 0.12,
            "IK pin residual {}m",
            close_distance(tip, after)
        );
        assert_eq!(
            second_before,
            serde_json::to_vec(&a.project.tracks[second]).unwrap()
        );
        let temp = std::env::temp_dir().join(format!(
            "vital-ui-{}-{}.vfs.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        ));
        a.project.save(&temp).unwrap();
        let original = std::fs::read(&temp).unwrap();
        a.file = Some(temp.clone());
        a.action(hwnd, Action::BoneDelta(true, 1, 10.));
        a.autosave_at = Instant::now() - Duration::from_secs(61);
        a.maybe_autosave();
        assert_eq!(
            original,
            std::fs::read(&temp).unwrap(),
            "autosave overwrote original project"
        );
        let recovery = temp.with_extension("autosave.vfs.json");
        let loaded = Project::load(&recovery).unwrap();
        assert_eq!(
            loaded.tracks[first].rig.uid,
            a.project.tracks[first].rig.uid
        );
        assert_eq!(
            loaded.tracks[second].rig.uid,
            a.project.tracks[second].rig.uid
        );
        println!("UI actor isolation, pelvis IK, independent persisted IDs and non-destructive autosave passed");
        drop(a);
        DestroyWindow(hwnd);
    }
}
#[test]
#[ignore = "requires original SDK, FFmpeg and hidden D3D9 workspace"]
fn sdk_two_queued_exports_restore_working_scene() {
    unsafe {
        let (hwnd, mut a) = fixture();
        a.project.set_duration(0.25).unwrap();
        let camera = a.renderer.as_ref().unwrap().camera.clone();
        let preset = movie::Preset {
            width: 320,
            height: 180,
            fps: 24,
        };
        let mut one = a.project.clone();
        one.key(camera.key(0.));
        let mut two = one.clone();
        let mut cam = camera.clone();
        cam.yaw += 0.4;
        two.director.main_lens.focus_distance = 5.;
        two.key(cam.key(0.));
        let folder = std::env::current_dir().unwrap().join("qa").join(format!(
            "queue-workflow-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        ));
        std::fs::create_dir(&folder).unwrap();
        let out1 = folder.join("one.mp4");
        let out2 = folder.join("two.mp4");
        let oneid = a
            .render_queue
            .enqueue(one, preset, movie::Quality::Draft, out1.clone())
            .unwrap();
        let twoid = a
            .render_queue
            .enqueue(two, preset, movie::Quality::Standard, out2.clone())
            .unwrap();
        assert_ne!(oneid, twoid);
        let original = serde_json::to_vec(&a.project).unwrap();
        let pose = a.renderer.as_ref().unwrap().camera.position();
        a.start_queue(hwnd);
        let started = Instant::now();
        while a.export.is_some() && started.elapsed() < Duration::from_secs(120) {
            a.movie_tick(hwnd);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(a.export.is_none(), "queue timed out");
        assert!(out1.is_file() && out2.is_file(), "{}", a.status);
        assert!(a
            .render_queue
            .jobs()
            .iter()
            .all(|j| j.state == movie::RenderJobState::Finished));
        assert_eq!(
            original,
            serde_json::to_vec(&a.project).unwrap(),
            "working project changed by queue"
        );
        assert!(close_distance(pose, a.renderer.as_ref().unwrap().camera.position()) < 0.001);
        println!(
            "Actual two-job UI render queue restored original project: {}",
            folder.display()
        );
        drop(a);
        DestroyWindow(hwnd);
    }
}

#[test]
#[ignore = "requires original SDK and hidden D3D9 viewport"]
fn sdk_original_scene_import_opens_authored_cell() {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("Native scene import QA").as_ptr(),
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
        let mut a = App::new(Ok(GameRoot::detect().unwrap()));
        a.viewport = hwnd;
        let spec = a
            .catalog
            .scenes
            .iter()
            .find(|s| s.name == "10")
            .unwrap()
            .clone();
        assert!(a.scene_smid().is_none());
        a.open_native_spec(hwnd, spec.clone());
        assert_eq!(a.scene_smid(), Some(1081), "{}", a.status);
        assert_eq!(a.project.native_scene.as_ref().unwrap().smid, 1081);
        assert_eq!(a.project.name, "SCENE-10");
        assert_eq!(a.project.subtitles.cues.len(), 8, "{}", a.status);
        assert!(a.project.burn_subtitles);
        let cue = &a.project.subtitles.cues[0];
        assert_eq!(a.project.subtitles.active((cue.start + cue.end) * 0.5).len(), 1);
        assert!(a.project.subtitles.active(0.).is_empty());
        a.t=(cue.start+cue.end)*0.5;
        a.seek_dirty=true;
        a.apply_time();
        assert!(!a.status.starts_with("GPU:"), "{}", a.status);
        a.draw_view();
        assert!(!a.status.starts_with("GPU:"), "{}", a.status);
        assert!(!a.project.camera.is_empty());
        assert_eq!(
            a.project
                .native_scene
                .as_ref()
                .unwrap()
                .original_actors
                .len(),
            spec.actors.len()
        );
        let renderer = a.renderer.as_ref().unwrap();
        let missing: Vec<_> = a
            .project
            .tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| t.actor.is_some() && !renderer.has_scene_object(*i))
            .map(|(_, t)| t.name.clone())
            .collect();
        assert!(
            missing.is_empty(),
            "Missing native scene objects: {:?}",
            missing
        );
        println!("Original SCENE-10 automatically opened authentic SMID 1081, {} native actors, {} camera keys",spec.actors.len(),a.project.camera.len());
        drop(a);
        DestroyWindow(hwnd);
    }
}

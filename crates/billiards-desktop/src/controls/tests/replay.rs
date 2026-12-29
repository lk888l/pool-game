use super::*;
use KeyCode::*;

fn after_soft_shot() -> Player {
    let mut p = Player::position_play();
    p.push(200.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    p
}

#[test]
fn unedited_replays_start_at_each_shots_original_sight_line_and_lens() {
    let mut p = Player::position_play();
    p.load_profile("(aim: (side_spin_mode: BridgePivot))");
    p.frame(&[], true, Vec2::Y * 360.);
    p.frame(&[], false, Vec2::ZERO);
    p.scroll(3.);
    p.frame(&[], false, Vec2::new(220., 110.));
    p.frame(&[KeyE], false, Vec2::X * 65.);
    p.frame(&[], false, Vec2::ZERO);
    let first = p.view();
    let lens = |p: &Player| {
        p.app
            .world()
            .get::<Projection>(p.camera)
            .unwrap()
            .get_clip_from_view()
    };
    let projection = lens(&p);
    let sight = p.controls().direction();
    p.push(240.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    assert_ne!(p.clip().impact.shot.direction.z, sight.z);
    p.frame(&[], false, Vec2::new(410., -100.));
    p.scroll(-3.);
    p.key(KeyR);
    assert_eq!(p.view(), first);
    assert_eq!(lens(&p), projection);
    assert_eq!(p.replay_camera().focus, p.clip().anchor);
    p.key(KeyV);
    p.key(KeyO);
    p.key(KeyR);
    assert!(
        p.app
            .world()
            .resource::<Replay>()
            .remembered_camera
            .is_none()
    );
    let second = p.view();
    assert_ne!(second, first);
    p.key(KeyT);
    p.settle();
    p.key(KeyR);
    assert_eq!(p.view(), second);
    assert_eq!(p.replay_camera().focus, p.clip().anchor);
}

#[test]
fn manual_replay_view_survives_shots_retries_and_racks_without_playback_state() {
    let mut p = after_soft_shot();
    p.key(KeyR);
    p.key(Space);
    p.key(ArrowDown);
    p.key(ArrowRight);
    let start = p.replay_camera();
    p.frame(&[KeyV], false, Vec2::new(150., -330.));
    let moved = p.replay_camera();
    assert_ne!(start.focus, moved.focus);
    assert_eq!(start.pose().rotation, moved.pose().rotation);
    p.frame(&[], false, Vec2::new(666., 320.));
    p.frame(&[], true, Vec2::Y * 190.);
    p.frame(&[], false, Vec2::ZERO);
    p.scroll(-4.);
    let saved = p.replay_camera();
    assert_eq!(saved.focus, moved.focus);
    assert_ne!(saved.yaw, start.yaw);
    assert_ne!(saved.elevation, start.elevation);
    assert_ne!(saved.distance, start.distance);
    assert_ne!(saved.zoom, start.zoom);
    let check = |p: &Player| {
        let replay = p.app.world().resource::<Replay>();
        let player = replay.player.as_ref().unwrap();
        assert_eq!(player.time, 0.);
        assert!(!player.paused && player.speed == 1.);
        assert_eq!(p.view(), saved.pose());
        assert_eq!(p.replay_camera(), saved);
    };
    p.key(KeyO);
    assert_ne!(p.replay_camera(), saved);
    p.key(Escape);
    p.frame(&[], false, Vec2::X * -77.);
    p.key(KeyT);
    p.settle();
    assert_ne!(p.clip().anchor, saved.focus);
    p.key(KeyR);
    check(&p);
    p.key(KeyR);
    p.key(F1);
    p.key(KeyR);
    check(&p);
    p.key(KeyR);
    p.overview();
    p.key(Digit9);
    p.key(KeyR);
    check(&p);
    p.key(KeyR);
    p.reset_layout();
    p.key(KeyR);
    assert!(p.app.world().resource::<Replay>().player.is_none());
    p.key(KeyT);
    p.settle();
    p.key(KeyR);
    check(&p);
}

#[test]
fn replay_presets_are_temporary_and_v_and_s_do_not_seek_or_resume() {
    let mut p = Player::new();
    let world = p.app.world_mut();
    assert!(
        world
            .resource_mut::<SimState>()
            .place_ball("cue", Point::new(0., 0.54))
    );
    world.resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_2;
    p.key(KeyT);
    p.settle();
    p.key(KeyR);
    p.frame(&[], false, Vec2::splat(50.));
    let saved = p.replay_camera();
    p.key(KeyF);
    p.key(KeyX);
    p.key(Space);
    let preset = p.replay_camera();
    let at = p
        .app
        .world()
        .resource::<Replay>()
        .player
        .as_ref()
        .unwrap()
        .time;
    for key in [KeyV, KeyS, KeyW, KeyA, KeyD, KeyQ, KeyE] {
        p.key(key);
        assert_eq!(p.replay_camera(), preset);
        let replay = p.app.world().resource::<Replay>();
        let player = replay.player.as_ref().unwrap();
        assert_eq!(player.time, at);
        assert!(player.paused && player.speed == 0.25);
        assert_eq!(replay.remembered_camera, Some(saved));
    }
    p.key(KeyR);
    p.key(KeyR);
    assert_eq!(p.replay_camera(), saved);
    p.key(KeyX);
    p.key(Space);
    p.frame(&[KeyV], false, Vec2::X * 40.);
    let moved = p.replay_camera();
    assert_ne!(moved.focus, preset.focus);
    assert_eq!(moved.focus.y, preset.focus.y);
    assert_eq!(moved.pose().rotation, preset.pose().rotation);
    p.frame(&[], false, Vec2::Y * 100.);
    let custom = p.replay_camera();
    assert_eq!(custom.focus, moved.focus);
    assert_eq!(custom.distance, preset.distance);
    assert_ne!(custom.elevation, preset.elevation);
    let replay = p.app.world().resource::<Replay>();
    assert!(replay.player.as_ref().unwrap().paused);
    assert_eq!(replay.player.as_ref().unwrap().time, at);
    p.key(KeyF);
    p.key(KeyR);
    p.key(KeyR);
    assert_eq!(p.replay_camera(), custom);
}

#[test]
fn live_observer_and_replay_have_independent_cameras_even_after_a_retry() {
    let mut p = after_soft_shot();
    p.frame(&[KeyV], false, Vec2::new(-75., -130.));
    p.frame(&[], false, Vec2::new(-30., 240.));
    let live = p.observer();
    p.key(KeyR);
    assert_eq!(p.replay_camera(), p.clip().camera);
    p.frame(&[KeyV], false, Vec2::new(130., -190.));
    let replay = p.replay_camera();
    assert_ne!(live, replay);
    p.key(KeyS);
    assert_eq!(p.replay_camera(), replay);
    p.key(KeyR);
    assert_eq!(p.view(), live.pose());
    p.key(F1);
    assert_eq!(p.view(), live.pose());
    p.key(KeyT);
    assert_eq!(p.observer(), live);
    assert!(p.controls().last_shot.is_none());
    p.key(KeyR);
    assert_eq!(p.replay_camera(), replay);
    p.key(Escape);
    p.key(KeyS);
    assert_eq!(p.view(), p.clip().camera.pose());
    assert!(p.controls().withdrawal().is_none());
}

#[test]
fn replay_camera_is_absent_from_settings_and_a_new_app() {
    let path = std::env::temp_dir().join(format!("pool-observer-{}.ron", std::process::id()));
    let file = path.with_extension("player.ron");
    let save = |p: &mut Player| {
        p.key(F2);
        p.key(F2);
        p.frame(&[], false, Vec2::ZERO);
        assert!(!p.app.world().resource::<Settings>().save_failed);
        std::fs::read(&file).unwrap()
    };
    let mut p = after_soft_shot();
    p.app.insert_resource(Settings::load(&path));
    let before = save(&mut p);
    p.key(KeyR);
    p.frame(&[KeyV], false, Vec2::new(180., -400.));
    let custom = p.replay_camera();
    p.key(Escape);
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(save(&mut p), before);
    drop(p);
    let mut p = after_soft_shot();
    p.app.insert_resource(Settings::load(&path));
    assert!(
        p.app
            .world()
            .resource::<Replay>()
            .remembered_camera
            .is_none()
    );
    p.key(KeyR);
    assert_ne!(p.replay_camera(), custom);
    assert_eq!(p.replay_camera(), p.clip().camera);
    assert_eq!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn replay_can_open_before_the_next_shots_first_fixed_step() {
    use bevy::time::TimeUpdateStrategy::ManualDuration;
    use std::time::Duration;

    let mut p = after_soft_shot();
    let first = p.clip().impact;
    let release = p.clip().cue_release();
    p.frame(&[KeyS], false, Vec2::Y * 20.);
    p.app.insert_resource(ManualDuration(Duration::ZERO));
    p.held_motion(-Vec2::Y * 20.);
    let second = p.controls().last_shot.unwrap();
    assert_ne!(first.shot, second);
    assert!(
        p.app
            .world()
            .resource::<Session>()
            .active_report()
            .is_none()
    );
    p.app
        .world_mut()
        .resource_mut::<Messages<CueImpact>>()
        .clear();
    p.key(KeyR);
    let playing = |p: &Player| {
        let (clip, _) = p.app.world().resource::<Replay>().active().unwrap();
        assert_eq!(clip.impact, first);
        assert_eq!(clip.cue_release(), release);
    };
    playing(&p);
    p.app
        .insert_resource(ManualDuration(Duration::from_millis(20)));
    p.frame(&[], false, Vec2::ZERO);
    playing(&p);
    assert_eq!(p.clip().impact.shot, second);
    assert_eq!(p.clip().cue_release(), Some(0.));
    assert!(p.app.world().resource::<Messages<CueImpact>>().is_empty());

    p.reset_layout();
    p.key(KeyR);
    let replay = p.app.world().resource::<Replay>();
    assert!(replay.active().is_none() && replay.notice > 0.);
}

#[test]
fn replay_stays_on_the_first_shot_while_a_live_scratch_settles() {
    let mut p = after_soft_shot();
    let first = p.clip().impact;
    let end = p.clip().pose("cue", p.clip().duration()).unwrap();
    let release = p.clip().cue_release().unwrap();

    let world = p.app.world_mut();
    assert!(
        world
            .resource_mut::<SimState>()
            .place_ball("cue", Point::default())
    );
    world.resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_2;
    p.key(KeyT);
    let second = p.clip().impact;
    assert_ne!(first, second);
    let live = p.ball("cue");
    p.key(KeyR);
    let (clip, player) = p.app.world().resource::<Replay>().active().unwrap();
    assert_eq!(clip.impact, first);
    assert_eq!(player.time, 0.);
    assert_eq!(clip.cue_release(), Some(release));
    p.key(KeyR);
    assert!(p.app.world().resource::<Replay>().active().is_none());
    assert!(p.ball("cue").z > live.z);
    assert_eq!(
        p.app.world().resource::<Session>().phase(),
        SessionPhase::InMotion
    );

    p.key(KeyR);
    p.key(Space);
    p.settle();
    p.frame(&[], false, Vec2::ZERO);
    let world = p.app.world();
    let (clip, player) = world.resource::<Replay>().active().unwrap();
    assert!(player.paused && player.time == 0.);
    assert_eq!(clip.impact, first);
    assert_eq!(clip.pose("cue", clip.duration()), Some(end));
    assert!(clip.pots.is_empty());
    assert_eq!(
        world.resource::<Session>().last_report().unwrap().command,
        second.shot
    );
    assert_eq!(p.ball("cue"), Point::default());

    p.key(Escape);
    assert!(p.app.world().resource::<Replay>().active().is_none());
    assert_eq!(p.ball("cue"), Point::default());
    p.key(KeyR);
    p.key(KeyF);
    let (clip, player) = p.app.world().resource::<Replay>().active().unwrap();
    assert_eq!(clip.impact, second);
    assert_eq!(clip.pots.len(), 1);
    assert_eq!(player.speed, 0.25);
    assert!(clip.pose("cue", clip.duration()).unwrap().position.y < -0.24);
}

#[test]
fn only_the_replayed_shot_sounds_while_live_contacts_are_recorded() {
    let mut p = after_soft_shot();
    let first = p.clip().impact;
    let strike = p.clip().strike_time();
    p.key(KeyT);
    p.key(KeyR);
    let world = p.app.world_mut();
    world.resource_mut::<Messages<CueImpact>>().clear();
    world.resource_mut::<Messages<TableImpact>>().clear();
    world.resource_mut::<Replay>().player.as_mut().unwrap().time = strike - 0.01;
    p.frame(&[], false, Vec2::ZERO);
    let mut sounds = p.app.world_mut().resource_mut::<Messages<CueImpact>>();
    assert_eq!(sounds.drain().collect::<Vec<_>>(), [first]);

    // Run fixed steps without frame-level message cleanup so a stray sound cannot expire.
    p.key(Space);
    p.settle();
    let world = p.app.world();
    let report = world.resource::<Session>().last_report().unwrap();
    assert!(!report.impacts.is_empty());
    assert_eq!(p.clip().contacts, report.impacts);
    assert!(world.resource::<Messages<TableImpact>>().is_empty());
}

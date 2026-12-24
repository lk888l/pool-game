use super::*;
use KeyCode::*;
use billiards_game::Rack;

#[test]
fn retry_restores_the_manual_address_and_lens_with_the_latest_cue_feel() {
    let mut p = Player::position_play();
    p.equip(CueKind::Jump, 9, TipHardness::Hard);
    {
        let mut c = p.app.world_mut().resource_mut::<Controls>();
        c.yaw = 0.36;
        c.elevation = 0.32;
        c.distance = 1.43;
        c.zoom = 1.27;
    }
    p.frame(&[KeyE], false, Vec2::new(48., -24.));
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[KeyB], false, Vec2::NEG_Y * 85.);
    p.frame(&[], false, Vec2::ZERO);
    let view = |p: &Player| {
        let c = p.controls();
        (c.yaw, c.elevation, c.distance, c.zoom, c.requested())
    };
    let original = view(&p);
    let cue = p.cue_pose().unwrap();
    let start = p.ball("cue");
    p.push(500.);
    p.settle();
    assert_ne!(p.ball("cue"), start);
    assert!(p.controls().holding_cue());
    p.frame(&[KeyS, F1], false, Vec2::splat(150.));
    assert!(p.controls().finish.is_none() && p.controls().withdrawal().is_none());
    assert_eq!(p.ball("cue"), start);
    assert_eq!(p.cue_pose(), Some(cue));

    // Change the player profile and the lens, then cancel a new backswing.
    p.load_profile("(cue: Snooker, cue_profiles: {Jump: (hardness: 5, tip: Soft)})");
    p.app.world_mut().resource_mut::<Controls>().distance = 0.85;
    p.frame(&[], true, Vec2::Y * 80.);
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[], false, Vec2::splat(80.));
    p.frame(&[KeyS], false, Vec2::Y * 30.);
    p.frame(&[], false, Vec2::ZERO);
    assert_ne!(view(&p), original);
    p.key(F1);
    let settings = p.app.world().resource::<Settings>();
    assert_eq!(settings.cue(), CueKind::Jump);
    assert_eq!(settings.profile().hardness, 5);
    assert_eq!(settings.profile().tip, TipHardness::Soft);
    assert_eq!(view(&p), original);
    assert_eq!(p.cue_pose(), Some(cue));
    p.key(KeyT);
    assert_eq!(p.clip().impact.profile.hardness, 5);
    assert_eq!(p.clip().impact.shot.speed_mps, 2.);
}

#[test]
fn retry_brings_back_the_edited_nine_ball_rack_and_the_borrowed_break_cue() {
    let mut p = Player::new();
    p.overview();
    p.key(Digit9);
    p.point_at(p.ball("9"), true);
    let target = Point::new(-0.10, 0.23);
    p.point_at(target, true);
    p.point_at(target, false);
    assert!((p.ball("9") - target).length() < 1e-5);
    let layout = |p: &Player| {
        p.app
            .world()
            .resource::<SimState>()
            .balls
            .iter()
            .map(|(id, b)| (id.clone(), b.position, b.rotation))
            .collect::<Vec<_>>()
    };
    let original = layout(&p);
    p.frame(&[KeyB, ShiftLeft, KeyT], false, Vec2::ZERO);
    assert_eq!(p.clip().impact.shot.speed_mps, 11.);
    p.settle();
    p.key(Digit4);
    assert_eq!(layout(&p).len(), 5);
    for _ in 0..2 {
        p.key(F3);
        assert_ne!(layout(&p), original);
        p.key(F1);
        let world = p.app.world();
        assert_eq!(world.resource::<Session>().current_rack(), Some(Rack::Nine));
        assert_eq!(world.resource::<Session>().rack_template(), None);
        assert_eq!(layout(&p), original);
        assert!(!p.controls().overview && p.cue_pose().is_some());
        assert!(world.resource::<Settings>().quick_break == QuickBreak::Armed);
        assert_eq!(world.resource::<Settings>().cue(), CueKind::Break);
        assert!(world.resource::<Messages<CueImpact>>().is_empty());
    }
    p.push(240.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.app.world().resource::<Settings>().cue(), CueKind::Chinese);
}

#[test]
fn retry_uses_only_the_last_completed_shot_and_never_queues_while_busy() {
    let mut p = Player::position_play();
    p.key(F1);
    assert!(p.controls().retry_notice > 0.);
    p.push(200.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();

    let start = Point::new(0., 0.54);
    let world = p.app.world_mut();
    assert!(world.resource_mut::<SimState>().place_ball("cue", start));
    world.resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_2;
    p.key(KeyT);
    p.key(F1);
    assert_eq!(
        p.app.world().resource::<Session>().phase(),
        SessionPhase::InMotion
    );
    p.settle();
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.ball("cue"), Point::default());
    assert_eq!(p.clip().pots.len(), 1);

    p.key(KeyR);
    p.key(F1);
    assert!(p.app.world().resource::<Replay>().active().is_some());
    p.key(KeyR);
    for key in [F2, F1, KeyK, F1, Escape, Escape] {
        p.key(key);
        assert_eq!(p.ball("cue"), Point::default());
    }
    p.app
        .world_mut()
        .get_mut::<Window>(p.window)
        .unwrap()
        .focused = false;
    p.key(F1);
    assert_eq!(p.ball("cue"), Point::default());
    p.app
        .world_mut()
        .get_mut::<Window>(p.window)
        .unwrap()
        .focused = true;
    p.frame(&[], true, Vec2::ZERO);
    p.key(F1);
    assert_eq!(p.ball("cue"), start);
    p.key(KeyR);
    let (clip, _) = p.app.world().resource::<Replay>().active().unwrap();
    assert_eq!(clip.pots.len(), 1);
    assert_eq!(clip.pose("cue", 0.).unwrap().position.z, start.z);
}

#[test]
fn retry_recomputes_rail_clearance_without_overwriting_the_requested_low_tip() {
    let mut p = Player::position_play();
    p.load_profile("(cue_speeds_mps: {Chinese: 0.35})");
    let world = p.app.world_mut();
    let table = &world.resource::<Session>().setup().table;
    let rail = Point::new(table.ball_radius_m - 0.5 * table.length_m, 0.);
    assert!(world.resource_mut::<SimState>().place_ball("cue", rail));
    p.frame(&[KeyE], false, Vec2::new(64., 96.));
    p.frame(&[], false, Vec2::ZERO);
    let wanted = p.controls().requested();
    let actual = p.controls().resolved.unwrap();
    assert!(wanted.tip.height < 0. && actual.tip.height > 0.);
    p.key(KeyT);
    p.settle();
    p.key(F1);
    assert_eq!(p.controls().requested(), wanted);
    assert_eq!(p.controls().resolved, Some(actual));
    assert!(p.controls().auto_adjusted());
}

#[test]
fn retry_respects_the_new_rack_before_tick_one_and_keeps_it_after_a_cancelled_shot() {
    use bevy::time::TimeUpdateStrategy::ManualDuration;
    use std::time::Duration;

    let mut p = Player::new();
    p.load_profile("(cue_speeds_mps: {Chinese: 0.25})");
    p.overview();
    p.app.insert_resource(ManualDuration(Duration::ZERO));
    p.key(Digit6);
    assert!(p.app.world().resource::<Session>().reset_pending());
    assert_eq!(p.app.world().resource::<SimState>().balls.len(), 16);
    p.key(KeyT);
    p.settle();
    let original = p.clip().pose("cue", 0.).unwrap();
    assert_ne!(p.ball("cue").x, original.position.x);

    // Reserve another shot but reset before it can actually start.
    p.key(KeyT);
    p.reset_layout();
    p.app
        .insert_resource(ManualDuration(Duration::from_millis(20)));
    p.frame(&[], false, Vec2::ZERO);
    p.key(Digit4);
    assert_eq!(p.app.world().resource::<SimState>().balls.len(), 5);
    p.app.insert_resource(ManualDuration(Duration::ZERO));
    p.key(F1);
    // Both the new rack and the saved lens must switch in one fixed tick.
    assert!(p.controls().overview);
    assert_eq!(
        p.app.world().resource::<Session>().current_rack(),
        Some(Rack::Four)
    );
    p.app
        .insert_resource(ManualDuration(Duration::from_millis(20)));
    p.frame(&[], false, Vec2::ZERO);
    let world = p.app.world();
    assert_eq!(world.resource::<Session>().current_rack(), Some(Rack::Six));
    assert_eq!(world.resource::<Session>().rack_template(), Some(Rack::Six));
    let sim = world.resource::<SimState>();
    assert_eq!(sim.balls.len(), 7);
    assert_eq!(sim.poses("cue"), Some([original; 2]));
    assert!(!p.controls().overview && p.cue_pose().is_some());
    assert!(world.resource::<Replay>().clip.is_none());
}

use super::*;
use KeyCode::*;

fn address(p: &Player) -> OrbitCamera {
    let world = p.app.world();
    let focus = p.controls().cue_origin(world.resource(), world.resource());
    p.controls().camera(focus)
}

#[test]
fn w_sets_the_drag_minimum_once_without_disturbing_the_address() {
    let mut p = Player::new();
    p.scroll(-3.);
    p.frame(&[], true, Vec2::Y * 900.);
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[], false, Vec2::new(70., 55.));
    p.frame(&[KeyE], false, Vec2::new(64., -50.));
    p.frame(&[], false, Vec2::ZERO);
    let mut expected = address(&p);
    assert_eq!(expected.zoom, 2.);
    expected.zoom = 0.5;
    let cue = p.cue_pose();
    let tip = p.controls().tip();
    p.frame(&[KeyW], false, Vec2::splat(150.));
    assert_eq!(p.view(), expected.pose());
    assert_eq!(p.cue_pose(), cue);
    assert_eq!(p.controls().tip(), tip);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(address(&p), expected);

    p.frame(&[KeyW], true, Vec2::Y * 320.);
    assert_eq!(p.controls().zoom, 0.5);
    p.held_motion(Vec2::Y * 320.);
    assert_eq!(p.controls().zoom, 1.);
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[KeyW, KeyT], false, Vec2::ZERO);
    assert_eq!(p.clip().camera, expected);
    p.settle();
    p.key(F1);
    assert_eq!(p.view(), expected.pose());
}

#[test]
fn w_does_not_start_a_drag_with_the_recapture_click() {
    let mut p = Player::new();
    p.key(Escape);
    p.frame(&[], true, Vec2::ZERO);
    p.frame(&[KeyW], true, Vec2::ZERO);
    assert!(!p.controls().zooming);
    p.held_motion(Vec2::Y * 320.);
    assert_eq!(p.controls().zoom, camera::MIN_ZOOM);
}

#[test]
fn w_during_a_stroke_keeps_the_gesture_and_strike_unchanged() {
    let hit = |wide| {
        let mut p = Player::position_play();
        p.frame(&[KeyS], false, Vec2::Y * 100.);
        let keys: &[KeyCode] = if wide { &[KeyS, KeyW] } else { &[KeyS] };
        p.frame(keys, false, Vec2::NEG_Y * 40.);
        let gap = p.controls().withdrawal().unwrap();
        p.held_motion(Vec2::NEG_Y * 60.);
        assert!(p.controls().holding_cue());
        assert_eq!(p.clip().camera.zoom, if wide { 0.5 } else { DEFAULT_ZOOM });
        (gap, p.clip().impact.shot, p.cue_pose())
    };
    assert_eq!(hit(false), hit(true));
}

#[test]
fn w_is_ignored_by_other_modes_and_after_contact() {
    let mut p = Player::new();
    for key in [KeyE, KeyB, KeyM] {
        p.frame(&[key, KeyW], false, Vec2::ZERO);
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.controls().zoom, DEFAULT_ZOOM);
    }
    for (enter, exit) in [(KeyO, KeyO), (KeyV, KeyS), (F2, Escape)] {
        p.key(enter);
        let view = p.view();
        p.key(KeyW);
        assert_eq!(p.view(), view);
        p.key(exit);
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.controls().zoom, DEFAULT_ZOOM);
    }
    p.key(KeyT);
    p.key(KeyW);
    assert_eq!(p.controls().zoom, DEFAULT_ZOOM);
    p.settle();
    p.key(KeyR);
    let replay = p.replay_camera();
    p.key(KeyW);
    assert_eq!(p.replay_camera(), replay);
    assert_eq!(p.controls().zoom, DEFAULT_ZOOM);
}

#[test]
fn rolling_follows_the_ball_but_the_cue_and_replay_stay_at_the_strike() {
    let mut p = Player::position_play();
    let start = address(&p);
    p.push(1600.);
    for _ in 0..10 {
        p.held_motion(Vec2::ZERO);
    }
    let held = p.cue_pose().unwrap();
    for _ in 0..20 {
        p.held_motion(Vec2::ZERO);
    }
    assert_eq!(p.cue_pose(), Some(held));
    assert_eq!(p.clip().camera, start);
    let live = p.controls().shot_camera.as_ref().unwrap().view;
    assert!(live.focus.x > start.focus.x + 0.15);
    assert!(live.zoom < start.zoom && live.zoom >= camera::MIN_ZOOM);
    assert_eq!(p.view(), live.pose());
    p.frame(&[], false, Vec2::ZERO);
    assert!(p.cue_pose().is_none());
    assert_ne!(p.view(), start.pose());
    p.key(KeyV);
    assert_eq!(p.view(), start.pose());
    p.key(KeyS);
    assert_ne!(p.view(), start.pose());
    assert!(p.controls().withdrawal().is_none());
    p.settle();
    for _ in 0..200 {
        p.frame(&[], false, Vec2::ZERO);
        if p.controls().shot_camera.is_none() {
            break;
        }
    }
    assert!(p.controls().shot_camera.is_none());
    assert_eq!(p.view(), address(&p).pose());
    assert_eq!(p.controls().zoom, start.zoom);
    p.key(KeyR);
    assert_eq!(p.view(), start.pose());
}

#[test]
fn overview_keeps_following_in_the_background_and_a_new_stroke_owns_the_view() {
    let mut p = Player::position_play();
    let start = address(&p);
    p.key(KeyT);
    p.key(KeyO);
    let overhead = p.view();
    for _ in 0..28 {
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.view(), overhead);
    }
    p.key(KeyO);
    let live = p.controls().shot_camera.as_ref().unwrap().view;
    assert!(live.focus.distance(start.focus) > 0.1);
    assert_eq!(p.view(), live.pose());

    p.settle();
    p.frame(&[], false, Vec2::ZERO);
    let next = address(&p);
    assert_ne!(p.view(), next.pose());
    p.key(KeyS);
    assert!(p.controls().shot_camera.is_none());
    assert!(p.controls().withdrawal().is_some());
    assert_eq!(p.view(), next.pose());
}

#[test]
fn a_scratch_freezes_at_the_table_and_aim_cancels_the_return() {
    let mut p = Player::position_play();
    let world = p.app.world_mut();
    assert!(
        world
            .resource_mut::<SimState>()
            .place_ball("cue", Point::default())
    );
    world.resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_2;
    p.key(KeyT);
    let mut pocket = None;
    for _ in 0..300 {
        p.frame(&[], false, Vec2::ZERO);
        if p.app.world().resource::<Session>().phase() == SessionPhase::Ready {
            break;
        }
        if p.app.world().resource::<SimState>().balls["cue"].pocketed {
            assert_eq!(p.view(), *pocket.get_or_insert(p.view()));
        }
    }
    assert!(pocket.is_some() && p.controls().shot_camera.is_some());
    assert_eq!(p.ball("cue"), Point::default());
    p.frame(&[], false, Vec2::X * 100.);
    assert!(p.controls().shot_camera.is_none());
    assert_eq!(p.view(), address(&p).pose());
}

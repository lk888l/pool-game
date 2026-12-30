use super::*;
use KeyCode::*;

fn address(p: &Player) -> OrbitCamera {
    let world = p.app.world();
    let focus = p.controls().cue_origin(world.resource(), world.resource());
    p.controls().camera(focus)
}

fn shot_view(p: &Player) -> OrbitCamera {
    p.controls().shot_camera.as_ref().unwrap().camera()
}

#[test]
fn holding_w_temporarily_overrides_the_drag_zoom_without_disturbing_the_address() {
    let mut p = Player::new();
    p.scroll(-3.);
    p.frame(&[], true, Vec2::Y * 900.);
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[], false, Vec2::new(70., 55.));
    p.frame(&[KeyE], false, Vec2::new(64., -50.));
    p.frame(&[], false, Vec2::ZERO);
    let saved = address(&p);
    assert_eq!(saved.zoom, 2.);
    let mut expected = saved;
    expected.zoom = camera::MIN_ZOOM;
    let cue = p.cue_pose();
    let tip = p.controls().tip();
    p.frame(&[KeyW], false, Vec2::splat(150.));
    assert_eq!(p.view(), expected.pose());
    assert_eq!(p.cue_pose(), cue);
    assert_eq!(p.controls().tip(), tip);
    p.held_motion(Vec2::ZERO);
    assert_eq!(address(&p), expected);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(address(&p), saved);
    assert_eq!(p.view(), saved.pose());

    p.frame(&[KeyW], true, Vec2::Y * 320.);
    p.held_motion(Vec2::Y * 320.);
    assert_eq!(address(&p), expected);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(address(&p), saved);
    p.frame(&[KeyW, KeyT], false, Vec2::ZERO);
    assert_eq!(p.clip().camera, expected);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(shot_view(&p).zoom, saved.zoom);
    p.settle();
    p.key(F1);
    assert_eq!(p.view(), saved.pose());
}

#[test]
fn w_does_not_start_a_drag_with_the_recapture_click() {
    let mut p = Player::new();
    p.key(Escape);
    p.frame(&[], true, Vec2::ZERO);
    p.frame(&[KeyW], true, Vec2::ZERO);
    assert!(!p.controls().zooming);
    p.held_motion(Vec2::Y * 320.);
    assert_eq!(address(&p).zoom, camera::MIN_ZOOM);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(address(&p).zoom, DEFAULT_ZOOM);
}

#[test]
fn w_during_a_stroke_keeps_the_gesture_and_strike_unchanged() {
    let hit = |wide, release| {
        let mut p = Player::position_play();
        p.frame(&[KeyS], false, Vec2::Y * 100.);
        let keys: &[KeyCode] = if wide { &[KeyS, KeyW] } else { &[KeyS] };
        p.frame(keys, false, Vec2::NEG_Y * 40.);
        let gap = p.controls().withdrawal().unwrap();
        if release {
            p.frame(&[KeyS], false, Vec2::NEG_Y * 60.);
        } else {
            p.held_motion(Vec2::NEG_Y * 60.);
        }
        assert!(p.controls().holding_cue());
        assert_eq!(
            p.clip().camera.zoom,
            if wide && !release {
                camera::MIN_ZOOM
            } else {
                DEFAULT_ZOOM
            }
        );
        (gap, p.clip().impact.shot, p.cue_pose())
    };
    let reference = hit(false, false);
    assert_eq!(hit(true, false), reference);
    assert_eq!(hit(true, true), reference);
}

#[test]
fn losing_focus_cancels_a_hold_even_without_a_key_up_event() {
    let mut p = Player::new();
    let start = p.view();
    p.key(KeyW);
    assert_ne!(p.view(), start);
    p.app
        .world_mut()
        .get_mut::<Window>(p.window)
        .unwrap()
        .focused = false;
    p.held_motion(Vec2::ZERO);
    assert_eq!(p.view(), start);
    assert!(!p.controls().engaged);
}

#[test]
fn w_is_ignored_by_other_modes() {
    let mut p = Player::new();
    for key in [KeyE, KeyB, KeyM] {
        p.frame(&[key, KeyW], false, Vec2::ZERO);
        assert_eq!(address(&p).zoom, DEFAULT_ZOOM);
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
    for (enter, exit) in [(KeyO, KeyO), (KeyV, KeyS)] {
        p.key(enter);
        p.key(KeyW);
        p.key(exit);
        assert!(!p.controls().wide_shot());
        assert_eq!(shot_view(&p).elevation, DEFAULT_ELEVATION);
    }
    p.settle();
    p.key(KeyR);
    let replay = p.replay_camera();
    p.key(KeyW);
    assert_eq!(p.replay_camera(), replay);
    assert_eq!(p.controls().zoom, DEFAULT_ZOOM);
}

#[test]
fn a_pre_contact_hold_does_not_take_over_tracking_or_interrupt_follow_through() {
    let mut p = Player::position_play();
    let start = address(&p);
    p.key(KeyW);
    p.frame(&[KeyW, KeyS], false, Vec2::Y * 100.);
    assert!(p.controls().withdrawal().unwrap() > 0.);
    p.held_motion(Vec2::NEG_Y * 110.);
    assert!(p.controls().holding_cue());
    for _ in 0..20 {
        p.held_motion(Vec2::ZERO);
    }
    let wide = shot_view(&p);
    assert!(!p.controls().wide_shot());
    assert_eq!(wide.zoom, camera::MIN_ZOOM);
    assert_eq!(wide.elevation, start.elevation);
    assert_eq!(p.view(), wide.pose());
    p.frame(&[KeyS], false, Vec2::ZERO);
    assert!(p.controls().holding_cue());
    assert_eq!(shot_view(&p).zoom, start.zoom);
    assert_eq!(p.clip().camera.zoom, camera::MIN_ZOOM);
    let mut expected = shot_view(&p);
    expected.zoom = camera::MIN_ZOOM;
    p.frame(&[KeyS, KeyW], false, Vec2::ZERO);
    assert!(p.controls().wide_shot());
    assert_eq!(shot_view(&p), expected);
    let cue = p.cue_pose();
    p.held_motion(Vec2::new(110., 90.));
    assert_ne!(shot_view(&p).yaw, expected.yaw);
    assert_eq!(p.cue_pose(), cue);
    p.frame(&[], false, Vec2::ZERO);
    for _ in 0..20 {
        p.frame(&[], false, Vec2::ZERO);
    }
    assert!(!p.controls().holding_cue());
    assert_eq!(shot_view(&p).zoom, camera::MIN_ZOOM);
    assert_eq!(p.clip().camera.zoom, camera::MIN_ZOOM);
}

#[test]
fn a_hold_keeps_aiming_live_and_a_post_contact_press_is_consumed_at_rest() {
    let mut p = Player::position_play();
    p.key(KeyW);
    p.held_motion(Vec2::new(80., 50.));
    let wide = address(&p);
    assert_eq!(wide.zoom, camera::MIN_ZOOM);
    assert!(wide.yaw > 0. && wide.elevation > DEFAULT_ELEVATION);
    p.key(KeyT);
    assert_eq!(p.clip().camera.zoom, DEFAULT_ZOOM);
    assert_eq!(p.clip().camera.yaw, wide.yaw);
    p.key(KeyW);
    for _ in 0..20 {
        p.held_motion(Vec2::ZERO);
    }
    assert_eq!(shot_view(&p).elevation, wide.elevation);
    assert_eq!(shot_view(&p).zoom, camera::MIN_ZOOM);
    p.settle();
    for _ in 0..30 {
        p.held_motion(Vec2::ZERO);
    }
    assert_eq!(address(&p).zoom, DEFAULT_ZOOM);
    assert_eq!(p.view(), address(&p).pose());
    p.frame(&[], false, Vec2::ZERO);
    p.key(KeyW);
    assert_eq!(address(&p).zoom, camera::MIN_ZOOM);
}

#[test]
fn tapping_w_while_rolling_takes_over_the_current_view_and_restores_aim_at_rest() {
    let mut p = Player::position_play();
    {
        let mut c = p.app.world_mut().resource_mut::<Controls>();
        c.yaw = -0.58;
        c.elevation = 0.38;
        c.distance = 1.5;
        c.zoom = 1.6;
    }
    let start = address(&p);
    p.key(KeyT);
    for _ in 0..12 {
        p.frame(&[], false, Vec2::ZERO);
    }
    let mut expected = shot_view(&p);
    assert_ne!(expected.focus, start.focus);
    expected.zoom = camera::MIN_ZOOM;
    p.frame(&[KeyW], false, Vec2::splat(80.));
    assert_eq!(shot_view(&p), expected);
    assert_eq!(p.view(), expected.pose());
    let moving = p.ball("cue");
    for _ in 0..12 {
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.view(), expected.pose());
    }
    assert_ne!(moving, p.ball("cue"));

    p.key(KeyV);
    assert!(p.controls().observer.is_none());
    assert_eq!(shot_view(&p), expected);
    let table = p.app.world().resource::<Session>().setup().table.clone();
    let delta = Vec2::new(80., -90.);
    p.held_motion(delta);
    expected.pan(&table, delta, false);
    assert_eq!(shot_view(&p), expected);
    p.frame(&[KeyV, ShiftLeft], false, delta);
    expected.pan(&table, delta, true);
    assert_eq!(p.view(), expected.pose());
    p.frame(&[], false, Vec2::new(130., 50.));
    let rotated = shot_view(&p);
    assert!(rotated.yaw > expected.yaw && rotated.elevation > expected.elevation);
    assert_eq!(rotated.focus, expected.focus);
    p.frame(&[], true, Vec2::Y * 320.);
    p.scroll(2.);
    let moved = shot_view(&p);
    assert_eq!(moved.zoom, camera::MIN_ZOOM);
    assert_eq!(moved.distance, start.distance - 0.13);
    assert_eq!(moved.focus, expected.focus);
    p.key(KeyV);
    let stopped = p.view();
    p.key(KeyW);
    assert_eq!(p.view(), stopped);
    p.key(KeyO);
    assert!(p.controls().overhead());
    p.key(KeyO);
    assert_eq!(p.view(), stopped);
    assert_eq!(p.clip().camera, start);
    p.settle();
    let next = address(&p);
    assert_eq!(next.yaw, start.yaw);
    assert_eq!(next.zoom, start.zoom);
    assert_eq!(next.elevation, start.elevation);
    assert_eq!(next.distance, start.distance);
    for _ in 0..30 {
        p.frame(&[], false, Vec2::ZERO);
    }
    assert!(p.controls().shot_camera.is_none());
    assert_eq!(p.view(), next.pose());
    p.key(KeyR);
    assert_eq!(p.view(), start.wide().pose());
}

#[test]
fn w_and_v_together_pan_the_live_pivot_without_opening_strike_observation() {
    let mut p = Player::position_play();
    p.key(KeyT);
    for _ in 0..20 {
        p.frame(&[], false, Vec2::ZERO);
    }
    let mut expected = shot_view(&p);
    let delta = Vec2::new(-110., 100.);
    expected.zoom = camera::MIN_ZOOM;
    expected.pan(
        &p.app.world().resource::<Session>().setup().table,
        delta,
        false,
    );
    p.frame(&[KeyW, KeyV], false, delta);
    assert!(p.controls().observer.is_none());
    assert_eq!(p.view(), expected.pose());
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(shot_view(&p), expected);
}

#[test]
fn a_pan_held_past_rest_does_not_steer_the_next_shot() {
    let mut p = Player::position_play();
    p.key(KeyT);
    p.key(KeyW);
    let pan = Vec2::new(40., -50.);
    p.frame(&[KeyV], false, pan);
    p.settle();
    let next = address(&p);
    for _ in 0..30 {
        p.held_motion(pan);
        assert_eq!(address(&p), next);
    }
    assert_eq!(p.view(), next.pose());
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[], false, Vec2::X * 50.);
    assert!(address(&p).yaw > next.yaw);
}

#[test]
fn a_wide_shot_keeps_its_own_view_across_replay_and_mouse_recapture() {
    let mut p = Player::position_play();
    p.key(KeyT);
    p.settle();
    p.key(KeyT);
    p.key(KeyW);
    p.frame(&[], false, Vec2::new(130., 110.));
    let live = shot_view(&p);
    p.key(KeyR);
    p.frame(&[KeyV], false, Vec2::new(120., -90.));
    assert_ne!(p.replay_camera().focus, live.focus);
    p.key(KeyR);
    assert_eq!(p.view(), live.pose());
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(shot_view(&p), live);
    p.key(Escape);
    p.frame(&[KeyV], false, Vec2::splat(100.));
    p.frame(&[], true, Vec2::splat(100.));
    assert!(p.controls().engaged);
    assert_eq!(p.view(), live.pose());
    p.frame(&[], false, Vec2::X * 60.);
    assert_ne!(shot_view(&p).yaw, live.yaw);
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
    let live = shot_view(&p);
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
    let wide = start.wide();
    for _ in 0..50 {
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.view(), wide.pose());
    }
    let (clip, player) = p.app.world().resource::<Replay>().active().unwrap();
    let ball = clip.pose("cue", player.time).unwrap().position;
    assert!(ball.x > start.focus.x + 0.15);
    assert_eq!(clip.camera, start);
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
    let live = shot_view(&p);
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

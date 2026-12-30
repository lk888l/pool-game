use super::*;
use KeyCode::*;

#[test]
fn panning_stops_at_the_table_edges_and_reverses_without_overshoot() {
    let mut p = Player::new();
    let table = &p.app.world().resource::<Session>().setup().table;
    let half = Vec2::new(table.length_m, table.width_m) * 0.5;
    let y = table.height_m + table.ball_radius_m;
    let ball = p.ball("cue");
    for sign in [1., -1.] {
        p.frame(&[KeyV], false, Vec2::new(sign, -sign) * 10_000.);
        let edge = p.observer().focus;
        assert_eq!(edge.xz(), half * sign);
        assert_eq!(edge.y, y);
        p.held_motion(Vec2::new(-sign, sign));
        assert!(
            p.observer()
                .focus
                .xz()
                .abs_diff_eq((half - Vec2::splat(0.0015)) * sign, 1e-6)
        );
    }
    let point = p.observer().focus;
    for (sign, zoom, distance, elevation) in
        [(1., 2., 0.80, 1.12), (-1., camera::MIN_ZOOM, 2.70, 0.12)]
    {
        p.frame(&[], true, Vec2::Y * sign * 5000.);
        p.frame(&[], false, Vec2::ZERO);
        p.scroll(sign * 100.);
        p.frame(&[], false, Vec2::splat(sign * 100_000.));
        let view = p.observer();
        assert_eq!(
            (view.zoom, view.distance, view.elevation),
            (zoom, distance, elevation)
        );
        assert_eq!(view.focus, point);
        assert!(view.yaw.abs() <= std::f32::consts::TAU);
        assert!(p.view().is_finite());
    }
    assert_eq!(p.ball("cue"), ball);
}

#[test]
fn live_orbit_and_replay_match_aim_sensitivity_smoothing_and_fine_control() {
    let mut p = Player::position_play();
    p.load_profile(
        "(aim: (yaw_mrad: 1.45, pitch_mrad: 0.85, fine_scale: 0.22, smoothing_ms: 21.0))",
    );
    let gesture = |p: &mut Player| {
        p.frame(&[], false, Vec2::new(301., 115.));
        let start = p.view();
        p.frame(&[], false, Vec2::ZERO);
        let smoothed = p.view();
        p.frame(&[ShiftRight], false, Vec2::new(-70., 900.));
        [start, smoothed, p.view()]
    };
    // Compare the three gestures at the same magnification as replay.
    p.frame(&[], true, Vec2::NEG_Y * 320.);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.controls().zoom, camera::MIN_ZOOM);
    let address = p.view();
    p.key(KeyV);
    let orbit = gesture(&mut p);
    assert_ne!(orbit[0], orbit[1]);
    assert_ne!(orbit[1].rotation, orbit[2].rotation);
    assert_eq!(orbit[1].translation.y, orbit[2].translation.y);
    p.key(KeyS);
    assert_eq!(p.view(), address);
    p.push(240.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    p.key(KeyR);
    assert_eq!(gesture(&mut p), orbit);
    p.key(KeyR);
    p.key(F1);
    assert_eq!(gesture(&mut p), orbit);
}

#[test]
fn hold_v_to_pan_release_to_orbit_and_press_s_to_restore_the_address() {
    let mut p = Player::new();
    p.frame(&[], true, Vec2::Y * -70.);
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[], false, Vec2::new(110., 55.));
    p.frame(&[KeyE], false, Vec2::new(40., -60.));
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[KeyB], false, Vec2::NEG_Y * 60.);
    p.frame(&[], false, Vec2::ZERO);
    let tip = p.controls().tip();
    let angle = p.controls().cue_angle();
    let original = p.view();
    let ball = p.ball("cue");
    p.key(KeyV);
    let start = p.observer();
    assert_eq!(p.view(), original);
    assert_eq!(start.focus.xz(), Vec2::new(ball.x, ball.z));
    let dir = p.controls().direction();
    let right = dir.cross(Vec3::Y);
    p.held_motion(Vec2::new(60., -40.));
    let moved = p.observer();
    let offset = (right * 60. + dir * 40.) * 0.0015;
    assert!(moved.focus.abs_diff_eq(start.focus + offset, 1e-6));
    assert!(
        p.view()
            .translation
            .abs_diff_eq(original.translation + offset, 1e-6)
    );
    assert_eq!(p.view().rotation, original.rotation);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.observer(), moved);
    p.frame(&[], false, Vec2::new(-120., 45.));
    let rotated = p.observer();
    assert_eq!(rotated.focus, moved.focus);
    assert!(rotated.yaw < moved.yaw && rotated.elevation > moved.elevation);
    let radius = p.view().translation.distance(rotated.focus);
    assert!((radius - original.translation.distance(start.focus)).abs() < 1e-5);

    // A new pan stops any unfinished angular smoothing immediately.
    p.frame(&[KeyV, ShiftLeft], false, Vec2::new(100., 100.));
    let fine = p.observer();
    let forward = camera::direction(rotated.yaw);
    let offset = (forward.cross(Vec3::Y) - forward) * 0.03;
    assert!(fine.focus.abs_diff_eq(rotated.focus + offset, 1e-6));
    assert_eq!((fine.yaw, fine.elevation), (rotated.yaw, rotated.elevation));
    p.frame(&[], true, Vec2::new(130., 320.));
    p.frame(&[], false, Vec2::ZERO);
    p.scroll(2.);
    let closer = p.observer();
    assert_eq!(closer.focus, fine.focus);
    assert_eq!(closer.yaw, fine.yaw);
    assert_eq!(closer.zoom, 2. * start.zoom);
    assert_eq!(closer.distance, start.distance - 0.13);
    p.frame(&[KeyS], false, Vec2::splat(500.));
    assert!(p.controls().observer.is_none());
    assert_eq!(p.view(), original);
    assert_eq!(p.controls().camera(start.focus), start);
    assert_eq!(p.controls().cue_angle(), angle);
    assert_eq!(p.controls().tip(), tip);
    assert_eq!(p.ball("cue"), ball);
    p.key(KeyV);
    assert_eq!(p.observer(), start);
}

#[test]
fn observing_blocks_strokes_and_consumes_the_entire_exit_press() {
    let mut p = Player::new();
    let ball = p.ball("1");
    p.frame(&[KeyS], false, Vec2::Y * 40.);
    assert!(p.controls().withdrawal().is_some());
    p.frame(&[KeyV, KeyS], false, Vec2::NEG_Y * 100.);
    let initial = p.observer();
    for keys in [
        &[KeyW, KeyA, KeyD, KeyQ, KeyE][..],
        &[KeyT, KeyM, F3, KeyB, KeyC],
        &[ShiftLeft, KeyT],
    ] {
        p.frame(keys, false, Vec2::ZERO);
        assert_eq!(p.observer(), initial);
        assert!(p.controls().withdrawal().is_none() && !p.controls().adjusting_tip());
        assert!(p.controls().placement.is_none() && p.controls().last_shot.is_none());
        assert_eq!(p.ball("1"), ball);
        assert_eq!(p.app.world().resource::<Settings>().cue(), CueKind::Snooker);
    }
    p.frame(&[KeyS, ShiftLeft, KeyT], false, Vec2::Y * 300.);
    assert!(p.controls().observer.is_none());
    p.held_motion(Vec2::Y * 200.);
    p.held_motion(Vec2::NEG_Y * 400.);
    assert!(p.controls().withdrawal().is_none() && p.controls().last_shot.is_none());
    assert!(p.app.world().resource::<Replay>().clip.is_none());
    p.frame(&[], false, Vec2::ZERO);
    p.push(300.);
    assert!(p.controls().last_shot.is_some());
}

#[test]
fn rolling_and_settling_never_drag_the_observer_after_the_ball() {
    let mut p = Player::position_play();
    let address = p.view();
    let ball = p.ball("cue");
    p.key(KeyT);
    for _ in 0..24 {
        p.frame(&[], false, Vec2::ZERO);
    }
    assert!(p.controls().finish.is_none());
    assert_ne!(p.ball("cue"), ball);
    let rolling = p.ball("cue");
    p.key(KeyV);
    assert_eq!(p.view(), address);
    assert_eq!(p.observer().focus, p.clip().anchor);
    p.held_motion(Vec2::splat(70.));
    let moved = p.view();
    assert_ne!(p.ball("cue"), rolling);
    p.settle();
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.view(), moved);
    p.key(KeyS);
    assert_ne!(p.view(), moved);
    assert_ne!(p.view(), address);
    let current = p.ball("cue");
    p.key(KeyV);
    assert_eq!(p.observer().focus.xz(), Vec2::new(current.x, current.z));
}

#[test]
fn v_restores_the_overview_cursor_and_survives_focus_loss_and_settings() {
    let mut p = Player::new();
    p.overview();
    let grab = |p: &Player| {
        p.app
            .world()
            .get::<CursorOptions>(p.window)
            .unwrap()
            .grab_mode
    };
    p.key(KeyV);
    assert_eq!(grab(&p), CursorGrabMode::Locked);
    assert!(!p.controls().overhead());
    p.held_motion(Vec2::splat(50.));
    let point = p.observer();
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.observer(), point);
    p.app
        .world_mut()
        .get_mut::<Window>(p.window)
        .unwrap()
        .focused = false;
    p.frame(&[KeyS], false, Vec2::splat(50.));
    assert!(!p.controls().engaged);
    assert_eq!(grab(&p), CursorGrabMode::None);
    p.app
        .world_mut()
        .get_mut::<Window>(p.window)
        .unwrap()
        .focused = true;
    p.frame(&[], true, Vec2::splat(50.));
    assert_eq!(p.observer(), point);
    assert_eq!(grab(&p), CursorGrabMode::Locked);
    p.key(F2);
    assert!(p.app.world().resource::<Settings>().draft.is_some());
    p.frame(&[KeyS], false, Vec2::splat(50.));
    p.key(Escape);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.observer(), point);
    p.key(Escape);
    assert!(!p.controls().engaged);
    p.frame(&[], true, Vec2::splat(50.));
    assert_eq!(p.observer(), point);
    p.key(KeyS);
    assert!(p.controls().overhead());
    assert_eq!(grab(&p), CursorGrabMode::None);
}

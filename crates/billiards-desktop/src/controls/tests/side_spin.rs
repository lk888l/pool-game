use super::*;
use KeyCode::*;

fn shaft(p: &Player) -> Vec3 {
    p.cue_pose().unwrap().rotation * Vec3::Y
}

fn bridge_pivot_player() -> Player {
    let mut p = Player::position_play();
    p.load_profile("(aim: (side_spin_mode: BridgePivot))");
    p
}

#[test]
fn switching_the_draft_rechecks_the_back_of_the_shaft_without_moving_the_camera() {
    let mut p = Player::position_play();
    let camera = |p: &Player| *p.app.world().get::<Transform>(p.camera).unwrap();
    let view = camera(&p);
    // On the left of the bridge, in the path of a pivoted right-english
    // shaft. A parallel shift to the right clears this ball without lifting.
    let behind = p.ball("cue") - Point::new(0.30, 0.024);
    assert!(
        p.app
            .world_mut()
            .resource_mut::<SimState>()
            .place_ball("1", behind)
    );
    p.frame(&[KeyE], false, Vec2::X * 160.);
    assert!(shaft(&p).z.abs() < 1e-6);
    p.frame(&[], false, Vec2::ZERO);
    let parallel = p.cue_pose().unwrap();
    let tip = p.controls().tip();
    assert_eq!(
        tip,
        CueTipOffset {
            side: 0.5,
            height: 0.
        }
    );
    assert_eq!(p.controls().cue_angle(), DEFAULT_ELEVATION_RAD);
    assert!(!p.controls().auto_adjusted());
    for key in [F2, Tab, Tab, ArrowUp, ArrowLeft] {
        p.key(key);
    }
    assert_eq!(camera(&p), view);
    assert!(shaft(&p).z > 0.);
    assert_eq!(p.controls().tip(), tip);
    assert!(p.controls().cue_angle() > DEFAULT_ELEVATION_RAD);
    p.key(Escape);
    assert_eq!(p.cue_pose(), Some(parallel));
    assert_eq!(camera(&p), view);
    assert_eq!(p.controls().tip(), tip);
}

#[test]
fn both_modes_leave_centre_follow_and_draw_identical() {
    let mut pivot = bridge_pivot_player();
    let mut parallel = Player::position_play();
    parallel.load_profile("(aim: (side_spin_mode: Parallel))");
    for height in [0., 160., -160.] {
        for p in [&mut pivot, &mut parallel] {
            p.reset_layout();
            p.frame(&[KeyE], false, Vec2::Y * height);
            p.frame(&[], false, Vec2::ZERO);
        }
        assert_eq!(pivot.cue_pose(), parallel.cue_pose());
        pivot.key(KeyT);
        parallel.key(KeyT);
        assert_eq!(pivot.clip().impact.shot, parallel.clip().impact.shot);
        let state = |p: &Player| p.app.world().resource::<SimState>().balls["cue"].clone();
        let (a, b) = (state(&pivot), state(&parallel));
        assert_eq!(a.velocity, b.velocity);
        assert_eq!(a.angular_velocity, b.angular_velocity);
    }
}

#[test]
fn manual_and_test_shots_use_the_shown_axis_and_keep_squirt_relative_to_it() {
    for (manual, overhead, hard) in [
        (true, false, false),
        (false, false, false),
        (false, false, true),
        (false, true, false),
        (false, true, true),
    ] {
        let mut p = bridge_pivot_player();
        p.frame(&[KeyE], false, Vec2::X * 160.);
        p.frame(&[], false, Vec2::ZERO);
        let dir = shaft(&p).xz().normalize();
        assert!((dir.y.atan2(dir.x).to_degrees() - 4.2581).abs() < 0.001);
        if overhead {
            p.overview();
        }
        if manual {
            p.push(1000.);
        } else if hard {
            p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
        } else {
            p.key(KeyT);
        }
        let shot = p.controls().last_shot.unwrap();
        assert!(dir.abs_diff_eq(Vec2::new(shot.direction.x, shot.direction.z), 1e-6));
        assert_eq!(p.clip().impact.shot, shot);
        assert_eq!(shot.squirt_scale, 1.);
        let v = p.app.world().resource::<SimState>().balls["cue"].velocity;
        // The ball goes right of the original aim but left of the new shaft.
        assert!(v.z > 0. && v.z * dir.x < v.x * dir.y);
        assert_eq!(p.controls().yaw, 0.);
    }
}

#[test]
fn instant_break_uses_the_new_crown_and_squirt_does_not_rotate_the_shaft() {
    let [straight, deflected] = [0., 2.].map(|scale| {
        let mut p = Player::position_play();
        p.load_profile(&format!(
            "(aim: (side_spin_mode: BridgePivot, squirt_scale: {scale:?}))"
        ));
        p.frame(&[KeyE], false, Vec2::new(96., -64.));
        p.frame(&[], false, Vec2::ZERO);
        let ordinary = shaft(&p).xz().normalize();
        p.frame(&[KeyB, KeyT], false, Vec2::ZERO);
        let impact = p.clip().impact;
        assert_eq!(impact.cue, CueKind::Break);
        let shot = impact.shot;
        assert_eq!(shot.squirt_scale, scale);
        assert!(shot.direction.z > ordinary.y);
        let radius = p
            .app
            .world()
            .resource::<Session>()
            .setup()
            .table
            .ball_radius_m;
        let offset = (radius + CueKind::Break.crown_radius()) * shot.tip.side;
        assert!((shot.direction.z * 0.25 - offset).abs() < 1e-6);
        (
            shot.direction,
            p.app.world().resource::<SimState>().balls["cue"].velocity,
        )
    });
    assert_eq!(straight.0, deflected.0);
    assert!(straight.1.z > deflected.1.z);
}

#[test]
fn full_side_spin_is_mirrored_at_half_a_metre_in_both_modes() {
    use crate::settings::SideSpinMode::{BridgePivot, Parallel};
    let mut p = Player::position_play();
    for speed in [1., 2., 4.5] {
        for mode in [BridgePivot, Parallel] {
            p.load_profile(&format!(
                "(cue_speeds_mps: {{Snooker: {speed:?}}}, aim: (side_spin_mode: {mode:?}))"
            ));
            let [left, right] = [-1., 1.].map(|sign| {
                p.reset_layout();
                // Keep the full-spin reference in the README independent of wear.
                p.key(KeyG);
                let start = p.ball("cue");
                p.frame(&[KeyE], false, Vec2::X * (sign * 160.));
                // Release E and strike in one frame, before the next preview.
                p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
                assert_eq!(p.clip().impact.shot.speed_mps, speed);
                for _ in 0..260 {
                    let ball = &p.app.world().resource::<SimState>().balls["cue"];
                    let end = ball.position - start;
                    if end.x >= 0.5 {
                        let prev = ball.previous_position - start;
                        let t = (0.5 - prev.x) / (end.x - prev.x);
                        return prev.z.lerp(end.z, t);
                    }
                    p.app.world_mut().run_schedule(FixedUpdate);
                }
                panic!("ball did not reach 50 cm");
            });
            println!(
                "{mode:?} {speed} m/s, full right at 50 cm = {:.3} mm",
                1000. * right
            );
            assert!((left + right).abs() < 1e-5);
            assert!(if mode == BridgePivot {
                right > 0.
            } else {
                right < 0.
            });
        }
    }
}

#[test]
fn replay_keeps_the_original_shaft_but_retry_uses_the_current_mode() {
    let mut p = bridge_pivot_player();
    p.frame(&[KeyE], false, Vec2::new(-96., -64.));
    p.frame(&[], false, Vec2::ZERO);
    let address = p.cue_pose().unwrap();
    let tip = p.controls().tip();
    p.push(500.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    assert!(p.clip().impact.shot.direction.z < 0.);
    p.load_profile("(aim: (side_spin_mode: Parallel))");
    p.key(KeyR);
    let mut replay = p.app.world_mut().resource_mut::<Replay>();
    let player = replay.player.as_mut().unwrap();
    player.time = 0.;
    player.paused = true;
    p.frame(&[], false, Vec2::ZERO);
    let played = p.cue_pose().unwrap();
    assert!(played.rotation.abs_diff_eq(address.rotation, 1e-6));
    assert!(played.translation.abs_diff_eq(address.translation, 1e-6));
    p.key(KeyR);
    p.key(F1);
    assert_eq!(p.controls().yaw, 0.);
    assert_eq!(p.controls().tip(), tip);
    assert!(shaft(&p).z.abs() < 1e-6);
    p.key(KeyT);
    let shot = p.clip().impact.shot;
    assert_eq!(shot.direction, Point::new(1., 0.));
    assert_eq!(shot.tip, tip);
    assert!(p.app.world().resource::<SimState>().balls["cue"].velocity.z > 0.);
}

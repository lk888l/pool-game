use super::*;
use KeyCode::*;

fn place(player: &mut Player, id: &str, at: Point) {
    assert!(
        player
            .app
            .world_mut()
            .resource_mut::<SimState>()
            .place_ball(id, at)
    );
}

fn against_rail() -> Player {
    let mut p = Player::new();
    p.load_profile(REFERENCE_STROKE);
    let table = &p.app.world().resource::<Session>().setup().table;
    let at = Point::new(table.ball_radius_m - 0.5 * table.length_m, 0.);
    place(&mut p, "cue", at);
    p.frame(&[], false, Vec2::ZERO);
    p
}

#[test]
fn moving_the_aim_restores_the_hand_setting_even_after_cancelling_a_full_draw() {
    let mut p = against_rail();
    assert!(p.controls().auto_adjusted());
    assert_eq!(p.controls().cue_angle(), 7_f32.to_radians());
    assert!((p.controls().tip().height - 0.28).abs() < 0.01);
    p.frame(&[KeyE], false, Vec2::new(64., 96.));
    p.frame(&[], false, Vec2::ZERO);
    let wanted = p.controls().requested();
    let actual = p.controls().resolved.unwrap();
    assert!(wanted.tip.height < 0. && actual.tip.height > 0.);
    assert_eq!(actual.tip.side, wanted.tip.side);
    let pose = p.cue_pose().unwrap();
    p.frame(&[KeyS], false, Vec2::new(900., 800.));
    assert!((p.controls().cue_gap() - 0.459).abs() < 1e-6);
    assert_eq!(p.controls().resolved, Some(actual));
    assert_eq!(p.cue_pose().unwrap().rotation, pose.rotation);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.controls().requested(), wanted);
    assert_eq!(p.cue_pose(), Some(pose));
    // Turn out of the cushion and then return. Neither the side spin nor
    // the original low contact may drift as the player crosses the boundary.
    for yaw in [std::f32::consts::PI, 0., std::f32::consts::PI, 0.] {
        p.app.world_mut().resource_mut::<Controls>().yaw = yaw;
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(
            p.controls().resolved,
            Some(if yaw == 0. { actual } else { wanted })
        );
        assert_eq!(p.controls().auto_adjusted(), yaw == 0.);
    }
    p.reset_layout();
    assert_eq!(p.controls().tip(), CueTipOffset::CENTER);
    assert_eq!(p.controls().cue_angle(), DEFAULT_ELEVATION_RAD);
}

#[test]
fn changing_cues_and_repositioning_preserve_a_manual_angle_above_seven_and_english() {
    let mut p = against_rail();
    let rail = p.ball("cue");
    p.frame(&[KeyE], false, Vec2::new(-96., 64.));
    p.frame(&[], false, Vec2::ZERO);
    p.frame(&[KeyB], false, Vec2::NEG_Y * 40.);
    p.frame(&[], false, Vec2::ZERO);
    let hand = p.controls().requested();
    assert!((hand.angle - (DEFAULT_ELEVATION_RAD + 8_f32.to_radians())).abs() < 1e-6);
    assert!(hand.tip.side < 0. && hand.tip.height < 0.);
    for kind in CueKind::PLAYABLE {
        place(&mut p, "cue", rail);
        p.load_profile(&format!("(cue: {kind:?})"));
        p.frame(&[], false, Vec2::ZERO);
        let actual = p.controls().resolved.unwrap();
        assert_eq!(actual.angle, hand.angle);
        assert_eq!(actual.tip.side, hand.tip.side);
        assert!(actual.tip.height > 0. && actual.tip.is_valid());
        p.frame(&[KeyS], false, Vec2::Y * 1000.);
        assert!((p.controls().cue_gap() - kind.backswing_m() - ADDRESS_GAP_M).abs() < 1e-6);
        assert_eq!(p.controls().resolved, Some(actual));
        p.frame(&[], false, Vec2::ZERO);
        place(&mut p, "cue", Point::default());
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.controls().resolved, Some(hand));
        assert!(!p.controls().auto_adjusted());
    }
}

#[test]
fn manual_test_and_overhead_shots_launch_the_contact_shown_at_address() {
    for (manual, overhead, speed) in [(true, false, 1.2), (false, false, 2.), (false, true, 4.5)] {
        let mut p = against_rail();
        let aim = p.controls().resolved.unwrap();
        let address = p.cue_pose().unwrap();
        if overhead {
            p.overview();
            p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
        } else if manual {
            p.push(1000.);
        } else {
            p.key(KeyT);
        }
        let shot = p.controls().last_shot.unwrap();
        assert_eq!(shot.tip, aim.tip);
        assert_eq!(shot.elevation_rad, aim.angle);
        let factor = if manual {
            aim.tip.speed_factor(
                p.app
                    .world()
                    .resource::<Session>()
                    .setup()
                    .table
                    .ball_mass_kg,
            )
        } else {
            1.
        };
        // The rail may limit how far the snooker shaft can bend during S.
        let impact = p.clip().impact;
        let gain = impact.flex.gain(impact.profile) as f32;
        assert_eq!(impact.cue, CueKind::Snooker);
        assert!((shot.speed_mps - speed * factor * gain).abs() < 1e-5);
        assert_eq!(p.clip().impact.shot, shot);
        assert!(p.app.world().resource::<SimState>().balls["cue"].angular_velocity[2] < 0.);
        assert!(!p.controls().auto_adjusted());
        if manual {
            // Inspect the original address in replay after moving away from
            // the rail. Today's layout must not be used to solve an old cue.
            p.frame(&[], false, Vec2::ZERO);
            p.settle();
            place(&mut p, "cue", Point::default());
            p.key(KeyR);
            let mut replay = p.app.world_mut().resource_mut::<Replay>();
            let player = replay.player.as_mut().unwrap();
            player.time = 0.;
            player.paused = true;
            p.frame(&[], false, Vec2::ZERO);
            assert_eq!(p.cue_pose().unwrap(), address);
        }
    }
}

#[test]
fn instant_break_switch_resolves_the_new_tip_before_committing_a_shot() {
    let mut p = against_rail();
    let snooker = p.controls().tip();
    p.frame(&[KeyB, ShiftLeft, KeyT], false, Vec2::ZERO);
    let impact = p.clip().impact;
    assert_eq!(impact.cue, CueKind::Break);
    assert!(impact.shot.tip.height > snooker.height + 0.01);
    assert_eq!(impact.shot.elevation_rad, 7_f32.to_radians());
    assert_eq!(impact.shot.speed_mps, 11.);
}

#[test]
fn follow_through_can_cross_a_ball_without_moving_it_or_sounding_another_impact() {
    use billiards_sim::ImpactKind;
    let mut p = Player::new();
    p.load_profile(REFERENCE_STROKE);
    let t = &p.app.world().resource::<Session>().setup().table;
    let r = t.ball_radius_m;
    let behind = p.ball("cue") - Point::new(2. * r + 0.00001, 0.);
    let center = Vec3::new(behind.x, t.height_m + r, behind.z);
    place(&mut p, "1", behind);
    p.frame(&[], false, Vec2::ZERO);
    let aim = p.controls().resolved.unwrap();
    assert!(aim.angle > 15_f32.to_radians());
    p.frame(&[KeyS], false, Vec2::Y * 80.);
    p.held_motion(Vec2::NEG_Y * 100.);
    let shot = p.clip().impact.shot;
    assert_eq!(shot.elevation_rad, aim.angle);
    let mut strikes = 0;
    let mut overlap = false;
    for _ in 0..8 {
        let pose = p.cue_pose().unwrap();
        let delta = center - pose.translation;
        let axis = pose.rotation * Vec3::Y;
        let width = crate::cue::shaft_radius_at(p.clip().impact.cue, -delta.dot(axis)).unwrap();
        overlap |= delta.cross(axis).length() < r + width;
        assert_eq!(p.ball("1"), behind);
        assert_eq!(p.controls().last_shot, Some(shot));
        assert!(!p.controls().auto_adjusted());
        let world = p.app.world_mut();
        strikes += world.resource_mut::<Messages<CueImpact>>().drain().count();
        assert!(
            world
                .resource_mut::<Messages<TableImpact>>()
                .drain()
                .all(|e| !matches!(e.0.kind, ImpactKind::Ball(_)))
        );
        p.held_motion(Vec2::NEG_Y * 60.);
    }
    assert!(
        overlap,
        "the wider shaft should reach the rear ball after contact"
    );
    assert_eq!(strikes, 1);
    assert!(
        p.clip()
            .contacts
            .iter()
            .all(|e| !matches!(e.kind, ImpactKind::Ball(_)))
    );
}

#[test]
fn blockers_are_live_and_an_impossible_contact_cannot_emit_a_strike() {
    let mut p = Player::new();
    let start = p.ball("cue");
    place(&mut p, "1", start - Point::new(0.05716, 0.));
    p.frame(&[], false, Vec2::ZERO);
    assert!(p.controls().cue_angle() > 15_f32.to_radians());
    assert_eq!(p.controls().tip().height, CueTipOffset::MAX_RADIUS);
    p.app
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::ZERO,
        ));
    for removed in [true, false] {
        let mut sim = p.app.world_mut().resource_mut::<SimState>();
        let ball = sim.balls.get_mut("1").unwrap();
        ball.pocketed = removed;
        ball.out_of_bounds = !removed;
        p.frame(&[], false, Vec2::ZERO);
        assert!(!p.controls().auto_adjusted());
        assert!(!p.controls().blocked());
    }
    // Exercise the fail-closed path, even though legal placements normally
    // leave enough room for the steepest available shot.
    let mut sim = p.app.world_mut().resource_mut::<SimState>();
    let ball = sim.balls.get_mut("1").unwrap();
    ball.out_of_bounds = false;
    ball.position = start;
    p.key(KeyT);
    assert!(p.controls().blocked() && p.cue_pose().is_none());
    p.frame(&[KeyS], false, Vec2::Y * 80.);
    assert!(p.controls().withdrawal().is_none());
    assert!(p.controls().last_shot.is_none());
    assert_eq!(
        p.app.world().resource::<Session>().phase(),
        SessionPhase::Ready
    );
    assert!(p.app.world().resource::<Replay>().latest().is_none());
    assert!(p.app.world().resource::<Messages<CueImpact>>().is_empty());
    p.reset_layout();
    assert!(!p.controls().blocked() && !p.controls().auto_adjusted());
}

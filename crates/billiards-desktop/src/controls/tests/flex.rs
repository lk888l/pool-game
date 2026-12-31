//! Exercise S through the real desktop controls, fixed ticks and replay.
use super::*;
use crate::{cue::ShaftBend, flex::SnookerFlex};
use KeyCode::*;
use billiards_sim::{HZ, ImpactKind, launch_velocity};

fn bend(p: &Player) -> ShaftBend {
    *p.app.world().get::<ShaftBend>(p.cue).unwrap()
}

fn seek_bend(p: &mut Player, elapsed: f64) -> ShaftBend {
    let mut replay = p.app.world_mut().resource_mut::<Replay>();
    let (clip, player) = replay.active_mut().unwrap();
    player.time = clip.strike_time() + elapsed;
    player.paused = true;
    p.frame(&[], false, Vec2::ZERO);
    bend(p)
}

fn prepare(p: &mut Player, hardness: u8, tip: CueTipOffset) {
    p.load_profile(&format!(
        "(cue: Snooker, cue_profiles: {{Snooker: (hardness: {hardness}, tip: Medium)}}, aim: (natural_cps: 1000., stroke_scale: 0.55, side_spin_mode: Parallel))"
    ));
    p.reset_layout();
    let mut sim = p.app.world_mut().resource_mut::<SimState>();
    assert!(sim.place_ball("cue", Point::new(-0.25, 0.)));
    // Keep the long approach to the end rail unobstructed on side shots.
    for (id, x) in [("1", 0.20), ("2", 0.35), ("3", 0.50), ("9", 0.65)] {
        assert!(sim.place_ball(id, Point::new(x, 0.4)));
    }
    if tip.height != 0. {
        assert!(sim.place_ball("1", Point::new(-0.07, 0.)));
    }
    p.key(KeyG);
    p.app.world_mut().resource_mut::<Controls>().tip = tip;
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(p.controls().tip(), tip);
}

/// Suppress only the preload in the control group. Everything else, down to
/// the individual reports and which tick receives contact, is identical.
fn push(p: &mut Player, cps: f32, pressed: bool) {
    p.frame(&[KeyS], false, Vec2::ZERO);
    if !pressed {
        p.app.world_mut().resource_mut::<Controls>().stroke = Some(Stroke::default());
    }
    let step = Vec2::Y * (cps * 0.020);
    for _ in 0..5 {
        p.held_motion(step);
    }
    p.held_motion(Vec2::ZERO);
    let peak = bend(p).amount_m;
    for _ in 0..5 {
        p.held_motion(-step);
    }
    assert_eq!(p.clip().impact.flex.peak_m, peak);
    assert_eq!(p.clip().impact.shot.tip_grip, 1.);
    assert_eq!(p.clip().impact.shot.squirt_scale, 1.);
    assert_eq!(p.clip().impact.shot.direction, Point::new(1., 0.));
    assert_eq!(p.clip().impact.shot.elevation_rad, DEFAULT_ELEVATION_RAD);
    assert_eq!(p.clip().impact.shot, p.controls().last_shot.unwrap());
    assert_eq!(
        p.clip().impact.shot,
        p.app
            .world()
            .resource::<Session>()
            .active_command()
            .unwrap()
    );
}

#[test]
fn pressure_changes_one_real_impulse_and_preserves_the_touch_range() {
    let mut p = Player::position_play();
    for hardness in 5..=7 {
        for (ratio, target) in [(0.5, 0.5), (1., 1.2062222), (1.5, 2.4355556), (2., 4.59)] {
            let [plain, loaded] = [false, true].map(|pressed| {
                prepare(&mut p, hardness, CueTipOffset::CENTER);
                push(&mut p, 1000. * ratio, pressed);
                let hit = p.clip().impact;
                let sim = p.app.world().resource::<SimState>();
                assert_eq!(sim.balls["cue"].velocity.z, 0.);
                assert_eq!(sim.balls["cue"].angular_velocity[1], 0.);
                let start = p.clip().launch_speed_mps;
                let mut events = p.app.world_mut().resource_mut::<Messages<CueImpact>>();
                assert_eq!(events.drain().collect::<Vec<_>>(), [hit]);
                p.frame(&[], false, Vec2::ZERO);
                (hit, start)
            });
            let actual = loaded.0;
            if hardness == 6 {
                assert!((actual.shot.speed_mps - target).abs() < 2e-6);
            }
            if ratio <= 0.5 {
                assert_eq!(plain.0.shot, actual.shot);
                assert_eq!(plain.1, loaded.1);
            } else {
                assert!(loaded.1 > plain.1);
                assert!(actual.impulse_ns > plain.0.impulse_ns);
                assert!((actual.flex.peak_m * 1000. - (10.5 - f32::from(hardness))).abs() < 1e-5);
            }
            assert!(
                (actual.shot.speed_mps / plain.0.shot.speed_mps
                    - actual.flex.gain(actual.profile) as f32)
                    .abs()
                    < 1e-6
            );
            println!(
                "centre h={hardness} hand={ratio} input {:.6} -> {:.6}, launch {:.6} -> {:.6}",
                plain.0.shot.speed_mps, actual.shot.speed_mps, plain.1, loaded.1
            );
        }
    }
}

#[test]
fn snooker_bend_setting_matches_preview_and_real_strokes() {
    let mut p = Player::position_play();
    for (mm, speed) in [(0., 4.5), (2., 4.545), (4.5, 4.59), (6., 4.59)] {
        prepare(&mut p, 6, CueTipOffset::CENTER);
        p.load_profile(&format!(
            "(cue: Snooker, cue_profiles: {{Snooker: (hardness: 6, tip: Medium, bend_mm: Some({mm:.1}))}}, aim: (natural_cps: 1000., stroke_scale: 0.55))"
        ));
        let profile = p.app.world().resource::<Settings>().profile();
        let preview = preview_speeds(CueKind::Snooker, profile, 6.5);
        assert_eq!(preview[0], 0.5);
        assert!((preview[2] - speed).abs() < 1e-6);
        push(&mut p, 2000., true);
        let impact = p.clip().impact;
        assert_eq!(impact.profile.bend_mm, Some(mm));
        assert!((impact.flex.peak_m * 1000. - mm).abs() < 1e-5);
        assert_eq!(impact.shot.speed_mps, preview[2]);
        assert_eq!(impact.flex == SnookerFlex::default(), mm == 0.);
        p.frame(&[], false, Vec2::ZERO);
    }
}

#[test]
fn measured_draw_follow_swerve_and_rail_exit_come_from_the_simulation() {
    let mut p = Player::position_play();
    for hardness in 5..=7 {
        for height in [-0.4, 0.4] {
            let [base, loaded] = [false, true].map(|pressed| {
                let tip = CueTipOffset { side: 0., height };
                prepare(&mut p, hardness, tip);
                push(&mut p, 1500., pressed);
                let shot = p.clip().impact.shot;
                assert_eq!(shot.tip, tip);
                let setup = p.app.world().resource::<Session>().setup();
                let v = launch_velocity(shot, setup.table.ball_radius_m, &setup.cloth).unwrap();
                assert!(v.angular.z * height < 0.);
                let world = p.app.world_mut();
                let mut contact = None;
                for _ in 0..160 {
                    world.run_schedule(FixedUpdate);
                    let sim = world.resource::<SimState>();
                    if let Some(collision) = sim
                        .impacts
                        .iter()
                        .find(|i| matches!(i.kind, ImpactKind::Ball(_)))
                    {
                        assert_eq!(collision.ball, "cue");
                        contact = Some((collision.time_secs(), collision.position.x));
                        break;
                    }
                }
                let (time, x) = contact.expect("head-on contact");
                for _ in 0..(0.20 * HZ) as usize {
                    world.run_schedule(FixedUpdate);
                }
                // The collision is inside a tick. Interpolate at the same
                // elapsed time instead of measuring from the next tick.
                let clip = p.clip();
                let travel = clip
                    .pose("cue", clip.strike_time() + time + 0.20)
                    .unwrap()
                    .position
                    .x
                    - x;
                assert!(travel * height > 0.);
                for _ in 0..84 {
                    p.app.world_mut().run_schedule(FixedUpdate);
                }
                let clip = p.clip();
                let later = clip
                    .pose("cue", clip.strike_time() + time + 0.55)
                    .unwrap()
                    .position
                    .x
                    - x;
                p.frame(&[], false, Vec2::ZERO);
                (v.angular.z.abs(), travel * 1000., later * 1000.)
            });
            println!(
                "h={hardness} height={height} |spin| {:.3} -> {:.3} rad/s, 200 ms {:.3} -> {:.3} mm, 550 ms {:.3} -> {:.3} mm",
                base.0, loaded.0, base.1, loaded.1, base.2, loaded.2
            );
            assert!(loaded.0 > base.0 && (loaded.1 - base.1).abs() > 0.001);
            assert!(loaded.2.abs() > base.2.abs());
        }
        let sides = [-0.5, 0.5].map(|side| {
            let [base, loaded] = [false, true].map(|pressed| {
                prepare(&mut p, hardness, CueTipOffset { side, height: 0. });
                push(&mut p, 2000., pressed);
                let setup = p.app.world().resource::<Session>().setup();
                let v = launch_velocity(p.clip().impact.shot, setup.table.ball_radius_m, &setup.cloth).unwrap();
                let initial = v.linear.z.atan2(v.linear.x);
                let world = p.app.world_mut();
                let mut lateral = None;
                let mut swerve = None;
                let mut exit = None;
                let first = &world.resource::<SimState>().balls["cue"];
                let spin = first.angular_velocity[1];
                assert!(spin * side > 0. && initial * side < 0.);
                for _ in 0..400 {
                    world.run_schedule(FixedUpdate);
                    let sim = world.resource::<SimState>();
                    let b = &sim.balls["cue"];
                    if lateral.is_none() && b.position.x >= 0.25 {
                        let prev = b.previous_position;
                        let t = (0.25 - prev.x) / (b.position.x - prev.x);
                        lateral = Some(1000. * prev.z.lerp(b.position.z, t));
                        // Use the segment containing the 50 cm crossing, just
                        // as the rendered review does with the recorded poses.
                        let along = b.position - prev;
                        let turn = (along.z.atan2(along.x) - initial).to_degrees();
                        assert!(turn * side > 0.);
                        swerve = Some(turn);
                    }
                    if let Some(rail) = sim
                        .impacts
                        .iter()
                        .find(|hit| hit.kind == ImpactKind::Cushion)
                    {
                        exit = Some(rail.outgoing.z.atan2(-rail.outgoing.x).to_degrees());
                        break;
                    }
                }
                p.frame(&[], false, Vec2::ZERO);
                (spin, lateral.unwrap(), exit.unwrap(), swerve.unwrap())
            });
            println!(
                "h={hardness} side={side} spin {:.3} -> {:.3} rad/s, 50 cm {:.4} -> {:.4} mm, bank {:.4} -> {:.4} deg, turn {:.5} -> {:.5} deg",
                base.0, loaded.0, base.1, loaded.1, base.2, loaded.2, base.3, loaded.3
            );
            assert!(loaded.0.abs() > base.0.abs());
            assert!((loaded.1 - base.1).abs() > 0.001);
            assert!((loaded.2 - base.2).abs() > 0.0001);
            assert!((loaded.3 - base.3).abs() > 0.0001);
            [base, loaded]
        });
        for (left, right) in sides[0].iter().zip(sides[1]) {
            assert!((left.0 + right.0).abs() < 1e-5);
            assert!((left.1 + right.1).abs() < 1e-4);
            assert!((left.2 + right.2).abs() < 1e-4);
            assert!((left.3 + right.3).abs() < 1e-5);
        }
    }
}

#[test]
fn live_bend_matches_seeking_and_retry_picks_up_new_profile() {
    let mut p = Player::position_play();
    prepare(&mut p, 6, CueTipOffset::CENTER);
    let mut poses = Vec::new();
    p.frame(&[KeyS], false, Vec2::ZERO);
    for dy in [
        40., 40., 40., 0., 0., -30., -30., -30., -30., 0., 0., 0., 0., 0., 0., 0.,
    ] {
        p.held_motion(Vec2::Y * dy);
        poses.push(bend(&p));
    }
    assert!(poses[0].amount_m > 0. && poses[0].amount_m < poses[1].amount_m);
    assert!((poses[2].amount_m - 0.0045).abs() < 1e-7);
    assert_eq!(poses[2], poses[4]);
    assert!(poses[4].amount_m > poses[5].amount_m && poses[5].amount_m > poses[6].amount_m);
    assert!(poses[9].amount_m < 0. && poses[10].amount_m > 0.);
    assert_eq!(poses[15].amount_m, 0.);
    let strike = p.clip().strike_time();
    let impact = p.clip().impact;
    let finish = p.controls().finish.unwrap();
    let after = finish.elapsed(p.app.world().resource::<Time<Virtual>>().elapsed_secs_f64());
    let cue = CueKind::Snooker;
    let remaining = p
        .app
        .world()
        .resource::<Chalk>()
        .face(cue)
        .coverage(impact.shot.tip);
    assert!(remaining < 1.);
    let [_, once] = Chalk::default().strike(cue, impact.shot);
    assert_eq!(remaining, once.coverage(impact.shot.tip));
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    p.equip(CueKind::American, 7, TipHardness::Soft);
    p.key(KeyR);
    for i in [10, 2, 15, 5, 9, 6, 7, 1, 4, 0] {
        let mut replay = p.app.world_mut().resource_mut::<Replay>();
        let player = replay.player.as_mut().unwrap();
        player.paused = true;
        player.time = strike
            + if i < 8 {
                (i as f64 - 8.) * 0.020
            } else {
                after - (15 - i) as f64 * 0.020
            };
        p.frame(&[], false, Vec2::ZERO);
        let actual = bend(&p).shader();
        for (a, b) in actual.into_iter().zip(poses[i].shader()) {
            assert!((a - b).abs() < 1e-6, "index {i}: {a} vs {b}");
        }
    }
    assert_eq!(p.clip().impact, impact);
    assert_eq!(
        p.app
            .world()
            .resource::<Chalk>()
            .face(cue)
            .coverage(impact.shot.tip),
        remaining
    );
    p.key(KeyR);
    p.equip(cue, 5, TipHardness::Medium);
    p.key(F1);
    p.key(KeyG);
    p.push(1500.);
    assert!((p.clip().impact.flex.peak_m - 0.0055).abs() < 1e-7);
}

#[test]
fn snooker_side_bend_tracks_the_strike_in_both_aim_modes_and_replay() {
    let mut p = Player::position_play();
    for (mode, side, height, preload) in [
        ("Parallel", 0.5, 0., true),
        ("Parallel", -0.3, 0.4, false),
        ("BridgePivot", 0.3, -0.4, true),
        ("BridgePivot", -0.5, 0., false),
    ] {
        let tip = CueTipOffset { side, height };
        prepare(&mut p, 6, tip);
        let mm = if preload { 4.5 } else { 0. };
        p.load_profile(&format!(
            "(cue_profiles: {{Snooker: (hardness: 6, tip: Medium, bend_mm: Some({mm:.1}))}}, aim: (natural_cps: 1000., side_spin_mode: {mode}))"
        ));
        p.frame(&[KeyS], false, Vec2::Y * 200.);
        assert_eq!(bend(&p).side_m, 0.);
        assert_eq!(bend(&p).amount_m > 0., preload);
        let before = (p.cue_pose().unwrap().rotation * Vec3::Y).xz().normalize();
        for _ in 0..5 {
            p.held_motion(Vec2::NEG_Y * 40.);
        }
        let impact = p.clip().impact;
        let mut live = Vec::new();
        for _ in 0..8 {
            let now = p.app.world().resource::<Time<Virtual>>().elapsed_secs_f64();
            let t = p.controls().finish.unwrap().elapsed(now);
            let shape = bend(&p);
            assert!(
                (shape.side_m - impact.side_bend_m(t)).abs() < 1e-7,
                "{mode} {tip:?} at {t:.8}: {shape:?}",
            );
            assert_eq!(shape.amount_m, impact.bend_m(t));
            // Side spin cannot rotate the whole snooker cue around its tip.
            let axis = p.cue_pose().unwrap().rotation * Vec3::Y;
            assert!(before.abs_diff_eq(axis.xz().normalize(), 1e-6));
            live.push((t, shape));
            p.held_motion(Vec2::ZERO);
        }
        assert!(live.iter().any(|(_, b)| b.side_m * side > 0.0002));
        assert!(live.iter().any(|(_, b)| b.side_m * side < 0.));
        assert_eq!(live.last().unwrap().1, default());
        p.frame(&[], false, Vec2::ZERO);
        p.settle();
        // Move a ball into the recorded shaft and change the current cue.
        // Neither may influence clearance or stiffness when seeking the clip.
        let at = impact.shot.direction;
        let obstacle = Point::new(
            p.clip().anchor.x - 0.12 * at.x,
            p.clip().anchor.z - 0.12 * at.z,
        );
        assert!(
            p.app
                .world_mut()
                .resource_mut::<SimState>()
                .place_ball("1", obstacle)
        );
        p.equip(CueKind::American, 9, TipHardness::Hard);
        p.key(KeyR);
        for &(t, expected) in live.iter().rev() {
            let actual = seek_bend(&mut p, t);
            assert!((actual.side_m - expected.side_m).abs() < 1e-7);
            assert!((actual.amount_m - expected.amount_m).abs() < 1e-7);
        }
        for ms in [-10., 0., 20., 65., 100., 130.] {
            let t = ms / 1000.;
            assert!((seek_bend(&mut p, t).side_m - impact.side_bend_m(t)).abs() < 1e-7);
        }
        p.key(KeyR);
    }
}

#[test]
fn snooker_side_follow_through_brakes_before_the_near_cushion() {
    let tip_position = |p: &Player| {
        let pose = p.cue_pose().unwrap();
        pose.translation - pose.rotation * Vec3::Z * bend(p).side_m
    };
    let mut p = Player::position_play();
    for sign in [-1., 1.] {
        let tip = CueTipOffset {
            side: sign * 0.5,
            height: 0.,
        };
        prepare(&mut p, 6, tip);
        let world = p.app.world_mut();
        let table = &world.resource::<Session>().setup().table;
        let edge = table.width_m * 0.5;
        let at = Point::new(-0.25, sign * (edge - table.ball_radius_m - 0.0001));
        assert!(world.resource_mut::<SimState>().place_ball("cue", at));
        world.resource_mut::<Controls>().yaw = sign * 0.25;
        p.frame(&[], false, Vec2::ZERO);
        p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
        let impact = p.clip().impact;
        assert_eq!(impact.shot.tip, tip);
        assert_eq!(impact.shot.speed_mps, 4.5);
        assert!(sign * bend(&p).side_m > 0.);
        let mut samples = Vec::new();
        for _ in 0..10 {
            let head = tip_position(&p);
            assert!(sign * head.z + impact.cue.tip_mm() * 0.0005 < edge);
            let now = p.app.world().resource::<Time<Virtual>>().elapsed_secs_f64();
            samples.push((p.controls().finish.unwrap().elapsed(now), head));
            p.frame(&[], false, Vec2::ZERO);
        }
        p.settle();
        p.key(KeyR);
        for (elapsed, head) in samples.into_iter().rev() {
            seek_bend(&mut p, elapsed);
            assert!(head.abs_diff_eq(tip_position(&p), 1e-6));
        }
        p.key(KeyR);
    }
}

#[test]
fn snooker_side_clearance_replays_the_blocker_even_after_a_smaller_rerack() {
    let mut p = Player::new();
    p.load_profile("(cue: Snooker, aim: (side_spin_mode: Parallel))");
    let origin = p.ball("cue");
    // Ball 15 clears the straight cue by a fraction of a millimetre
    // but leaves too little room for a full swing towards it.
    let obstacle = origin + Point::new(-0.085, 0.0528);
    assert!(
        p.app
            .world_mut()
            .resource_mut::<SimState>()
            .place_ball("15", obstacle)
    );
    p.frame(&[KeyE], false, Vec2::X * 160.);
    p.frame(&[], false, Vec2::ZERO);
    assert!(!p.controls().auto_adjusted());
    p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
    let now = p.app.world().resource::<Time<Virtual>>().elapsed_secs_f64();
    let t = p.controls().finish.unwrap().elapsed(now);
    let actual = bend(&p).side_m;
    let free = p.clip().impact.side_bend_m(t);
    assert!(
        actual > 0. && actual < free,
        "permitted {actual}, free {free}"
    );
    assert_eq!(p.ball("15"), obstacle);
    p.settle();
    p.overview();
    p.key(Digit4);
    p.frame(&[], false, Vec2::ZERO);
    assert!(
        !p.app
            .world()
            .resource::<SimState>()
            .balls
            .contains_key("15")
    );
    p.key(KeyR);
    assert!((seek_bend(&mut p, t).side_m - actual).abs() < 1e-7);
}

#[test]
fn snooker_side_rebound_keeps_its_timing_at_quarter_speed_across_frame_rates() {
    use bevy::time::TimeUpdateStrategy::ManualDuration;
    use std::time::Duration;

    let mut p = Player::position_play();
    prepare(
        &mut p,
        6,
        CueTipOffset {
            side: 0.5,
            height: 0.,
        },
    );
    p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
    p.settle();
    p.key(KeyR);
    p.key(ArrowDown);
    p.key(ArrowDown);
    let impact = p.clip().impact;
    let strike = p.clip().strike_time();
    // At all three frame rates, 1/6 second is an integer number of
    // frames. Start just before contact to land on the peak together.
    let start = 0.020 - 0.25 / 6.;
    for fps in [30, 60, 144] {
        let step = 1. / f64::from(fps);
        p.app
            .insert_resource(ManualDuration(Duration::from_secs_f64(step)));
        let mut replay = p.app.world_mut().resource_mut::<Replay>();
        let player = replay.player.as_mut().unwrap();
        assert_eq!(player.speed, 0.25);
        player.time = strike + start;
        for i in 1..=4 * (fps / 6) {
            p.frame(&[], false, Vec2::ZERO);
            let t = start + f64::from(i) * 0.25 * step;
            let side = bend(&p).side_m;
            assert!(
                (side - impact.side_bend_m(t)).abs() < 1e-8,
                "{fps} fps at {t}"
            );
            if i == fps / 6 {
                assert!((side - 0.002).abs() < 1e-8);
            }
        }
        assert_eq!(bend(&p), ShaftBend::default());
    }
}

#[test]
fn snooker_side_bend_preserves_the_whole_shot_and_chalk() {
    let [visible, hidden] = [true, false].map(|visible| {
        let mut p = Player::position_play();
        prepare(
            &mut p,
            6,
            CueTipOffset {
                side: 0.5,
                height: 0.,
            },
        );
        if !visible {
            p.overview();
        }
        p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
        let hit = p.clip().impact;
        assert_eq!(bend(&p).side_m > 0., visible);
        let ball = &p.app.world().resource::<SimState>().balls["cue"];
        let launch = (ball.velocity, ball.angular_velocity);
        let mut strikes = Vec::new();
        for _ in 0..10 {
            strikes.extend(
                p.app
                    .world_mut()
                    .resource_mut::<Messages<CueImpact>>()
                    .drain(),
            );
            p.frame(&[], false, Vec2::ZERO);
        }
        assert_eq!(strikes, [hit]);
        p.settle();
        let clip = p.clip();
        assert!(clip.contacts.iter().any(|i| i.kind == ImpactKind::Cushion));
        let track: Vec<_> = (0..=(clip.elapsed() * HZ).round() as u64)
            .map(|tick| clip.pose("cue", clip.strike_time() + tick as f64 / HZ))
            .collect();
        let chalk: Vec<_> = p
            .app
            .world()
            .resource::<Chalk>()
            .face(hit.cue)
            .samples()
            .collect();
        (
            hit,
            launch,
            clip.launch_speed_mps,
            track,
            clip.contacts.clone(),
            chalk,
        )
    });
    assert_eq!(visible, hidden);
}

#[test]
fn more_hand_motion_after_contact_extends_only_the_cue() {
    let mut p = Player::position_play();
    let [stop, push_on] = [0., -36.].map(|dy| {
        prepare(
            &mut p,
            6,
            CueTipOffset {
                side: 0.2,
                height: -0.3,
            },
        );
        push(&mut p, 2000., true);
        let impact = p.clip().impact;
        let mut events = Vec::new();
        for i in 0..14 {
            events.extend(
                p.app
                    .world_mut()
                    .resource_mut::<Messages<CueImpact>>()
                    .drain(),
            );
            p.held_motion(Vec2::Y * if i < 6 { dy } else { 0. });
        }
        assert_eq!(events, [impact]);
        assert_eq!(bend(&p), ShaftBend::default());
        let end = p.cue_pose().unwrap().translation;
        let clip = p.clip();
        let flight: Vec<_> = (0..=60)
            .map(|tick| {
                clip.pose("cue", clip.strike_time() + tick as f64 / HZ)
                    .unwrap()
            })
            .collect();
        let wear = p
            .app
            .world()
            .resource::<Chalk>()
            .face(impact.cue)
            .coverage(impact.shot.tip);
        p.frame(&[], false, Vec2::ZERO);
        (end, impact, flight, wear)
    });
    assert!(push_on.0.x - stop.0.x > 0.001);
    assert_eq!(stop.1, push_on.1);
    assert_eq!(stop.2, push_on.2);
    assert_eq!(stop.3, push_on.3);
}

#[test]
fn interrupted_strokes_fixed_speeds_and_elevated_shots_have_no_stale_load() {
    let mut p = Player::position_play();
    prepare(&mut p, 6, CueTipOffset::CENTER);
    p.frame(&[KeyS], false, Vec2::Y * 180.);
    assert!(bend(&p).amount_m > 0.);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(bend(&p), default());
    assert!(p.controls().last_shot.is_none());
    assert_eq!(
        p.app
            .world()
            .resource::<Chalk>()
            .face(CueKind::Snooker)
            .coverage(CueTipOffset::CENTER),
        1.
    );
    for hardness in 5..=7 {
        for hard in [false, true] {
            let tip = CueTipOffset {
                side: 0.3,
                height: -0.4,
            };
            prepare(&mut p, hardness, tip);
            p.frame(
                if hard { &[ShiftLeft, KeyT] } else { &[KeyT] },
                false,
                Vec2::ZERO,
            );
            let hit = p.clip().impact;
            assert_eq!(hit.flex, SnookerFlex::default());
            assert_eq!(
                hit.shot,
                ShotCommand {
                    tip,
                    ..ShotCommand::centered(Point::new(1., 0.), if hard { 4.5 } else { 2. })
                }
            );
            // Fixed speed suppresses the vertical preload. The fresh
            // right-hand hit can still move the tip at the rendered time.
            let now = p.app.world().resource::<Time<Virtual>>().elapsed_secs_f64();
            let elapsed = p.controls().finish.unwrap().elapsed(now);
            assert_eq!(bend(&p).amount_m, 0.);
            assert_eq!(bend(&p).side_m, hit.side_bend_m(elapsed));
            assert!(bend(&p).side_m > 0.);
        }
    }
    for deg in [7_f32, 13.5, 20., 45.] {
        prepare(&mut p, 6, CueTipOffset::CENTER);
        p.app.world_mut().resource_mut::<Controls>().cue_angle = deg.to_radians();
        p.push(2000.);
        let expected = if deg == 7. {
            0.0045
        } else if deg < 20. {
            0.00225
        } else {
            0.
        };
        assert!((p.clip().impact.flex.peak_m - expected).abs() < 1e-7);
    }
}

#[test]
fn losing_control_of_the_cue_drops_pressure_even_if_s_is_still_down() {
    for exit in [Some(KeyO), Some(KeyV), Some(Escape), Some(F2), None] {
        let mut p = Player::position_play();
        prepare(&mut p, 6, CueTipOffset::CENTER);
        p.frame(&[KeyS], false, Vec2::Y * 180.);
        assert!(bend(&p).amount_m > 0.);
        if let Some(key) = exit {
            p.frame(&[KeyS, key], false, -Vec2::Y * 200.);
        } else {
            p.app
                .world_mut()
                .get_mut::<Window>(p.window)
                .unwrap()
                .focused = false;
            p.held_motion(-Vec2::Y * 200.);
        }
        assert_eq!(bend(&p), default(), "{exit:?}");
        assert!(p.controls().stroke.is_none() && p.controls().last_shot.is_none());
        assert!(p.app.world().resource::<Replay>().clip.is_none());
        if exit == Some(F2) {
            p.key(KeyK);
            p.frame(&[KeyS], false, Vec2::Y * 130.);
            assert!(p.controls().withdrawal().is_some());
            assert_eq!(bend(&p), default());
        }
    }
}

#[test]
fn other_cues_match_the_original_unloaded_stroke_including_ball_and_spin() {
    let mut p = Player::position_play();
    for cue in CueKind::PLAYABLE
        .into_iter()
        .filter(|c| *c != CueKind::Snooker)
    {
        let [base, normal] = [false, true].map(|manual| {
            let profile = cue.default_profile();
            p.equip(cue, profile.hardness, profile.tip);
            p.reset_layout();
            p.key(KeyG);
            p.app.world_mut().resource_mut::<Controls>().tip = CueTipOffset {
                side: 0.25,
                height: -0.3,
            };
            p.frame(&[KeyS], false, Vec2::ZERO);
            if !manual {
                p.app.world_mut().resource_mut::<Controls>().stroke = Some(Stroke::default());
            }
            p.held_motion(Vec2::Y * 180.);
            assert_eq!(bend(&p), default());
            for _ in 0..5 {
                p.held_motion(-Vec2::Y * 36.);
            }
            let impact = p.clip().impact;
            assert_eq!(impact.cue, cue);
            assert_eq!(impact.flex, default());
            let sim = p.app.world().resource::<SimState>();
            let b = &sim.balls["cue"];
            let output = (impact, b.velocity, b.angular_velocity, b.position);
            p.frame(&[], false, Vec2::ZERO);
            output
        });
        assert_eq!(base, normal);
    }
}

#[test]
fn legacy_snooker_settings_keep_bridge_aim_squirt_and_combined_spin_axes() {
    let mut p = Player::position_play();
    for side in [-0.3, 0.3] {
        for height in [-0.35, 0.35] {
            let [plain, loaded] = [false, true].map(|manual| {
                p.load_profile("(cue: Snooker, cue_speeds_mps: {Snooker: 7.5}, aim: (natural_cps: 1085.089, stroke_scale: 0.55, side_spin_mode: BridgePivot, squirt_scale: 1.25))");
                p.reset_layout();
                let settings = p.app.world().resource::<Settings>();
                assert_eq!(settings.profile().hardness, 6);
                assert_eq!(settings.profile().tip, TipHardness::Medium);
                assert_eq!(settings.speed_limit(12.), 7.5);
                p.key(KeyG);
                let tip = CueTipOffset { side, height };
                p.app.world_mut().resource_mut::<Controls>().tip = tip;
                p.frame(&[KeyS], false, Vec2::ZERO);
                if !manual {
                    p.app.world_mut().resource_mut::<Controls>().stroke = Some(Stroke::default());
                }
                let step = Vec2::Y * (1085.089 * 0.040);
                p.held_motion(5. * step);
                for _ in 0..5 {
                    p.held_motion(-step);
                }
                let shot = p.clip().impact.shot;
                assert_eq!(shot.tip, tip);
                assert!(shot.direction.z * side > 0.);
                assert_eq!(shot.squirt_scale, 1.25);
                let setup = p.app.world().resource::<Session>().setup();
                let v = launch_velocity(shot, setup.table.ball_radius_m, &setup.cloth).unwrap();
                assert!(v.angular.y * side > 0. && v.angular.z * height < 0.);
                p.frame(&[], false, Vec2::ZERO);
                (shot, v)
            });
            assert_eq!(
                plain.0,
                ShotCommand {
                    speed_mps: plain.0.speed_mps,
                    ..loaded.0
                }
            );
            assert!((loaded.0.speed_mps / plain.0.speed_mps - 1.02).abs() < 1e-6);
            assert!(loaded.1.linear.length() > plain.1.linear.length());
            assert!(loaded.1.angular.length() > plain.1.angular.length());
        }
    }
}

//! Spatial regression cases use the production schedule, including the
//! compliant ball and rail contacts and the visible pocket return path.
use bevy::prelude::*;
use billiards_domain::{
    BallFriction, BallRole, Catalog, DEFAULT_ELEVATION_RAD, FactKind, MAX_ELEVATION_RAD, Point,
    Setup, ShotCommand,
};
use billiards_sim::{
    GRAVITY, HZ, ImpactKind, MIN_HOP_M, SimControl, SimState, SimulationPlugin, Support,
    launch_velocity,
};
use std::path::Path;

const EAST: Point = Point::new(1., 0.);
const NORTH: Point = Point::new(0., 1.);

fn equipment() -> Setup {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron");
    Catalog::load(&path).unwrap().setup(0).unwrap()
}
fn jump(speed: f32, angle: f32) -> ShotCommand {
    ShotCommand {
        elevation_rad: angle.to_radians(),
        ..ShotCommand::centered(EAST, speed)
    }
}
fn alone(at: Point) -> Setup {
    let mut setup = equipment();
    setup.practice.balls.retain(|b| b.role == BallRole::Cue);
    setup.practice.balls[0].position = at;
    setup
}
fn start(setup: Setup, shot: ShotCommand) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    app.world_mut().resource_mut::<SimControl>().reset(setup);
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().resource_mut::<SimControl>().strike(shot);
    app
}
fn tick(app: &mut App) -> &SimState {
    app.world_mut().run_schedule(FixedUpdate);
    app.world().resource::<SimState>()
}

#[test]
fn angle_validation_and_tiny_hop_cutoff_are_physical() {
    let setup = equipment();
    let launch = |s| launch_velocity(s, setup.table.ball_radius_m, &setup.cloth);
    for angle in [
        f32::NEG_INFINITY,
        -0.01,
        MAX_ELEVATION_RAD + 0.001,
        f32::INFINITY,
        f32::NAN,
    ] {
        let shot = ShotCommand {
            elevation_rad: angle,
            ..ShotCommand::centered(EAST, 2.)
        };
        assert!(launch(shot).is_none());
        let mut app = start(setup.clone(), shot);
        let sim = tick(&mut app);
        assert!(!sim.moving && sim.impacts.is_empty());
    }
    assert_eq!(launch(jump(11., 0.)).unwrap().linear, Vec3::X * 11.);
    assert!(launch(jump(4.5, 65.)).is_some());
    let threshold = (2. * GRAVITY * MIN_HOP_M).sqrt()
        / (DEFAULT_ELEVATION_RAD.sin() * setup.cloth.bed_restitution);
    let below = launch(ShotCommand::centered(EAST, threshold * 0.9999)).unwrap();
    let above = launch(ShotCommand::centered(EAST, threshold * 1.0001)).unwrap();
    assert!(above.linear.x > below.linear.x && above.linear.x - below.linear.x < 0.0002);
    for speed in [
        0.08,
        0.5,
        threshold * 0.9999,
        threshold * 1.0001,
        1.2,
        2.,
        11.,
    ] {
        let shot = ShotCommand::centered(EAST, speed);
        let v = launch(shot).unwrap();
        let height = v.linear.y.powi(2) / (2. * GRAVITY);
        if speed < threshold {
            assert_eq!(height, 0.);
        } else {
            assert!(height >= MIN_HOP_M);
        }
        let mut app = start(setup.clone(), shot);
        let sim = tick(&mut app);
        let cue = &sim.balls["cue"];
        assert_eq!(cue.support == Support::Air, speed >= threshold);
        assert_eq!(
            sim.impacts.iter().any(|e| e.kind == ImpactKind::Lift),
            speed >= threshold
        );
        if speed == 1.2 {
            let expected = (1.2 * DEFAULT_ELEVATION_RAD.sin() * setup.cloth.bed_restitution)
                .powi(2)
                / (2. * GRAVITY)
                * 1000.;
            assert!((height * 1000. - expected).abs() < 0.002);
        }
    }
}

#[test]
fn exact_free_flight_then_landing_inside_a_tick_without_spin_decay() {
    let at = Point::new(-0.64, 0.);
    let setup = alone(at);
    let shot = jump(4.5, 30.);
    let v = launch_velocity(shot, setup.table.ball_radius_m, &setup.cloth).unwrap();
    let flight = 2. * v.linear.y / GRAVITY;
    let distance = v.linear.x * flight;
    let mut app = start(setup.clone(), shot);
    let mut peak = 0_f32;
    let mut first_energy = None;
    let mut previous_pose = None;
    let expected_flight =
        2. * (4.5 * 30_f32.to_radians().sin() * setup.cloth.bed_restitution) / GRAVITY;
    assert!((flight - expected_flight).abs() < 1e-4 && distance > 0.70);
    let ticks = (flight * HZ as f32).ceil() as usize;
    for t in 1..=ticks {
        let sim = tick(&mut app);
        let cue = &sim.balls["cue"];
        let [prev, now] = sim.poses("cue").unwrap();
        if let Some(last) = previous_pose {
            assert_eq!(prev, last);
        }
        previous_pose = Some(now);
        assert!(sim.moving && !sim.only_spinning());
        assert!(sim.facts.is_empty());
        assert_eq!(cue.support, Support::Air);
        assert!(cue.height > 0. && now.rotation.is_normalized());
        assert!((now.position.y - setup.table.ball_radius_m - cue.height).abs() < 1e-7);
        let seconds = t as f32 / HZ as f32;
        let energy = sim.mechanical_energy_j(&setup.table);
        let initial = *first_energy.get_or_insert(energy);
        if seconds < flight {
            assert!((cue.height - (v.linear.y - 0.5 * GRAVITY * seconds) * seconds).abs() < 2e-6);
            assert!((cue.position.x - (at.x + v.linear.x * seconds)).abs() < 2e-6);
            assert_eq!(cue.angular_velocity, v.angular.to_array());
            assert_eq!(cue.velocity.x, v.linear.x);
            assert!((energy - initial).abs() < 1e-6);
        } else {
            let [hit] = sim.impacts.as_slice() else {
                panic!("landing {:?}", sim.impacts);
            };
            assert_eq!(hit.kind, ImpactKind::Bed);
            assert!((hit.time_secs() as f32 - flight).abs() < 1e-6);
            assert!((hit.position.x - at.x - distance).abs() < 2e-6);
            assert!((hit.incoming.y + v.linear.y).abs() < 1e-5);
            assert!((hit.outgoing.y - v.linear.y * setup.cloth.bed_restitution).abs() < 1e-5);
            assert!(hit.time_in_tick > 0. && hit.time_in_tick < 1. / HZ as f32);
            assert!(cue.vertical_speed > 0. && cue.vertical_speed < hit.outgoing.y);
            assert!(energy < initial);
        }
        peak = peak.max(cue.height);
    }
    let expected_peak = v.linear.y.powi(2) / (2. * GRAVITY);
    assert!((peak - expected_peak).abs() < 3e-5);
}

#[test]
fn a_jump_can_hit_on_the_way_up_clear_or_clip_on_descent() {
    for (distance, expected) in [
        (0.15, Some(true)),
        (0.28, None),
        (0.45, None),
        (0.62, Some(false)),
    ] {
        let mut setup = equipment();
        setup.practice.balls.truncate(2);
        let center = setup.practice.cue_ball().position + EAST * distance;
        setup.practice.balls[1].position = center;
        let mut app = start(setup.clone(), jump(4.5, 30.));
        let mut found = None;
        for _ in 0..67 {
            let sim = tick(&mut app);
            if let Some(hit) = sim
                .impacts
                .iter()
                .find(|e| matches!(&e.kind, ImpactKind::Ball(_)))
            {
                let delta = hit.position - Vec3::new(center.x, setup.table.ball_radius_m, center.z);
                assert!((delta.length() - 2. * setup.table.ball_radius_m).abs() < 2e-6);
                assert!(hit.position.y > setup.table.ball_radius_m + 0.03);
                assert!(hit.outgoing.y > hit.incoming.y);
                assert!(sim.balls["1"].speed() > 0.);
                found = Some(hit.incoming.y > 0.);
                break;
            }
            assert_eq!(sim.balls["1"].position, center);
            assert_eq!(sim.balls["1"].speed(), 0.);
        }
        assert_eq!(found, expected, "spacing {distance}");
    }
}

#[test]
fn the_first_rack_ball_records_release_before_gravity_slows_it() {
    let mut setup = equipment();
    // Use a lively bed so the cue strikes the apex high enough to lift ball 1.
    setup.cloth.bed_restitution = 0.60;
    let r = setup.table.ball_radius_m;
    let mut app = start(setup, ShotCommand::centered(EAST, 11.));
    for _ in 0..48 {
        let sim = tick(&mut app);
        let Some(lift) = sim
            .impacts
            .iter()
            .find(|hit| hit.ball == "1" && hit.kind == ImpactKind::Lift)
        else {
            continue;
        };
        let ball = &sim.balls["1"];
        let dt = 1. / HZ as f32 - lift.time_in_tick;
        assert!(dt > 0.001 && lift.outgoing.y > ball.vertical_speed);
        assert!((lift.outgoing.y - GRAVITY * dt - ball.vertical_speed).abs() < 0.0001);
        let height = lift.position.y - r + (lift.outgoing.y - 0.5 * GRAVITY * dt) * dt;
        assert!((height - ball.height).abs() < 0.000001);
        return;
    }
    panic!("the first object ball should leave the bed during the break");
}

#[test]
fn a_raised_break_pops_after_the_pack_but_a_symmetric_level_impact_stays_flat() {
    for level in [true, false] {
        let mut setup = equipment();
        let mut shot = ShotCommand::centered(EAST, 11.);
        if level {
            setup.cloth.ball_friction = BallFriction::Frictionless;
            shot.elevation_rad = 0.;
        }
        let mut app = start(setup.clone(), shot);
        let mut hit = None;
        let mut pre = 0_f32;
        let mut post = 0_f32;
        let mut energy = f64::INFINITY;
        for _ in 0..64 {
            let sim = tick(&mut app);
            let now = sim.mechanical_energy_j(&setup.table);
            assert!(now < energy + 1e-4, "{energy} -> {now} at {}", sim.tick());
            energy = now;
            for contact in &sim.impacts {
                if contact.ball == "cue"
                    && matches!(&contact.kind,ImpactKind::Ball(other) if other=="1")
                {
                    assert!(hit.replace(contact.clone()).is_none());
                }
            }
            let h = sim.balls["cue"].height;
            if hit.is_none() {
                pre = pre.max(h);
            } else {
                post = post.max(h);
            }
        }
        let contact = hit.unwrap();
        if level {
            assert_eq!((pre, post, contact.outgoing.y), (0., 0., 0.));
        } else {
            let expected_pre = (11. * DEFAULT_ELEVATION_RAD.sin() * setup.cloth.bed_restitution)
                .powi(2)
                / (2. * GRAVITY);
            assert!((pre - expected_pre).abs() < 0.0002, "pre {pre}");
            assert!(contact.incoming.x > 10. && contact.outgoing.x < 0.);
            assert!(post > 0.003 && post < 0.05, "post {post}");
        }
    }
}

#[test]
fn leather_jaw_shoulder_and_high_clearance_are_distinct() {
    let w = equipment().table.width_m * 0.5;
    for (x, run, speed, angle, kind) in [
        (0.04, 0.25, 6.5, DEFAULT_ELEVATION_RAD, ImpactKind::Jaw),
        (0.046, 0.25, 4.5, 14_f32.to_radians(), ImpactKind::Jaw),
        (0.40, 0.32, 4.5, 13_f32.to_radians(), ImpactKind::Cushion),
        (0.40, 0.58, 4.5, 30_f32.to_radians(), ImpactKind::RailTop),
    ] {
        let shot = ShotCommand {
            elevation_rad: angle,
            ..ShotCommand::centered(NORTH, speed)
        };
        let setup = alone(Point::new(x, w - run));
        let mut app = start(setup.clone(), shot);
        let mut contact = false;
        let mut starts = Vec::new();
        let mut peak = 0_f32;
        for _ in 0..180 {
            let sim = tick(&mut app);
            starts.extend(
                sim.facts.iter().filter_map(|f| {
                    matches!(f.kind, FactKind::RailContact { .. }).then_some(f.tick)
                }),
            );
            if let Some(hit) = sim.impacts.iter().find(|hit| hit.kind == kind) {
                assert!(hit.impulse_ns > 0.);
                contact = true;
                // Include the position at first touch, even if release is
                // reported a tick later while the ball is descending.
                peak = peak.max(hit.position.y - setup.table.ball_radius_m);
                if kind == ImpactKind::RailTop {
                    assert!((hit.position.y - setup.table.ball_radius_m - 0.038).abs() < 1e-6);
                    assert!(hit.incoming.y < 0. && hit.outgoing.y > 0.);
                } else {
                    assert!(starts.contains(&hit.tick), "missing onset for {hit:?}");
                }
            }
            if contact {
                peak = peak.max(sim.balls["cue"].height);
            }
            if !sim.moving {
                break;
            }
        }
        assert!(contact, "{kind:?}");
        if angle == DEFAULT_ELEVATION_RAD {
            // The low shot catches the facing just above bed level.
            assert!((0.0004..0.004).contains(&peak), "low jaw, peak {peak}");
        } else {
            assert!(peak > 0.025, "{kind:?}, peak {peak}");
        }
    }
}

#[test]
fn flying_across_the_mouth_is_not_a_pot_but_landing_in_it_keeps_the_return_continuous() {
    let w = equipment().table.width_m * 0.5;
    for (x, run, drop) in [(0., 0.25, false), (0.4, 0.30, false), (0., 0.85, true)] {
        let mut shot = jump(4.5, 30.);
        shot.direction = NORTH;
        let setup = alone(Point::new(x, w - run));
        let mut app = start(setup, shot);
        let mut count = (0, 0, 0);
        let mut previous = None;
        for _ in 0..800 {
            let sim = tick(&mut app);
            for fact in &sim.facts {
                match &fact.kind {
                    FactKind::Pocketed { .. } => count.0 += 1,
                    FactKind::OutOfBounds { .. } => count.1 += 1,
                    FactKind::Settled => count.2 += 1,
                    other => panic!("unexpected {other:?}"),
                }
            }
            if let Some([a, b]) = sim.poses("cue") {
                if let Some(last) = previous {
                    assert_eq!(a, last);
                }
                assert!(b.position.distance(a.position) < 0.025);
                previous = Some(b);
            }
            if !sim.moving {
                break;
            }
        }
        let sim = app.world().resource::<SimState>();
        assert_eq!(count, (drop as i32, (!drop) as i32, 1));
        assert_eq!(sim.balls["cue"].pocketed, drop);
        assert_eq!(sim.balls["cue"].out_of_bounds, !drop);
        assert_eq!(sim.poses("cue").is_some(), drop);
        assert_eq!(sim.returns.len(), usize::from(drop));
        assert!(
            app.world_mut()
                .resource_mut::<SimState>()
                .place_ball("cue", Point::default())
        );
        let sim = tick(&mut app);
        let ball = &sim.balls["cue"];
        assert!(!ball.removed() && ball.support == Support::Cloth && ball.height == 0.);
        assert!(sim.facts.is_empty() && sim.impacts.is_empty());
    }
}

#[test]
fn spin_and_elevation_sweep_across_both_sides_of_each_mouth() {
    // Cross the bed, deck, jaw and bag boundaries at both shallow and steep
    // angles. Exercise the actual topology of all six cutouts.
    let base = equipment();
    let geometry = base.table.geometry();
    let mut worst = 0_f64;
    let mut cases = 0;
    let mut failures = Vec::new();
    for pocket in &geometry.pockets {
        let normal = pocket.outward;
        let tangent = Point::new(-normal.z, normal.x);
        let mouth = (pocket.mouth[1] - pocket.mouth[0]).length() * 0.5;
        let origin = (pocket.mouth[0] + pocket.mouth[1]) * 0.5;
        for (index, (angle, speed, run)) in [
            (3.72, 1.2, 0.21),
            (3.72, 6.5, 0.32),
            (3.72, 11., 0.52),
            (8., 5.2, 0.36),
            (15., 4.5, 0.43),
            (20., 3., 0.35),
            (30., 4.5, 0.84),
            (40., 6.5, 0.36),
            (55., 3.6, 0.58),
            (65., 12., 0.28),
        ]
        .into_iter()
        .enumerate()
        {
            for side in [-1., 1.] {
                let at = origin - normal * run + tangent * (mouth * side);
                let setup = alone(at);
                let mut shot = jump(speed, angle);
                shot.direction = normal;
                shot.tip.side = side * 0.3;
                shot.tip.height = if index % 2 == 0 { 0.4 } else { -0.4 };
                let mut app = start(setup.clone(), shot);
                let mut before = f64::INFINITY;
                cases += 1;
                for n in 1..=7200 {
                    let sim = tick(&mut app);
                    let cue = &sim.balls["cue"];
                    let energy = sim.mechanical_energy_j(&setup.table);
                    let label = || {
                        format!(
                            "{} {angle}deg {speed}m/s side {side} at tick {n}",
                            pocket.id
                        )
                    };
                    assert!(
                        energy.is_finite() && cue.height.is_finite() && cue.speed().is_finite(),
                        "{}",
                        label()
                    );
                    assert!(
                        sim.impacts.iter().all(|e| e.time_in_tick >= 0.
                            && e.time_in_tick <= 1. / HZ as f32 + 1e-6
                            && e.impulse_ns.is_finite()
                            && e.impulse_ns >= 0.
                            && e.position.is_finite()
                            && e.incoming.is_finite()
                            && e.outgoing.is_finite()),
                        "{}",
                        label()
                    );
                    if !cue.removed() {
                        worst = worst.max(energy - before);
                        if energy > before + 0.0001 {
                            failures.push(format!("{} energy {before:.7} -> {energy:.7}", label()));
                            break;
                        }
                        if geometry.on_slate(cue.position) && cue.height < -0.0001 {
                            failures.push(format!("{} below slate {} m", label(), cue.height));
                            break;
                        }
                    }
                    if !sim.moving {
                        assert!(
                            cue.removed() || (cue.support == Support::Cloth && cue.height == 0.)
                        );
                        break;
                    }
                    if n == 7200 {
                        failures.push(format!("{} did not settle {cue:?}", label()));
                    }
                    before = energy;
                }
            }
        }
    }
    println!("{cases} mouth sweeps, largest positive change {worst:.8} J");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

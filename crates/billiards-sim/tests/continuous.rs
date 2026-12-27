//! Whole-plugin regressions for event ordering and coupled contact at a cushion.
use bevy::prelude::*;
use billiards_domain::{Catalog, CueTipOffset, FactKind, Point, Setup, ShotCommand, ShotFact};
use billiards_sim::{HZ, Impact, ImpactKind, SimControl, SimState, SimulationPlugin, Support};
use std::path::Path;

fn equipment() -> Setup {
    Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
        .unwrap()
        .setup(0)
        .unwrap()
}

fn level(speed: f32) -> ShotCommand {
    ShotCommand {
        elevation_rad: 0.,
        ..ShotCommand::centered(Point::new(1., 0.), speed)
    }
}

struct Shot {
    app: App,
    hits: Vec<Impact>,
    facts: Vec<ShotFact>,
    previous_energy: f64,
    setup: Setup,
}

impl Shot {
    fn new(mut setup: Setup, points: &[(f32, f32)], command: ShotCommand) -> Self {
        setup.practice.balls.truncate(points.len());
        for (b, &(x, z)) in setup.practice.balls.iter_mut().zip(points) {
            b.position = Point::new(x, z);
        }
        setup.practice.validate(&setup.table).unwrap();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SimulationPlugin));
        app.finish();
        app.cleanup();
        app.update();
        let world = app.world_mut();
        world.resource_mut::<SimControl>().reset(setup.clone());
        world.run_schedule(FixedUpdate);
        world.resource_mut::<SimControl>().strike(command);
        let v = billiards_sim::launch_velocity(command, setup.table.ball_radius_m, &setup.cloth)
            .unwrap();
        let previous_energy = setup.table.ball_mass_kg as f64
            * (0.5 * v.linear.length_squared() as f64
                + 0.2
                    * (setup.table.ball_radius_m as f64).powi(2)
                    * v.angular.length_squared() as f64);
        Self {
            app,
            hits: Vec::new(),
            facts: Vec::new(),
            previous_energy,
            setup,
        }
    }

    fn state(&self) -> &SimState {
        self.app.world().resource()
    }

    fn advance(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.app.world_mut().run_schedule(FixedUpdate);
            let sim = self.app.world().resource::<SimState>();
            let now = sim.mechanical_energy_j(&self.setup.table);
            assert!(
                now.is_finite() && now <= self.previous_energy * 1.0002 + 1e-8,
                "energy {} -> {now} at {}, {:?}",
                self.previous_energy,
                sim.tick(),
                sim.impacts
            );
            self.previous_energy = now;
            for b in sim.balls.values() {
                assert!(!b.removed() && b.height >= -1e-7, "{b:?}");
            }
            Impact::append_ordered(&mut self.hits, &sim.impacts);
            self.facts.extend_from_slice(&sim.facts);
            if !sim.moving {
                break;
            }
        }
    }
}

#[test]
fn a_chain_parallel_to_a_long_rail_matches_open_cloth() {
    let setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    for gap in [0., 0.001] {
        let run = |z| {
            let mut shot = Shot::new(
                setup.clone(),
                &[(0.4 - d - 0.001, z), (0.4, z), (0.4 + d + gap, z)],
                level(2.),
            );
            shot.advance(24);
            assert!(
                matches!(shot.hits.as_slice(), [a, b]
                    if matches!(a.kind, ImpactKind::Ball(_))
                        && matches!(b.kind, ImpactKind::Ball(_))
                        && a.time_secs() < b.time_secs()),
                "{:?}",
                shot.hits
            );
            shot.state().balls["10"].velocity.x
        };
        let (center, near) = (run(0.), run(0.6));
        assert!(
            near > 1.5 && (center - near).abs() < 0.005,
            "gap {gap} {center} {near}"
        );
    }
}

#[test]
fn rubber_returns_the_ball_and_a_real_double_kiss_has_two_complete_impacts() {
    let setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    let rail = (setup.table.length_m - d) * 0.5;
    for mm in [0., 0.001, 0.1, 1., 3., 6., 10.] {
        let x = rail - mm * 0.001;
        let mut shot = Shot::new(setup.clone(), &[(x - d - 0.001, 0.), (x, 0.)], level(2.));
        for _ in 0..24 {
            shot.advance(1);
            let z = shot.state().balls["1"].position.x;
            // The nose can compress elastically, but cannot be crossed.
            assert!(z < rail + 0.004, "{mm} mm: {z}");
        }
        let [a, b, c] = shot.hits.as_slice() else {
            panic!("{mm} mm: {:?}", shot.hits)
        };
        assert_eq!(a.kind, ImpactKind::Ball("1".into()));
        assert_eq!(b.kind, ImpactKind::Cushion);
        assert_eq!(c.kind, a.kind);
        assert!(a.time_secs() < b.time_secs() && b.time_secs() < c.time_secs());
        assert!(a.impulse_ns > 0.30 && b.impulse_ns > 0.48 && c.impulse_ns > 0.17);
        assert!(a.incoming.x > 1.98 && b.outgoing.x < 0. && c.outgoing.x < -1.);
        assert_eq!(shot.facts.len(), 3);
        assert!(matches!(shot.facts[0].kind, FactKind::BallContact { .. }));
        assert!(matches!(shot.facts[1].kind, FactKind::RailContact { .. }));
        assert!(matches!(shot.facts[2].kind, FactKind::BallContact { .. }));
        assert!(shot.state().balls["1"].position.x < rail + 1e-6);
    }
}

#[test]
fn a_fast_double_kiss_preserves_both_episodes_within_one_tick() {
    let mut setup = equipment();
    // Stiffer rubber forces both ball hits inside a single 240 Hz tick to
    // exercise sub-tick double-kiss rescheduling.
    setup.cloth.material.rubber_modulus_mpa = 7.;
    let d = setup.table.ball_radius_m * 2.;
    let x = 0.5 * (setup.table.length_m - d);
    let mut shot = Shot::new(setup, &[(x - d - 0.001, 0.), (x, 0.)], level(11.));
    shot.advance(2);
    let [first, bank, second] = shot.hits.as_slice() else {
        panic!("{:?}", shot.hits);
    };
    assert_eq!(first.kind, ImpactKind::Ball("1".into()));
    assert_eq!(bank.kind, ImpactKind::Cushion);
    assert_eq!(first.kind, second.kind);
    assert!(first.time_secs() < bank.time_secs() && bank.time_secs() < second.time_secs());
    assert_eq!(second.tick, 1);
    assert!(first.impulse_ns > 1.5 && second.impulse_ns > 0.5);
    assert_eq!(
        shot.facts.len(),
        2,
        "rules still count each pair once per tick"
    );
}

#[test]
fn a_frozen_stack_pressed_against_the_rail_releases_all_balls() {
    let setup = equipment();
    let d = setup.table.ball_radius_m * 2.;
    let x = 0.5 * (setup.table.length_m - d);
    for n in [3, 5] {
        let points: Vec<_> = (0..n).rev().map(|i| (x - d * i as f32, 0.)).collect();
        for u in [0.0005, 0.03, 2., 6.5, 11., 12.] {
            let mut shot = Shot::new(setup.clone(), &points, level(u));
            shot.advance(24);
            assert_eq!(
                shot.state().elastic_energy_j(),
                0.,
                "{n} balls, {u}, {:?}, {:?}",
                shot.state().balls,
                shot.hits
            );
            let mut last = x + d;
            for spec in shot.setup.practice.balls.iter().rev() {
                let ball = &shot.state().balls[&spec.id];
                assert!(
                    last - ball.position.x >= d - 1e-6,
                    "{n} balls, {u}, {ball:?}"
                );
                last = ball.position.x;
            }
            if u >= 0.03 {
                assert!(
                    shot.state().balls["cue"].velocity.x < 0. || !shot.state().moving,
                    "{n} balls at {u} m/s, {:?}",
                    shot.hits
                );
                assert!(shot.hits.iter().any(|h| h.kind == ImpactKind::Cushion));
            }
        }
    }
}

#[test]
fn layout_rounding_does_not_supply_a_free_push_to_touching_balls() {
    let setup = equipment();
    let d = setup.table.ball_radius_m * 2.;
    let speed = 0.005;
    let [ideal, rounded] = [0., 0.9e-6].map(|overlap| {
        let mut shot = Shot::new(setup.clone(), &[(-d + overlap, 0.), (0., 0.)], level(speed));
        shot.advance(20);
        assert_eq!(shot.hits.len(), 1);
        shot.hits[0].clone()
    });
    println!("Slow contact: {ideal:?} vs {rounded:?}");
    assert!((ideal.impulse_ns - rounded.impulse_ns).abs() < 1e-8);
    assert!(ideal.outgoing.distance(rounded.outgoing) < 1e-7);
}

#[test]
fn no_fictitious_rebound_on_the_pressed_side_of_a_level_impact() {
    let setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    for height in [-0.4, 0.4] {
        let shot = ShotCommand {
            tip: CueTipOffset { side: 0., height },
            ..level(3.)
        };
        let mut run = Shot::new(setup.clone(), &[(-d - 0.001, 0.), (0., 0.)], shot);
        run.advance(1);
        let down = if height > 0. { "1" } else { "cue" };
        let b = &run.state().balls[down];
        assert_eq!(b.support, Support::Cloth, "{b:?}");
        assert_eq!(b.vertical_speed, 0.);
        run.advance(12);
        assert!(
            run.hits
                .iter()
                .all(|h| h.ball != down || !matches!(h.kind, ImpactKind::Bed | ImpactKind::Lift)),
            "{:?}",
            run.hits
        );
    }
}

#[test]
fn a_bystander_does_not_change_cut_angle_or_travel() {
    let setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    let c = 30_f32.to_radians().cos();
    let points = [(-c * d - 0.0005, -d * 0.5), (0., 0.), (-0.032, 0.064 * c)];
    let [pair, trio] = [2, 3].map(|n| {
        let mut shot = Shot::new(setup.clone(), &points[..n], level(2.));
        shot.advance(1);
        let v = shot.state().balls["1"].velocity;
        shot.advance(119);
        assert!(matches!(shot.hits.as_slice(), [h] if matches!(h.kind, ImpactKind::Ball(_))));
        (
            v.z.atan2(v.x).to_degrees(),
            shot.state().balls["1"].position,
        )
    });
    assert!((pair.0 - trio.0).abs() < 0.05 && (pair.1 - trio.1).length() < 0.0005);
}

#[test]
fn compression_crossing_a_tick_keeps_the_entire_impulse() {
    let mut setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    setup.cloth.slide_friction = 1e-8;
    let u = 2.2;
    let [early, late] = [0.0004, 1. / HZ as f32 - 20e-6].map(|time| {
        let mut shot = Shot::new(
            setup.clone(),
            &[(-d - u * time, 0.6), (0., 0.6), (d, 0.6)],
            level(u),
        );
        shot.advance(1);
        assert!(!shot.facts.is_empty());
        if time > 0.004 {
            assert!(
                shot.hits.is_empty(),
                "a partially compressed impact escaped"
            );
        }
        shot.advance(2);
        let [a, b] = shot.hits.as_slice() else {
            panic!("{:?}", shot.hits)
        };
        assert!(matches!(a.kind, ImpactKind::Ball(_)) && matches!(b.kind, ImpactKind::Ball(_)));
        assert_eq!(a.tick, 1);
        assert!((a.time_in_tick - time).abs() < 2e-6);
        assert!(a.impulse_ns > 0.32 && b.impulse_ns > 0.30);
        assert_eq!(shot.facts.len(), 2);
        (
            a.impulse_ns,
            a.outgoing.x,
            shot.state().balls["10"].velocity.x,
        )
    });
    assert!(
        (early.0 - late.0).abs() < 0.00005
            && (early.1 - late.1).abs() < 0.001
            && (early.2 - late.2).abs() < 0.001,
        "{early:?} {late:?}"
    );
}

#[test]
fn slow_frozen_push_and_a_three_ball_squeeze_settle_without_chatter() {
    let setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    let rail = 0.5 * (setup.table.length_m - d);
    for speed in [0.03, 0.1, 0.2, 1.5] {
        for last in [0., rail] {
            let mut shot = Shot::new(
                setup.clone(),
                &[(last - 2. * d, 0.), (last - d, 0.), (last, 0.)],
                level(speed),
            );
            for _ in 0..4000 {
                shot.advance(1);
                let sim = shot.state();
                let [a, b, c] = ["cue", "1", "10"].map(|id| sim.balls[id].position.x);
                let tolerance = if sim.moving { 0.0004 } else { 2e-6 };
                assert!(
                    b - a >= d - tolerance && c - b >= d - tolerance && c <= rail + 0.004,
                    "{speed} {:?} {a} {b} {c}",
                    sim.tick()
                );
                if !sim.moving {
                    break;
                }
            }
            assert!(!shot.state().moving);
            assert!(
                (2..=18).contains(&shot.hits.len()),
                "{} {last} hits {:?}",
                speed,
                shot.hits
            );
            assert!(
                shot.hits
                    .iter()
                    .any(|h| h.kind == ImpactKind::Ball("10".into()))
            );
            if last == rail {
                assert!(shot.hits.iter().any(|h| h.kind == ImpactKind::Cushion));
                assert!(shot.state().balls["cue"].position.x < last - 2. * d);
            }
        }
    }
}

#[test]
fn sub_millimetre_per_second_contacts_can_come_to_rest() {
    let setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    let rail = 0.5 * (setup.table.length_m - d);
    // A ball almost at the end of its roll can touch a neighbour or a
    // cushion without ever developing a visible rebound.
    for speed in [0.003, 0.001, 0.0003, 0.0001, 0.00003] {
        for points in [&[(-d, 0.), (0., 0.)][..], &[(rail, 0.)][..]] {
            let mut shot = Shot::new(setup.clone(), points, level(speed));
            shot.advance(40);
            assert!(
                !shot.state().moving,
                "{points:?} {speed} m/s still moving, energy {} J, stored {} J, hits {:?}",
                shot.previous_energy,
                shot.state().elastic_energy_j(),
                shot.hits
            );
            assert_eq!(shot.state().elastic_energy_j(), 0.);
            assert!(shot.hits.len() <= 1);
        }
    }
}

#[test]
fn rapier_queries_follow_the_published_positions_without_a_second_response() {
    use bevy_rapier3d::prelude::{QueryFilter, ReadRapierContext};
    let mut shot = Shot::new(equipment(), &[(-0.2, 0.), (0., 0.)], level(12.));
    let r = shot.setup.table.ball_radius_m;
    shot.app.add_systems(
        FixedUpdate,
        (move |state: Res<SimState>, context: ReadRapierContext| {
            let physics = context.single().unwrap();
            for b in state.balls.values() {
                let origin = Vec3::new(b.position.x, 1., b.position.z);
                let (_, dist) = physics
                    .cast_ray(origin, Vec3::NEG_Y, 1., false, QueryFilter::only_dynamic())
                    .unwrap();
                assert!(
                    (1. - dist - 2. * r - b.height).abs() < 1e-5,
                    "{dist} at {b:?}"
                );
            }
        })
        .in_set(billiards_sim::SimSet::Snapshot),
    );
    shot.advance(10);
    assert_eq!(shot.hits.len(), 1);
}

#[test]
fn near_rail_impact_sweep_is_passive_across_speeds_spins_and_angles() {
    let setup = equipment();
    let d = 2. * setup.table.ball_radius_m;
    let rail = 0.5 * (setup.table.length_m - d);
    let mut largest_compression = 0_f32;
    for speed in [0.2, 1., 4.5, 8.5, 12.] {
        for gap in [0., 0.00001, 0.001, 0.006] {
            for angle in [0_f32, 30., 75.] {
                let (s, c) = angle.to_radians().sin_cos();
                for height in [-0.35, 0., 0.35] {
                    let object = rail - gap;
                    let mut shot = Shot::new(
                        setup.clone(),
                        &[(object - d * c - 0.0001, -d * s), (object, 0.)],
                        ShotCommand {
                            tip: CueTipOffset { side: 0., height },
                            ..level(speed)
                        },
                    );
                    for tick in 0..48 {
                        // A grazing cue can reach the rail long after its target.
                        if tick >= 28 && shot.state().elastic_energy_j() == 0. {
                            break;
                        }
                        shot.advance(1);
                        for b in shot.state().balls.values() {
                            largest_compression = largest_compression.max(b.position.x - rail);
                        }
                    }
                    assert_eq!(
                        shot.state().elastic_energy_j(),
                        0.,
                        "{speed} {gap} {angle} {height}"
                    );
                    assert!(
                        shot.hits
                            .iter()
                            .any(|h| h.kind == ImpactKind::Ball("1".into()))
                    );
                    assert!(
                        shot.hits
                            .windows(2)
                            .all(|h| h[0].time_secs() <= h[1].time_secs())
                    );
                    assert!(
                        shot.state()
                            .balls
                            .values()
                            .all(|b| b.position.x <= rail + 1e-5),
                        "{speed} {gap} {angle} {height} {:?} {:?}",
                        shot.state().balls,
                        shot.hits
                    );
                }
            }
        }
    }
    println!(
        "180 shots, maximum rubber compression sampled {:.3} mm",
        largest_compression * 1000.
    );
    assert!(largest_compression < 0.5 * d);
}

#[test]
fn renumbering_the_same_rack_does_not_change_any_trajectory() {
    let setup = equipment();
    let points: Vec<_> = setup
        .practice
        .balls
        .iter()
        .map(|b| (b.position.x, b.position.z))
        .collect();
    let mut other = setup.clone();
    let count = points.len();
    for i in 1..count {
        other.practice.balls[i].id = setup.practice.balls[count - i].id.clone();
    }
    let mut a = Shot::new(setup, &points, level(11.));
    let mut b = Shot::new(other, &points, level(11.));
    for tick in 1..=60 {
        a.advance(1);
        b.advance(1);
        for (one, two) in a.setup.practice.balls.iter().zip(&b.setup.practice.balls) {
            let first = &a.state().balls[&one.id];
            let second = &b.state().balls[&two.id];
            assert_eq!(first.position, second.position, "tick {tick}, {}", one.id);
            assert_eq!(first.velocity, second.velocity, "tick {tick}, {}", one.id);
        }
    }
    assert!(a.hits.len() >= 15);
}

#[test]
fn frozen_angled_chain_does_not_lock_static_friction_peak() {
    // A fast cue ball hits ball 1, which is frozen to ball 10 at 30 degrees.
    // At first touch of (1, 10) slip is near zero; dynamic peak_slip must
    // release mu from the 0.118 static peak as the shockwave accelerates ball 1.
    let mut setup = equipment();
    setup.cloth.slide_friction = 1e-8;
    setup.cloth.roll_friction = 1e-8;
    setup.cloth.spin_decel_rad_s2 = 1e-8;
    let d = 2. * setup.table.ball_radius_m;
    let angle = 30_f32.to_radians();
    let dir = Point::new(angle.cos(), angle.sin());
    let mut frozen = Shot::new(
        setup.clone(),
        &[(-d - 0.0005, 0.), (0., 0.), (d * dir.x, d * dir.z)],
        level(8.),
    );
    frozen.advance(4);
    let v = frozen.state().balls["10"].velocity;
    let throw = 30. - v.z.atan2(v.x).to_degrees();
    // Static mu=0.118 would produce ~6.7 deg of throw; dynamic high-speed
    // friction (floor 0.025) keeps throw near ~1.5-2.5 deg.
    assert!(
        (0.5..3.5).contains(&throw),
        "frozen angled throw {throw:.3} deg, v={v:?}"
    );
}

use std::path::Path;

use bevy::prelude::*;
use bevy_rapier3d::prelude::{RigidBody, Velocity};
use billiards_domain::{
    BallFriction, BallRole, Catalog, CueTipOffset, FactKind, Point, Setup, ShotCommand,
};
use billiards_sim::{BallState, HZ, Impact, ImpactKind, SimControl, SimState, SimulationPlugin};

fn equipment() -> Setup {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron");
    let mut setup = Catalog::load(&path).unwrap().setup(0).unwrap();
    // Individual impact tests use only the cue ball and one target.
    setup.practice.balls.truncate(2);
    setup
}

struct Table {
    app: App,
    cue: String,
    object: String,
}

impl Table {
    // Planar reference shots specify the incoming horizontal speed directly.
    // Game-angle and airborne shots have their own 3D regression suite.
    fn level(setup: Setup, cue: Point, object: Point, direction: Point, speed: f32) -> Self {
        Self::play(
            setup,
            cue,
            object,
            ShotCommand {
                elevation_rad: 0.,
                ..ShotCommand::centered(direction, speed)
            },
        )
    }

    fn play(mut setup: Setup, cue: Point, object: Point, shot: ShotCommand) -> Self {
        let mut cue_id = None;
        let mut object_id = None;
        for ball in &mut setup.practice.balls {
            let (pos, id) = match ball.role {
                BallRole::Cue => (cue, &mut cue_id),
                BallRole::Object => (object, &mut object_id),
            };
            ball.position = pos;
            *id = Some(ball.id.clone());
        }
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SimulationPlugin));
        app.finish();
        app.cleanup();
        app.update();
        app.world_mut().resource_mut::<SimControl>().reset(setup);
        app.world_mut().run_schedule(FixedUpdate);
        app.world_mut().resource_mut::<SimControl>().strike(shot);
        Self {
            app,
            cue: cue_id.unwrap(),
            object: object_id.unwrap(),
        }
    }

    fn tick(&mut self) {
        self.app.world_mut().run_schedule(FixedUpdate);
        let facts = &self.state().facts;
        for (index, fact) in facts.iter().enumerate() {
            assert!(
                !facts[..index].contains(fact),
                "duplicate tick fact: {fact:?}"
            );
        }
    }

    // Seed a known state immediately before the contact substeps, independent of
    // cloth drag during the approach. The queued shot identifies the moving cue.
    fn impact_tick(&mut self, cue: Velocity, object_spin: Vec3) {
        self.app.add_systems(
            FixedUpdate,
            (move |mut balls: Query<&mut Velocity>| {
                for mut ball in &mut balls {
                    if ball.linear != Vec3::ZERO {
                        *ball = cue;
                    } else {
                        ball.angular = object_spin;
                    }
                }
            })
            .run_if(run_once)
            .in_set(billiards_sim::SimSet::BeforeContact),
        );
        self.tick();
    }

    // Facts mark onset. A compliant rubber nose may unload several
    // snapshots later, so use the completed impact for exit measurements.
    fn release(&mut self, kind: ImpactKind) -> Impact {
        for _ in 0..8 {
            if let Some(hit) = self.state().impacts.iter().find(|h| h.kind == kind) {
                return hit.clone();
            }
            self.tick();
        }
        panic!("missing release of {kind:?}");
    }

    fn state(&self) -> &SimState {
        self.app.world().resource()
    }

    fn live_bodies(&mut self) -> usize {
        let world = self.app.world_mut();
        world
            .query::<&RigidBody>()
            .iter(world)
            .filter(|b| **b == RigidBody::Dynamic)
            .count()
    }
}

// Isolate the contact response from the real sliding tails on both sides.
// Pressure-induced friction is independent of gravity-loaded traction.
fn isolated() -> Setup {
    let mut setup = equipment();
    setup.cloth.slide_friction = 1e-8;
    setup.cloth.roll_friction = 1e-8;
    setup.cloth.spin_decel_rad_s2 = 1e-8;
    setup
}

const AWAY: Point = Point::new(-0.8, -0.42);
const EAST: Point = Point::new(1.0, 0.0);

#[test]
fn a_ball_can_rebound_into_another_ball_in_the_same_tick() {
    let mut setup = equipment();
    // With the standard rubber this rebound spans two ticks. A stiffer
    // rubber exercises the sub-tick rescheduling path at the same speed.
    setup.cloth.material.rubber_modulus_mpa = 28.;
    let rail = 0.5 * setup.table.length_m - setup.table.ball_radius_m;
    let diameter = 2. * setup.table.ball_radius_m;
    let mut table = Table::level(
        setup.clone(),
        Point::new(rail - 0.0005, 0.),
        Point::new(rail - 0.045, 0.0372),
        EAST,
        2.,
    );
    table.tick();
    let hits: Vec<_> = table
        .state()
        .impacts
        .iter()
        .filter(|hit| matches!(hit.kind, ImpactKind::Cushion | ImpactKind::Ball(_)))
        .collect();
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert_eq!(hits[0].kind, ImpactKind::Cushion);
    assert_eq!(hits[1].kind, ImpactKind::Ball(table.object.clone()));
    assert!(hits[0].time_in_tick < hits[1].time_in_tick);
    assert!(hits[1].incoming.x < 0.);
    for _ in 0..12 {
        let state = table.state();
        let target = &state.balls[&table.object];
        assert!(target.velocity.z > 0.);
        assert!((target.position - state.balls[&table.cue].position).length() >= diameter - 1e-6);
        assert!(state.mechanical_energy_j(&setup.table) <= 2. * setup.table.ball_mass_kg as f64);
        table.tick();
    }
}

#[test]
fn a_loose_back_row_break_stays_stable_through_banks_and_recrossings() {
    // Regression from a loose back two rows. Missing the bank's second hit
    // left two centres overlapping when a third ball reached them.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron");
    let mut setup = Catalog::load(path).unwrap().setup(0).unwrap();
    let back = [323., 18., 13., 319., 338., 336., 32., 332., 330.];
    for (ball, um) in setup.practice.balls[7..].iter_mut().zip(back) {
        ball.position.x = ((ball.position.x * 1e6).round() + um) / 1e6;
    }
    setup.practice.validate(&setup.table).unwrap();
    let table = setup.table.clone();
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    let world = app.world_mut();
    world.resource_mut::<SimControl>().reset(setup);
    world.run_schedule(FixedUpdate);
    world
        .resource_mut::<SimControl>()
        .strike(ShotCommand::centered(EAST, 11.));
    let mut banks = 0;
    let mut collisions = 0;
    for _ in 0..6000 {
        world.run_schedule(FixedUpdate);
        let sim = world.resource::<SimState>();
        for hit in &sim.impacts {
            banks += usize::from(hit.kind == ImpactKind::Cushion);
            collisions += usize::from(matches!(&hit.kind, ImpactKind::Ball(_)));
        }
        // During a pulse the balls may compress. A trapped pair may not
        // remain intersecting after unloading.
        for (i, ball) in sim.balls.values().enumerate().filter(|(_, b)| !b.removed()) {
            for b in sim.balls.values().skip(i + 1).filter(|b| !b.removed()) {
                let gap = (ball.position - b.position)
                    .length()
                    .hypot(ball.height - b.height)
                    - table.ball_radius_m * 2.;
                assert!(
                    gap >= if sim.moving { -0.0012 } else { -1e-6 },
                    "overlap {gap} at {}",
                    sim.tick()
                );
            }
        }
        assert!(
            sim.mechanical_energy_j(&table) < 0.501 * table.ball_mass_kg as f64 * 11_f64.powi(2),
            "energy gain at tick {}",
            sim.tick()
        );
        if !sim.moving {
            assert!(banks >= 2 && collisions >= 15);
            return;
        }
    }
    panic!("break did not settle");
}

#[test]
fn restoring_a_layout_keeps_parked_balls_and_pending_placements() {
    assert!(SimState::default().resting_layout().is_none());
    let setup = equipment();
    let mut table = Table::level(
        setup.clone(),
        Point::new(0., 0.35),
        Point::new(0., 0.50),
        Point::new(0., 1.),
        1.5,
    );
    for _ in 0..1200 {
        table.tick();
        if !table.state().moving {
            break;
        }
        assert!(table.state().resting_layout().is_none());
    }
    let parked = table.state().returns[0].pose;
    assert_eq!(table.state().returns[0].id, table.object);
    assert!(table.state().returns[0].parked());
    let world = table.app.world_mut();
    let mut sim = world.resource_mut::<SimState>();
    assert!(sim.place_ball(&table.cue, AWAY));
    let cue = sim.poses(&table.cue).unwrap()[1];
    assert_ne!(cue.rotation, Quat::IDENTITY);
    let layout = sim.resting_layout().unwrap();
    assert!(sim.place_ball(&table.object, Point::default()));
    assert!(sim.returns.is_empty());
    table.tick();

    let mut control = table.app.world_mut().resource_mut::<SimControl>();
    control.strike(ShotCommand::centered(EAST, 1.));
    assert!(control.restore(setup.clone(), layout.clone()));
    table.tick();
    let sim = table.state();
    assert_eq!(sim.tick(), 0);
    assert!(!sim.moving && !sim.returning());
    assert!(sim.facts.is_empty() && sim.impacts.is_empty());
    assert_eq!(sim.mechanical_energy_j(&setup.table), 0.);
    assert_eq!(sim.poses(&table.cue), Some([cue; 2]));
    assert_eq!(sim.poses(&table.object), Some([parked; 2]));
    assert!(sim.balls[&table.object].pocketed);
    assert_eq!(table.live_bodies(), 1);
    table
        .app
        .world_mut()
        .resource_mut::<SimControl>()
        .strike(ShotCommand::centered(EAST, 1.));
    table.tick();
    assert_eq!(table.state().poses(&table.cue).unwrap()[0], cue);
    assert!(table.state().moving);
    assert_eq!(table.state().poses(&table.object), Some([parked; 2]));

    // A new rack supersedes an unconsumed restore, even on the same table.
    let mut control = table.app.world_mut().resource_mut::<SimControl>();
    assert!(control.restore(setup.clone(), layout.clone()));
    control.reset(setup.clone());
    let mut other = setup.clone();
    other.practice.balls.pop();
    assert!(!control.restore(other, layout.clone()));
    other = setup.clone();
    other.table.width_m += 0.1;
    assert!(!control.restore(other, layout.clone()));
    other = setup;
    for ball in &mut other.practice.balls {
        ball.role = if ball.role == BallRole::Cue {
            BallRole::Object
        } else {
            BallRole::Cue
        };
    }
    assert!(!control.restore(other, layout));
    table.tick();
    assert!(table.state().returns.is_empty());
    assert!(!table.state().balls[&table.object].removed());
}

#[test]
fn restoring_an_off_table_ball_preserves_its_absence() {
    let setup = equipment();
    let shot = ShotCommand {
        elevation_rad: 30_f32.to_radians(),
        ..ShotCommand::centered(Point::new(0., 1.), 4.5)
    };
    let at = Point::new(0.4, 0.5 * setup.table.width_m - 0.30);
    let mut table = Table::play(setup.clone(), AWAY, at, shot);
    // Transfer the jump velocity to the object ball just before the sweep.
    let jump =
        billiards_sim::launch_velocity(shot, setup.table.ball_radius_m, &setup.cloth).unwrap();
    table.app.add_systems(
        FixedUpdate,
        (move |mut balls: Query<&mut Velocity>| {
            for mut ball in &mut balls {
                *ball = if ball.linear == Vec3::ZERO {
                    jump
                } else {
                    Velocity::zero()
                };
            }
        })
        .run_if(run_once)
        .in_set(billiards_sim::SimSet::BeforeContact),
    );
    for _ in 0..200 {
        table.tick();
        if !table.state().moving {
            break;
        }
    }
    let layout = table.state().resting_layout().unwrap();
    assert!(table.state().balls[&table.object].out_of_bounds);
    let world = table.app.world_mut();
    assert!(
        world
            .resource_mut::<SimState>()
            .place_ball(&table.object, Point::default())
    );
    assert!(world.resource_mut::<SimControl>().restore(setup, layout));
    table.tick();
    assert!(table.state().balls[&table.object].out_of_bounds);
    assert!(table.state().poses(&table.object).is_none());
    assert!(table.state().returns.is_empty());
    assert_eq!(table.live_bodies(), 1);
}

#[test]
fn follow_and_draw_work_through_a_real_contact_and_long_draw_wears_off() {
    let travel = |height: f32, distance: f32| {
        let shot = ShotCommand {
            tip: CueTipOffset { side: 0., height },
            ..ShotCommand::centered(EAST, 2.)
        };
        let mut table = Table::play(
            equipment(),
            Point::new(-0.8, 0.),
            Point::new(distance - 0.8, 0.),
            shot,
        );
        for _ in 0..400 {
            table.tick();
            if table
                .state()
                .facts
                .iter()
                .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
            {
                let x = table.state().balls[&table.cue].position.x;
                for _ in 0..48 {
                    table.tick();
                }
                let cue = &table.state().balls[&table.cue];
                assert!(cue.position.z.abs() < 1e-5);
                return cue.position.x - x;
            }
        }
        panic!("no head-on impact");
    };
    let [draw, center, follow] = [-0.4, 0., 0.4].map(|height| travel(height, 0.18));
    let long = travel(-0.4, 1.4);
    println!(
        "Cue travel 0.20 s after impact: draw {draw:.4}, center {center:.4}, follow {follow:.4}, long draw {long:.4}"
    );
    assert!(draw < -0.02 && center > draw && center < follow && follow > 0.03);
    assert!(long > 0.01);
}

#[test]
fn long_draw_responds_cleanly_at_firm_stroke_speed_without_overdoing_soft_shots() {
    let settle_draw = |center_speed: f32, height: f32, distance: f32| {
        let setup = equipment();
        let tip = CueTipOffset { side: 0., height };
        let speed = center_speed * tip.speed_factor(setup.table.ball_mass_kg);
        let shot = ShotCommand {
            tip,
            ..ShotCommand::centered(EAST, speed)
        };
        let cue_start = Point::new(-1.10, 0.);
        let mut table = Table::play(
            setup,
            cue_start,
            Point::new(cue_start.x + distance, 0.),
            shot,
        );
        let mut hit_x = None;
        let mut min_x = f32::INFINITY;
        for _ in 0..2400 {
            table.tick();
            let cue_x = table.state().balls[&table.cue].position.x;
            if hit_x.is_none()
                && table
                    .state()
                    .facts
                    .iter()
                    .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
            {
                hit_x = Some(cue_x);
                min_x = cue_x;
            } else if hit_x.is_some() {
                min_x = min_x.min(cue_x);
            }
            if !table.state().moving {
                break;
            }
        }
        let hit_x = hit_x.expect("head-on contact");
        let final_dx = table.state().balls[&table.cue].position.x - hit_x;
        (min_x - hit_x, final_dx)
    };
    // 2.0x firm stroke (4.5 m/s center-equivalent) should draw back decisively
    // from 1.5 m and 1.8 m without raising the cue's center speed ceiling.
    let (firm_150, _) = settle_draw(4.5, -0.5, 1.5);
    let (firm_180, _) = settle_draw(4.5, -0.5, 1.8);
    // 1.5x medium stroke (2.4 m/s center-equivalent) draws cleanly at mid-table
    // (0.75 m), while wearing off by 1.6 m so soft strokes stay realistic.
    let (med_075, _) = settle_draw(2.4, -0.5, 0.75);
    let (_, med_160) = settle_draw(2.4, -0.5, 1.6);
    println!(
        "Long draw post-impact cue travel (m): firm@1.5m={firm_150:.3}, firm@1.8m={firm_180:.3}, med@0.75m={med_075:.3}, med@1.6m={med_160:.3}"
    );
    assert!(firm_150 < -1.00, "firm 1.5m draw too weak: {firm_150}");
    assert!(firm_180 < -1.00, "firm 1.8m draw too weak: {firm_180}");
    assert!(med_075 < -0.10, "medium 0.75m draw too weak: {med_075}");
    assert!(
        med_160 > 0.05,
        "medium 1.6m draw should wear off: {med_160}"
    );
}

#[test]
fn squirt_and_swerve_are_mirrored_and_faster_shots_bend_later() {
    let run = |speed: f32, side: f32| {
        let shot = ShotCommand {
            tip: CueTipOffset { side, height: 0. },
            ..ShotCommand::centered(EAST, speed)
        };
        let mut setup = equipment();
        setup.cloth.ball_friction = BallFriction::Frictionless;
        let mut table = Table::play(setup, Point::new(-0.5, 0.), AWAY, shot);
        let mut first_angle = 0.;
        for tick in 1..=260 {
            table.tick();
            let cue = &table.state().balls[&table.cue];
            let angle = cue.velocity.z.atan2(cue.velocity.x).to_degrees();
            if tick == 1 {
                first_angle = angle;
                assert!(angle * side < -0.85 && cue.angular_velocity[1] * side > 0.);
            }
            if cue.position.x >= 0. {
                assert!((angle - first_angle) * side > 0.05);
                return cue.position.z;
            }
        }
        panic!("cue did not travel 0.5 m");
    };
    let [slow, medium, fast] = [1., 2., 4.5].map(|speed| {
        let left = run(speed, -0.5);
        let right = run(speed, 0.5);
        assert!((left + right).abs() < 1e-5 && right < 0.);
        left
    });
    println!("Full side deflection at 0.5 m: {slow:.5}, {medium:.5}, {fast:.5} m");
    assert!(slow < 0.005 && (0.008..0.012).contains(&medium) && fast > 0.014);
}

#[test]
fn side_applied_by_the_tip_changes_the_cushion_exit_angle() {
    let [reverse, plain, running] = [-0.35, 0., 0.35].map(|side| {
        let shot = ShotCommand {
            tip: CueTipOffset { side, height: 0. },
            ..ShotCommand::centered(Point::new(0.6, -0.8), 2.)
        };
        let mut table = Table::play(equipment(), Point::new(0.3, -0.4), AWAY, shot);
        for _ in 0..60 {
            table.tick();
            if table
                .state()
                .facts
                .iter()
                .any(|f| matches!(f.kind, FactKind::RailContact { .. }))
            {
                let v = table.release(ImpactKind::Cushion).outgoing;
                return v.x.atan2(v.z).to_degrees();
            }
        }
        panic!("no rail impact");
    });
    println!("Reverse/center/running angles: {reverse:.2}, {plain:.2}, {running:.2}");
    assert!(reverse < plain - 3. && plain < running - 3.);
}

#[test]
fn sliding_center_hit_reaches_pure_rolling_at_the_analytical_time_and_speed() {
    let setup = equipment();
    let radius = setup.table.ball_radius_m;
    let expected_time = 2.0 / (7.0 * setup.cloth.slide_friction * 9.81);
    let mut table = Table::level(setup, Point::new(-0.5, 0.0), AWAY, EAST, 1.0);
    for step in 1..=60 {
        table.tick();
        let ball = &table.state().balls[&table.cue];
        let slip = ball.velocity.x + ball.angular_velocity[2] * radius;
        if slip.abs() < 1.0e-5 {
            let time = step as f32 / HZ as f32;
            assert!(
                (time - expected_time).abs() < expected_time * 0.05,
                "transition at {time}s vs {expected_time}s"
            );
            assert!((ball.velocity.x - 0.714).abs() < 0.714 * 0.05, "{ball:?}");
            return;
        }
    }
    panic!("cue ball did not transition to rolling");
}

#[test]
fn a_soft_center_hit_runs_the_full_sliding_and_rolling_distance() {
    let setup = equipment();
    let start = Point::new(-0.72, 0.);
    let v0 = billiards_sim::NAP_SETTLE_MPS;
    let gamma = billiards_sim::NAP_SETTLE_GAIN;
    let root_g = gamma.sqrt();
    for speed in [0.03_f32, 0.08, 0.25, 0.5, 0.7] {
        let mut table = Table::level(setup.clone(), start, AWAY, EAST, speed);
        let slide_time = 2. * speed as f64 / (7. * setup.cloth.slide_friction as f64 * 9.81);
        let roll_speed = 5. * speed as f64 / 7.;
        let a0 = setup.cloth.roll_friction as f64 * 9.81;
        let v_lo = roll_speed.min(v0);
        let u1 = 1. - v_lo / v0;
        let nap_time = (v0 / (a0 * root_g)) * (root_g.atan() - (root_g * u1).atan());
        let nap_dist = v0 * nap_time
            - (v0 * v0 / (2. * a0 * gamma)) * ((1. + gamma) / (1. + gamma * u1 * u1)).ln();
        let (hi_time, hi_dist) = if roll_speed > v0 {
            (
                (roll_speed - v0) / a0,
                (roll_speed * roll_speed - v0 * v0) / (2. * a0),
            )
        } else {
            (0., 0.)
        };
        let rolling_time = nap_time + hi_time;
        let distance = (0.5 * (speed as f64 + roll_speed) * slide_time + hi_dist + nap_dist) as f32;
        let stop_at = ((slide_time + rolling_time) * HZ) as f32;
        for _ in 0..=stop_at.ceil() as usize + 2 {
            table.tick();
            if !table.state().moving {
                break;
            }
        }
        let state = table.state();
        let ball = &state.balls[&table.cue];
        let measured = (ball.position - start).length();
        assert!(
            !state.moving && (state.tick() as f32 - stop_at).abs() <= 1.5,
            "{speed} m/s: tick {} vs {stop_at}",
            state.tick()
        );
        assert!(
            (measured - distance).abs() < 0.0002,
            "{speed} m/s: {measured} vs {distance}"
        );
    }
}

#[test]
fn rolling_half_ball_cut_leaves_near_the_natural_thirty_degree_angle() {
    let setup = equipment();
    let r = setup.table.ball_radius_m;
    let mut table = Table::level(setup, Point::new(-0.5, 0.), Point::new(0., r), EAST, 1.);
    for _ in 0..220 {
        table.tick();
        if table
            .state()
            .facts
            .iter()
            .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
        {
            // Allow both balls to pick up natural roll before measuring.
            for _ in 0..48 {
                table.tick();
            }
            let v = table.state().balls[&table.cue].velocity;
            let angle = (-v.z).atan2(v.x).to_degrees();
            assert!((26.0..=36.0).contains(&angle), "deflection {angle}");
            return;
        }
    }
    panic!("missed half-ball contact");
}

#[test]
fn a_frozen_chain_transmits_a_pulse_even_across_a_tick_boundary() {
    let mut setup = equipment();
    setup.cloth.ball_restitution = 1.;
    setup.cloth.ball_restitution_drop = 0.;
    setup.cloth.ball_friction = BallFriction::Frictionless;
    let diameter = setup.table.ball_radius_m * 2.;
    let speed = 8.;
    // Leave as little as 20 µs of the first tick for the compression wave.
    for time in [0.0002, 0.002, 1. / HZ as f32 - 0.00002] {
        let mut table = Table::level(setup.clone(), Point::default(), AWAY, EAST, speed);
        let mut chain = setup.clone();
        let cue = chain
            .practice
            .balls
            .iter_mut()
            .find(|b| b.id == table.cue)
            .unwrap();
        cue.position = Point::new(-diameter - speed * time, 0.);
        let target = chain
            .practice
            .balls
            .iter_mut()
            .find(|b| b.id == table.object)
            .unwrap();
        target.position = Point::default();
        let mut last = target.clone();
        last.id = "last".into();
        last.position = Point::new(diameter, 0.);
        chain.practice.balls.push(last);
        let mut control = table.app.world_mut().resource_mut::<SimControl>();
        control.reset(chain);
        control.strike(ShotCommand::centered(EAST, speed));
        table.impact_tick(Velocity::linear(Vec3::X * speed), Vec3::ZERO);
        let mut hits = table.state().facts.clone();
        table.tick();
        hits.extend_from_slice(&table.state().facts);
        let balls = &table.state().balls;
        let momentum = balls.values().map(|b| b.velocity.x).sum::<f32>();
        let kinetic = balls
            .values()
            .map(|b| b.velocity.dot(b.velocity))
            .sum::<f32>();
        assert!((momentum - speed).abs() < 0.03, "momentum {momentum}");
        assert!(
            (kinetic / (speed * speed) - 1.).abs() < 0.005,
            "kinetic {kinetic}"
        );
        assert!(balls["last"].velocity.x > 0.92 * speed);
        assert_eq!(hits.len(), 2, "one fact per compression, got {hits:?}");
        assert!(balls.values().all(|b| b.velocity.z.abs() < 1e-6));
    }
}

#[test]
fn head_on_collision_transfers_normal_velocity_to_equal_mass_target() {
    let mut table = Table::level(
        equipment(),
        Point::new(-0.10, 0.0),
        Point::new(0.0, 0.0),
        EAST,
        2.0,
    );
    let mut incoming = 2.0;
    for _ in 0..30 {
        table.tick();
        let state = table.state();
        if state
            .facts
            .iter()
            .any(|fact| matches!(fact.kind, FactKind::BallContact { .. }))
        {
            let given = state.balls[&table.object].velocity;
            let retained = state.balls[&table.cue].velocity;
            assert!(
                (given.x / incoming - 0.975).abs() < 0.05,
                "{given:?}, in {incoming}"
            );
            assert!((retained.x / incoming - 0.025).abs() < 0.05);
            assert!(given.z.abs() < 1.0e-4);
            return;
        }
        incoming = state.balls[&table.cue].velocity.x;
    }
    panic!("no head-on collision");
}

#[test]
fn frictionless_cut_impact_sends_target_along_contact_normal() {
    let mut setup = equipment();
    setup.cloth.ball_friction = BallFriction::Frictionless;
    // At first contact the center separation is exactly a diameter. The transverse
    // offset in diameters therefore equals the sine of the ideal object-ball angle.
    for (offset, speed) in [(0.5_f32, 1.8), (0.9, setup.cloth.max_speed_mps)] {
        let target = Point::new(0.0, 2.0 * setup.table.ball_radius_m * offset);
        let normal = Point::new((1.0 - offset.powi(2)).sqrt(), offset);
        let mut table = Table::level(setup.clone(), Point::new(-0.14, 0.0), target, EAST, speed);
        let mut observed = false;
        for _ in 0..50 {
            table.tick();
            let state = table.state();
            if state
                .facts
                .iter()
                .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
            {
                let v = state.balls[&table.object].velocity;
                let alignment = v.dot(normal) / v.length();
                assert!(
                    alignment > 0.998 && v.length() > 1.0,
                    "offset {offset}, velocity {v:?}, cosine {alignment}"
                );
                observed = true;
                break;
            }
        }
        assert!(observed, "no cut collision at offset {offset}");
    }
}

#[test]
fn fast_thin_cut_is_insensitive_to_where_contact_falls_in_a_substep() {
    let mut setup = isolated();
    setup.cloth.ball_friction = BallFriction::Frictionless;
    for speed in [5.0, setup.cloth.max_speed_mps] {
        check_thin_cuts(&setup, speed);
    }
}

fn check_thin_cuts(setup: &Setup, speed: f32) {
    let diameter = 2.0 * setup.table.ball_radius_m;
    let mut worst = 0.0_f32;
    for offset in [0.5_f32, 0.9, 0.975] {
        let normal = Point::new((1.0 - offset * offset).sqrt(), offset);
        // During compression the line of centres rotates. Compare
        // phases at fixed geometry, also bounding that physical rotation.
        let mut reference = None;
        for phase in 0..=7 {
            let gap = phase as f32 * 0.00036 * (speed / 5.);
            let start = normal * -diameter - EAST * gap;
            let mut table = Table::level(setup.clone(), start, Point::default(), EAST, speed);
            table.impact_tick(Velocity::linear(Vec3::X * speed), Vec3::ZERO);
            let v = table.state().balls[&table.object].velocity;
            assert!(v.length() > 0.9);
            let angle = v.z.atan2(v.x);
            assert!((angle - offset.asin()).abs().to_degrees() < 1.5);
            let error = (angle - *reference.get_or_insert(angle)).to_degrees().abs();
            worst = worst.max(error);
        }
    }
    println!("Worst object-ball angle change between phases: {worst:.4} degrees");
    assert!(worst < 0.08);
}

#[test]
fn fast_spinning_cuts_keep_the_same_normal_transfer_across_contact_phases() {
    let setup = isolated();
    let r = setup.table.ball_radius_m;
    let mut worst = 0.0_f32;
    let mut position_error = 0.0_f32;
    for offset in [0.5_f32, 0.9, 0.975] {
        let normal = Point::new((1.0 - offset * offset).sqrt(), offset);
        // A finite compression has a measurable duration. Align the
        // free outgoing paths at the same time since first touch.
        for spin in [-180., 180.] {
            let mut reference = None;
            for phase in 0..=7 {
                let gap = phase as f32 * 0.00036;
                let start = normal * (-2. * r) - EAST * gap;
                let mut table = Table::level(setup.clone(), start, Point::default(), EAST, 5.);
                table.impact_tick(
                    Velocity {
                        linear: Vec3::X * 5.,
                        angular: Vec3::Y * spin,
                    },
                    Vec3::ZERO,
                );
                let object = &table.state().balls[&table.object];
                let given = object.velocity.dot(normal);
                assert!(given > 0.84 * 5. * normal.x);
                let aligned = object.position + object.velocity * (gap / 5.);
                let (expected, p) = *reference.get_or_insert((given, aligned));
                worst = worst.max((given - expected).abs());
                position_error = position_error.max((aligned - p).length());
            }
        }
    }
    println!("Worst error in normal transfer on a fast spinning cut: {worst:.6} m/s");
    assert!(worst < 0.005);
    println!(
        "Worst target displacement error: {:.4} mm",
        position_error * 1000.
    );
    assert!(position_error < 0.00005);
}

#[test]
fn mirrored_stun_cuts_throw_the_object_ball_towards_the_incoming_line() {
    let mut setup = equipment();
    setup.cloth.ball_friction_scale = 1.0;
    let r = setup.table.ball_radius_m;
    for side in [-1.0, 1.0] {
        let normal = Point::new(30_f32.to_radians().cos(), side * 0.5);
        let start = normal * (-2.0 * r) - EAST * 0.0005;
        let mut table = Table::level(setup.clone(), start, Point::default(), EAST, 2.0);
        table.impact_tick(Velocity::linear(Vec3::X * 2.0), Vec3::ZERO);
        let object = &table.state().balls[&table.object];
        let v = object.velocity;
        let throw = 30.0 - (side * v.z).atan2(v.x).to_degrees();
        // At 1 m/s of tangential slip, TP A-14 gives mu ~0.046, or ~2.65 deg of throw.
        assert!((throw - 2.65).abs() < 0.6, "throw {throw} deg: {object:?}");
        assert!(side * object.angular_velocity[1] < -1.0);
    }
}

#[test]
fn side_transfers_opposite_spin_and_throw_with_grip_only() {
    // Nearly frozen pair. The gap is small enough that squirt changes the
    // impact normal by less than 0.01 degrees, but both balls start separated.
    for side in [-0.2, 0.2] {
        for grip in [0., 1.] {
            let mut setup = equipment();
            setup.cloth.ball_friction_scale = grip;
            let radius = setup.table.ball_radius_m;
            let shot = ShotCommand {
                tip: CueTipOffset { side, height: 0. },
                ..ShotCommand::centered(EAST, 2.)
            };
            let mut table = Table::play(
                setup,
                Point::new(-2. * radius - 0.0003, 0.),
                Point::default(),
                shot,
            );
            table.tick();
            let cue = &table.state().balls[&table.cue];
            let target = &table.state().balls[&table.object];
            assert!(target.velocity.x > 1.8 && cue.angular_velocity[1] * side > 0.);
            if grip == 0. {
                assert!(target.velocity.z.abs() < 0.001);
                assert!(target.angular_velocity[1].abs() < 0.001, "{target:?}");
                assert!(cue.velocity.z * side < -0.003);
            } else {
                assert!(target.velocity.z * side < -0.01);
                assert!(target.angular_velocity[1] * side < -0.5);
                assert!(
                    (target.angular_velocity[1] * radius - 2.5 * target.velocity.z).abs() < 0.001
                );
            }
        }
    }
}

#[test]
fn gearing_outside_english_cancels_then_reverses_cut_throw_on_both_sides() {
    // Compare at exactly the same 30° cut, independent of how the approach
    // changed the line of aim. At gearing, R * omega = -v * sin(cut).
    let setup = isolated();
    let r = setup.table.ball_radius_m;
    for sign in [-1., 1.] {
        let normal = Point::new(30_f32.to_radians().cos(), sign * 0.5);
        let tangent = Point::new(-normal.z, normal.x);
        let start = normal * (-2. * r) - EAST * 0.0005;
        let mut smooth = setup.clone();
        smooth.cloth.ball_friction = BallFriction::Frictionless;
        let mut reference = Table::level(smooth, start, Point::default(), EAST, 2.);
        reference.impact_tick(Velocity::linear(Vec3::X * 2.), Vec3::ZERO);
        let drift = reference.state().balls[&reference.object]
            .velocity
            .dot(tangent);
        let [under, gearing, over] = [0.6, 1., 1.4].map(|factor| {
            let mut table = Table::level(setup.clone(), start, Point::default(), EAST, 2.);
            table.impact_tick(
                Velocity {
                    linear: Vec3::X * 2.,
                    angular: Vec3::Y * (-sign * factor / r),
                },
                Vec3::ZERO,
            );
            let target = &table.state().balls[&table.object];
            let speed = target.velocity.dot(tangent) - drift;
            assert!(target.velocity.dot(normal) > 1.5);
            assert!(
                (target.angular_velocity[1] * r - 2.5 * speed).abs() < 0.001,
                "factor {factor} speed {speed} spin tangential speed {} {target:?}",
                target.angular_velocity[1] * r
            );
            speed * sign
        });
        assert!(
            under < -0.04 && gearing.abs() < 0.001 && over > 0.04,
            "tangential velocities {under} {gearing} {over}"
        );
    }
}

#[test]
fn ball_contact_uses_both_surface_spins_and_stops_friction_at_grip() {
    let setup = isolated();
    let r = setup.table.ball_radius_m;
    for (cue_spin, object_spin) in [(40.0, 0.0), (0.0, -80.0), (5.0, 0.0), (40.0, -40.0)] {
        let mut table = Table::level(
            setup.clone(),
            Point::new(-2.0 * r - 0.0005, 0.0),
            Point::default(),
            EAST,
            2.0,
        );
        table.impact_tick(
            Velocity {
                linear: Vec3::X * 2.0,
                angular: Vec3::Y * cue_spin,
            },
            Vec3::Y * object_spin,
        );
        let object = &table.state().balls[&table.object];
        let cue = &table.state().balls[&table.cue];
        let slip = -r * (cue_spin + object_spin);
        let mu = setup.cloth.ball_friction_scale
            * (0.009951 + 0.108 * (-1.088 * slip.abs()).exp())
                .max(setup.cloth.material.ball_friction_floor);
        // Equal solid spheres: a tangential impulse J changes relative slip by 7J/m.
        let expected = (mu * object.velocity.x)
            .min(slip.abs() / 7.0)
            .copysign(slip);
        assert!(object.velocity.x > 1.8);
        assert!(
            (object.velocity.z - expected).abs() < 0.003,
            "slip {slip}, expected {expected}: {object:?}"
        );
        assert!((object.velocity.z + cue.velocity.z).abs() < 1e-4);
    }
}

fn straight_rail_impact(setup: Setup, direction: Point, speed: f32) -> (BallState, BallState) {
    let half_width = setup.table.width_m / 2.0;
    let mut table = Table::level(
        setup,
        Point::new(0.48, half_width - 0.12),
        AWAY,
        direction,
        speed,
    );
    for _ in 0..120 {
        let before = table.state().balls[&table.cue].clone();
        table.tick();
        let facts = &table.state().facts;
        if facts.is_empty() {
            continue;
        }
        assert!(
            facts.len() == 1
                && matches!(&facts[0].kind, FactKind::RailContact { ball, .. } if ball == &table.cue),
            "expected one cue/rail contact, got {facts:?}"
        );
        let start = facts[0].tick;
        let hit = table.release(ImpactKind::Cushion);
        assert_eq!(hit.tick, start);
        let mut before = before;
        let mut after = table.state().balls[&table.cue].clone();
        before.velocity = Point::new(hit.incoming.x, hit.incoming.z);
        after.velocity = Point::new(hit.outgoing.x, hit.outgoing.z);
        println!(
            "{speed} m/s, aim {direction:?}: v {:?} -> {:?} m/s; spin {:?} -> {:?} rad/s",
            before.velocity, after.velocity, before.angular_velocity, after.angular_velocity
        );
        assert!(
            !after.pocketed && after.position.z < half_width,
            "{after:?}"
        );
        assert!(
            before.velocity.z > 0.0 && after.velocity.z < 0.0,
            "no rebound"
        );
        for _ in 0..6 {
            table.tick();
            assert!(
                table.state().facts.is_empty(),
                "unexpected facts after rebound: {:?}",
                table.state().facts
            );
        }
        return (before, after);
    }
    panic!("no cue/rail contact within 120 fixed steps");
}

#[test]
fn straight_cushion_returns_less_normal_speed_on_a_hard_hit() {
    // Isolate rubber restitution. The following test also measures a real
    // rebound with additional friction under nose pressure.
    let mut setup = equipment();
    setup.cloth.bed_friction = 0.;
    let rebound = |speed| {
        let (before, after) = straight_rail_impact(setup.clone(), Point::new(0.0, 1.0), speed);
        -after.velocity.z / before.velocity.z
    };
    let ordinary = rebound(1.8);
    let hard = rebound(setup.cloth.max_speed_mps);
    let expected_ordinary = setup.cloth.rail_restitution
        - setup.cloth.rail_restitution_drop * setup.cloth.impact_loss_fraction(1.72);
    let expected_hard = setup.cloth.rail_restitution - setup.cloth.rail_restitution_drop;
    assert!(
        (ordinary - expected_ordinary).abs() <= 0.015 && (hard - expected_hard).abs() <= 0.015,
        "normal rebound ratios: ordinary {ordinary}, hard {hard}"
    );
}

#[test]
fn centre_ball_rail_calibration_at_three_speeds() {
    let setup = equipment();
    // Start 0.60 m from a long rail. Measure right after contact and again
    // after 0.20 s of cloth traction (well before the opposite rail).
    for speed in [1.0, 2.0, 4.5] {
        let mut table = Table::level(
            setup.clone(),
            Point::new(0.45, 0.006425),
            AWAY,
            Point::new(0.0, 1.0),
            speed,
        );
        let incoming = (0..400)
            .find_map(|_| {
                let before = table.state().balls[&table.cue].velocity.z;
                table.tick();
                (!table.state().facts.is_empty()).then_some(before)
            })
            .expect("missing rail");
        let hit = table.release(ImpactKind::Cushion);
        assert!((hit.incoming.z - incoming).abs() < 0.009);
        let incoming = hit.incoming.z;
        let off_rail = -hit.outgoing.z;
        for _ in 0..48 {
            table.tick();
        }
        let later = -table.state().balls[&table.cue].velocity.z;
        println!(
            "Launch {speed:.2} m/s, into rail {incoming:.4}, off rail {off_rail:.4}, 0.20s later {later:.4}"
        );
        assert!(later > 0.0 && later < off_rail && off_rail < incoming);
        let fraction = off_rail / incoming;
        let expected = setup.cloth.rail_restitution
            - setup.cloth.rail_restitution_drop * setup.cloth.impact_loss_fraction(incoming);
        // A sliding ball also loses speed to the cloth under the nose.
        // Keep the reference bounds on the two naturally rolling shots.
        let tolerance = if speed == 4.5 { 0.02 } else { 0.01 };
        assert!(
            (fraction - expected).abs() < tolerance,
            "{speed} {fraction} {expected}"
        );
    }
}

#[test]
fn ball_impact_tuning_controls_speed_throw_and_energy() {
    let mut setup = isolated();
    let r = setup.table.ball_radius_m;
    let start = Point::new(-2.0 * r - 0.0001, 0.0);
    for speed in [0.6, 2.65, 5.0] {
        for scale in [0.0, 0.5, 1.0] {
            setup.cloth.ball_friction_scale = scale;
            let mut table = Table::level(setup.clone(), start, Point::default(), EAST, speed);
            table.impact_tick(
                Velocity {
                    linear: Vec3::X * speed,
                    angular: Vec3::Y / r,
                },
                Vec3::ZERO,
            );
            let cue = &table.state().balls[&table.cue];
            let target = &table.state().balls[&table.object];
            let transfer = target.velocity.x / speed;
            let expected = 0.5
                * (1. + setup.cloth.ball_restitution
                    - setup.cloth.ball_restitution_drop * setup.cloth.ball_loss_fraction(speed));
            assert!((transfer - expected).abs() < 0.001, "{speed}: {transfer}");
            let throw = -target.velocity.z / target.velocity.x;
            let expected_throw = (0.04633 * scale).min(1.0 / (7.0 * target.velocity.x));
            assert!(
                (throw - expected_throw).abs() < 0.001,
                "{speed} {scale}: {throw}"
            );
            let energy = |ball: &BallState| {
                ball.velocity.length().powi(2)
                    + 0.4 * r * r * Vec3::from_array(ball.angular_velocity).length_squared()
            };
            assert!(energy(cue) + energy(target) <= speed * speed + 0.4);
            assert!((cue.velocity.x + target.velocity.x - speed).abs() < 1e-4);
        }
    }
}

#[test]
fn square_rebound_brakes_roll_then_the_cloth_reverses_it() {
    // Near-square reference (14-27-17). The red dots change direction within
    // the first few frames and roll back at about 16 rad/s after 0.10 s.
    let setup = equipment();
    let r = setup.table.ball_radius_m;
    let start = Point::new(0.48, setup.table.width_m * 0.5 - r - 0.0005);
    let mut table = Table::level(setup, start, AWAY, Point::new(0., 1.), 0.8);
    table.impact_tick(
        Velocity {
            linear: Vec3::Z * 0.8,
            angular: Vec3::X * (0.8 / r),
        },
        Vec3::ZERO,
    );
    table.release(ImpactKind::Cushion);
    for tick in 0..=32 {
        let ball = &table.state().balls[&table.cue];
        let [roll, side, cross] = ball.angular_velocity;
        assert!(
            ball.velocity.x.abs() < 1e-4 && side.abs() < 1e-3 && cross.abs() < 1e-3,
            "off-axis motion: {ball:?}"
        );
        assert!(ball.velocity.z < 0.);
        match tick {
            0 => assert!(roll.abs() < 2., "residual roll: {ball:?}"),
            12 => assert!((-13.0..-5.0).contains(&roll), "still sliding: {ball:?}"),
            32 => {
                println!("Square rebound roll at +0.133 s: {roll:.3} rad/s");
                assert!((roll + 15.5).abs() < 1.5, "return roll: {ball:?}");
                assert!((r * roll - ball.velocity.z).abs() < 1e-5);
                break;
            }
            _ => {}
        }
        table.tick();
    }
}

#[test]
fn adjacent_rails_generate_then_preserve_running_side_on_mirrored_paths() {
    // 14-24-47: rolling at ~11.7 diameters/s into the short rail and
    // ~13.3 along it. The long rail follows about 0.36 s later. Compare
    // both spins and centre speeds 0.10 s after each impact, allowing for
    // perspective, duplicated video frames and uncertainty in the dot centres.
    for sign in [-1., 1.] {
        let setup = equipment();
        let r = setup.table.ball_radius_m;
        let start = Point::new(
            sign * (setup.table.length_m * 0.5 - r - 0.0005),
            setup.table.width_m * 0.5 - r - 0.198,
        );
        let linear = Vec3::new(sign * 0.67, 0., 0.76);
        let mut table = Table::level(setup, start, AWAY, EAST, 1.);
        table.impact_tick(
            Velocity {
                linear,
                angular: Vec3::Y.cross(linear) / r,
            },
            Vec3::ZERO,
        );
        let mut hits = 0;
        let mut last = 0;
        let mut first_side = 0.;
        for tick in 0..125 {
            let state = table.state();
            let ball = &state.balls[&table.cue];
            let [wx, wy, wz] = ball.angular_velocity;
            let side = wy * sign;
            if let Some(hit) = state.impacts.iter().find(|h| h.kind == ImpactKind::Cushion) {
                hits += 1;
                last = tick;
                if hits == 1 {
                    assert_eq!(hit.tick, 1);
                    assert!(wz.abs() < 4. && (wx - 23.).abs() < 2., "{ball:?}");
                } else {
                    assert_eq!(hits, 2);
                    assert!((75..=98).contains(&tick), "second rail at tick {tick}");
                    assert!(wx.abs() < 3. && wz * sign > 10., "{ball:?}");
                }
            }
            if tick == last + 28 {
                let v = ball.velocity;
                println!(
                    "Mirror {sign}, rail {hits} + 0.117 s: {v:?}, spin {:?}",
                    ball.angular_velocity
                );
                assert!((r * wx - v.z).abs() < 1e-4 && (r * wz + v.x).abs() < 1e-4);
                if hits == 1 {
                    assert!((v.x * sign + 0.395).abs() < 0.04 && (v.z - 0.56).abs() < 0.04);
                    assert!((side - 19.).abs() < 2.5, "{ball:?}");
                    first_side = side;
                } else {
                    assert!((v.x * sign + 0.38).abs() < 0.04 && (v.z + 0.33).abs() < 0.04);
                    assert!((side - 15.).abs() < 2.5 && side < first_side, "{ball:?}");
                    break;
                }
            }
            table.tick();
        }
        assert_eq!(hits, 2);
    }
}

fn seeded_rail_roll(scale: f32, grip: f32, spin: f32) -> Table {
    let mut setup = equipment();
    setup.cloth.rail_roll_loss_scale = scale;
    // Measure 50 ms of uninterrupted sliding after a supported impact.
    setup.cloth.bed_restitution = 0.;
    setup.cloth.rail_friction = grip;
    setup.cloth.rail_restitution = 0.95;
    setup.cloth.rail_restitution_drop = 0.015;
    // Isolate the angular control, or measure a real sliding tail with
    // no pressure-induced drag for the zero-grip control.
    if grip == 0. {
        setup.cloth.slide_friction = 0.13;
        setup.cloth.bed_friction = 0.;
    } else {
        setup.cloth.slide_friction = 1e-8;
    }
    setup.cloth.spin_decel_rad_s2 = 12.0;
    let z = setup.table.width_m * 0.5 - setup.table.ball_radius_m - 0.0005;
    let mut table = Table::level(setup, Point::new(0.48, z), AWAY, Point::new(0., 1.), 2.);
    table.impact_tick(
        Velocity {
            linear: Vec3::Z * 2.,
            angular: Vec3::new(spin, 6., 0.),
        },
        Vec3::ZERO,
    );
    assert!(
        matches!(table.state().facts.as_slice(), [fact] if matches!(fact.kind, FactKind::RailContact { .. }))
    );
    table.release(ImpactKind::Cushion);
    table
}

#[test]
fn rail_roll_setting_preserves_sidespin_and_roll_along_the_rail() {
    for spin in [-90.0_f32, -20.0, 20.0, 90.0] {
        let normal = seeded_rail_roll(1., 0.11, spin);
        let base = &normal.state().balls[&normal.cue];
        let loss = (spin - base.angular_velocity[0]).abs();
        assert!(loss > 1.);
        for scale in [0.1, 0.5, 2.0] {
            let table = seeded_rail_roll(scale, 0.11, spin);
            let ball = &table.state().balls[&table.cue];
            let expected = if scale > 1. && spin * base.angular_velocity[0] < 0. {
                base.angular_velocity[0]
            } else {
                (spin.abs() - scale * loss).max(0.).copysign(spin)
            };
            assert!(
                (ball.angular_velocity[0] - expected).abs() < 1e-4,
                "{spin} {scale} {expected} {ball:?}"
            );
            assert_eq!(ball.velocity, base.velocity);
            assert_eq!(ball.angular_velocity[1], base.angular_velocity[1]);
            assert!((ball.angular_velocity[2] - base.angular_velocity[2]).abs() < 0.001);
        }
    }
}

#[test]
fn rail_roll_setting_also_controls_the_slide_after_a_frictionless_rebound() {
    for spin in [-90.0_f32, 90.0] {
        for scale in [0.1, 0.5, 1., 2.] {
            let mut table = seeded_rail_roll(scale, 0., spin);
            let rebound = &table.state().balls[&table.cue];
            let [off_rail, sidespin, _] = rebound.angular_velocity;
            // A finite approach, compression and free tail all receive
            // gravity-loaded traction, with this strict two-tick bound.
            let bound = 2.5 * 0.13 * 9.81 * scale.max(1.) * 2. / (HZ as f32 * 0.028575);
            assert!(
                (off_rail - spin).abs() <= bound + 1e-5,
                "{scale} {spin} {rebound:?}"
            );
            assert!(rebound.velocity.z < 0.);
            // Both spins are still sliding 50 ms after impact, even at 2×.
            for _ in 0..12 {
                table.tick();
            }
            let ball = &table.state().balls[&table.cue];
            let expected_loss = 2.5 * 0.13 * 9.81 * scale * 0.05 / 0.028575;
            let loss = off_rail.abs() - ball.angular_velocity[0].abs();
            assert!(
                (loss - expected_loss).abs() < 0.01,
                "scale {scale}, spin {spin}, loss {loss}"
            );
            assert!((ball.angular_velocity[1] - (sidespin - 12. * 0.05)).abs() < 0.001);
        }
    }
}

#[test]
fn rail_roll_setting_leaves_approach_and_subsequent_ball_contact_alone() {
    let mut setup = equipment();
    setup.cloth.rail_roll_loss_scale = 0.1;
    setup.cloth.bed_restitution = 0.;
    setup.cloth.rail_friction = 0.;
    setup.cloth.ball_friction = BallFriction::Frictionless;
    let normal_step = setup.cloth.slide_friction * 9.81 / HZ as f32;
    let mut table = Table::level(
        setup,
        Point::new(0.48, 0.52),
        Point::new(0.48, 0.40),
        Point::new(0., 1.),
        1.2,
    );
    table.tick();
    let initial = table.state().balls[&table.cue].velocity.z;
    assert!((1.2 - initial - normal_step).abs() < 1e-5);
    let mut rebounded = false;
    for _ in 0..160 {
        table.tick();
        let state = table.state();
        if state
            .facts
            .iter()
            .any(|f| matches!(f.kind, FactKind::RailContact { .. }))
        {
            rebounded = true;
        }
        if state
            .facts
            .iter()
            .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
        {
            assert!(rebounded);
            table.release(ImpactKind::Ball(table.object.clone()));
            let before = table.state().balls[&table.cue].velocity.z;
            table.tick();
            let after = table.state().balls[&table.cue].velocity.z;
            assert!(
                (after - before - normal_step).abs() < 1e-5,
                "{before} {normal_step} {after} {:?}",
                table.state().balls[&table.cue]
            );
            return;
        }
    }
    panic!("expected the returning cue ball to hit the object ball");
}

#[test]
fn smooth_cushion_does_not_torque_an_oblique_spinning_ball() {
    let mut setup = isolated();
    setup.cloth.rail_friction = 0.;
    setup.cloth.bed_friction = 0.;
    let z = setup.table.width_m * 0.5 - setup.table.ball_radius_m;
    let spin = Vec3::new(-30., 45., -65.);
    let linear = Vec3::new(3., 0., 4.);
    // Vary the substep phase so a deeper contact cannot change the lever arm.
    for gap in [0.0001, 0.0009, 0.0017] {
        let mut table = Table::level(setup.clone(), Point::new(0.48, z - gap), AWAY, EAST, 5.);
        table.impact_tick(
            Velocity {
                linear,
                angular: spin,
            },
            Vec3::ZERO,
        );
        table.release(ImpactKind::Cushion);
        let ball = &table.state().balls[&table.cue];
        assert!(ball.velocity.z < 0. && (ball.velocity.x - linear.x).abs() < 1e-4);
        assert!(
            (Vec3::from_array(ball.angular_velocity) - spin).length() < 1e-3,
            "{ball:?}"
        );
    }
}

#[test]
fn grazing_cushion_hit_generates_sidespin_but_keeps_most_tangent_speed() {
    let setup = equipment();
    for speed in [1.8, setup.cloth.max_speed_mps] {
        let (before, after) = straight_rail_impact(setup.clone(), Point::new(3.0, 1.0), speed);
        let tangent_retained = after.velocity.x / before.velocity.x;
        assert!(
            (0.80..=1.0).contains(&tangent_retained),
            "tangent retained: {tangent_retained}"
        );
        // Even the full-power shot has a small normal component on this line.
        let rebound = -after.velocity.z / before.velocity.z;
        let expected = setup.cloth.rail_restitution
            - setup.cloth.rail_restitution_drop
                * setup.cloth.impact_loss_fraction(before.velocity.z);
        assert!(
            (rebound - expected).abs() < 0.015,
            "grazing rebound: {rebound}"
        );
        assert!(before.angular_velocity[1].abs() < 1.0e-4, "{before:?}");
        // At the +Z rail, friction against the +X tangent produces torque about -Y.
        assert!(
            after.angular_velocity[1] < -1.0,
            "sidespin: {} -> {} rad/s",
            before.angular_velocity[1],
            after.angular_velocity[1]
        );
    }
}

// External straight-cushion reference, not a fit to Rapier. pooltool's Mathavan et al.
// (2010), doi:10.1243/09544062JMES1964, planar solve (tangent x, into rail y, up z):
// https://github.com/ekiefl/pooltool/blob/b0d23067c9eb6002397da577217f83af9a1b9bc3/pooltool/physics/resolve/ball_cushion/mathavan_2010/model.py
// R = 0.028575; vx, vy, *_ = solve(.165, R, .635*2*R, .80, .20, .14,
//                                   .6, .8, -.8/R, .6/R, spin, 5000, .0001)
// Columns: spin (rad/s), hypot(vx, vy) (m/s), degrees(atan2(vx, -vy)) from normal.
// h/D = .635 is an assumed benchmark nose height, not a measurement of the game mesh.
const MATHAVAN_CUSHION: [(f32, f32, f32); 3] = [
    (0.0, 0.7807, 35.54),
    (40.0, 0.9345, 46.99),
    (-40.0, 0.7531, 32.43),
];

fn oblique_cushion_rebound(spin: f32) -> Point {
    let mut setup = equipment();
    let radius = 0.028575;
    setup.table.ball_radius_m = radius;
    setup.table.ball_mass_kg = 0.165;
    setup.cloth.rail_restitution = 0.80;
    setup.cloth.rail_restitution_drop = 0.0;
    setup.cloth.slide_friction = 0.20;
    setup.cloth.rail_friction = 0.14;
    let start = Point::new(0.48, -setup.table.width_m / 2.0 + radius + 0.0005);
    let mut table = Table::level(setup, start, AWAY, Point::new(0.6, -0.8), 1.0);

    // At the -Z rail the tangent is +X: positive Y spin opposes slip at the nose.
    let linear = Vec3::new(0.6, 0.0, -0.8);
    table.impact_tick(
        Velocity {
            linear,
            angular: Vec3::Y.cross(linear) / radius + Vec3::Y * spin,
        },
        Vec3::ZERO,
    );
    let facts = &table.state().facts;
    assert!(
        facts.len() == 1
            && matches!(&facts[0].kind, FactKind::RailContact { ball, .. } if ball == &table.cue),
        "expected cue/rail impact in the seeded tick: {facts:?}"
    );
    let hit = table.release(ImpactKind::Cushion);
    let world = table.app.world_mut();
    let (pose, velocity) = world
        .query::<(&Transform, &Velocity)>()
        .iter(world)
        .find(|(_, v)| v.linear != Vec3::ZERO)
        .unwrap();
    assert!((pose.translation.y - radius).abs() < 1e-6 && velocity.linear.y.abs() < 1e-6);
    let v = Point::new(hit.outgoing.x, hit.outgoing.z);
    assert!(
        v.x > 0.0 && v.z > 0.0,
        "spin {spin}: not leaving the rail along +X: {v:?}"
    );
    v
}

#[test]
fn oblique_cushion_running_and_reverse_spin_change_the_rebound_direction() {
    let [plain, running, reverse] = MATHAVAN_CUSHION.map(|(spin, ref_speed, ref_angle)| {
        let v = oblique_cushion_rebound(spin);
        let angle = v.x.atan2(v.z).to_degrees();
        println!("Spin {spin:+} rad/s: {:.4} m/s, {angle:.2} deg; Mathavan (0.635D): {ref_speed:.4} m/s, {ref_angle:.2} deg", v.length());
        assert!((v.length() - ref_speed).abs() < 0.04 && (angle - ref_angle).abs() < 3.);
        v
    });
    // Running spin actually drives the ball along the rail; reverse brakes it harder.
    assert!(
        running.x > 0.6 && 0.6 > plain.x && plain.x > reverse.x,
        "{running:?}, {plain:?}, {reverse:?}"
    );
    assert!(running.length() > plain.length() && plain.length() > reverse.length());
    let angle = |v: Point| v.x.atan2(v.z);
    assert!(angle(running) > angle(plain) && angle(plain) > angle(reverse));
}

#[test]
fn every_corner_and_side_pocket_captures_once_at_full_power() {
    let setup = equipment();
    for speed in [5.0, setup.cloth.max_speed_mps] {
        check_pockets(&setup, speed);
    }
}

fn check_pockets(setup: &Setup, speed: f32) {
    for pocket in setup.table.geometry().pockets {
        let center = (pocket.mouth[0] + pocket.mouth[1]) * 0.5;
        let start = center - pocket.outward * 0.20;
        let mut table = Table::level(
            setup.clone(),
            start,
            Point::default(),
            pocket.outward,
            speed,
        );
        let mut hits = 0;
        let mut settled = 0;
        let mut deepest = 0.0_f32;
        let mut hit_at = None;
        let mut parked_at = None;
        for step in 0..600 {
            table.tick();
            if let Some(ball) = table.state().returns.first() {
                deepest = deepest.max(-ball.pose.position.y);
                assert!(ball.pose.rotation.is_normalized());
                // At entry the ball can still be travelling at launch speed.
                // Once it has hit the lining the original return bound applies.
                let limit = if ball.pose.position.y > 0.012 {
                    speed / HZ as f32 + 0.0001
                } else {
                    0.024
                };
                assert!(ball.previous.position.distance(ball.pose.position) < limit);
                if ball.parked() {
                    parked_at.get_or_insert(step);
                }
            }
            for fact in &table.state().facts {
                match &fact.kind {
                    FactKind::Pocketed { ball, pocket: id } => {
                        assert_eq!(ball, &table.cue);
                        assert_eq!(id, &pocket.id);
                        hits += 1;
                        hit_at = Some(step);
                    }
                    FactKind::Settled => settled += 1,
                    other => panic!("centered shot into {} touched {other:?}", pocket.id),
                }
            }
            if settled > 0 {
                break;
            }
        }
        assert_eq!((hits, settled), (1, 1), "{}", pocket.id);
        assert!(hit_at.unwrap() < 75 && parked_at.unwrap() > hit_at.unwrap() + 48);
        assert!(deepest > 0.24);
        assert!(table.state().balls[&table.cue].pocketed);
        assert!(!table.state().moving);
    }
}

#[test]
fn a_fast_side_pot_hits_the_leather_within_the_capture_tick() {
    let setup = equipment();
    let r = setup.table.ball_radius_m;
    for p in setup.table.geometry().pockets {
        if p.outward.x != 0. {
            continue;
        }
        let [a, b] = p.shelf_edge.ends;
        let tangent = (a - b) * (1. / (a - b).length());
        for offset in [-0.012, 0.012] {
            // End the third tick just short of the shelf chord. The fourth
            // tick would carry the centre several mm through the back panel.
            let start = (a + b) * 0.5 + tangent * offset - p.outward * 0.1504;
            let mut table = Table::level(setup.clone(), start, AWAY, p.outward, 12.);
            for _ in 0..3 {
                table.tick();
                assert!(table.state().returns.is_empty());
            }
            table.tick();
            let state = table.state();
            let path = state.return_path(&table.cue).unwrap();
            let [prev, now] = state.poses(&table.cue).unwrap();
            assert_eq!(prev.position.y, r);
            assert!(now.position.y < r && now.rotation.is_normalized());
            let distance = now.position.xz().distance(path.center.xz());
            assert!(
                distance + r <= path.lining_radius(now.position.y),
                "{now:?}"
            );
            table.tick();
            let [last, next] = table.state().poses(&table.cue).unwrap();
            assert_eq!(last, now);
            assert!(next.position.y < now.position.y);
            assert!(next.position.xz().distance(now.position.xz()) < 0.002);
        }
    }
}

#[test]
fn a_soft_roll_can_hang_on_the_cloth_or_tip_over_the_curved_shelf() {
    let setup = equipment();
    for p in setup.table.geometry().pockets.into_iter().take(2) {
        for (gap, sinks) in [(0.026, false), (0.003, true)] {
            let start = p.shelf(0.5) - p.outward * gap;
            let mut table = Table::level(setup.clone(), start, AWAY, p.outward, 0.08);
            let mut entries = 0;
            let mut seen_edge = false;
            let mut reached_net = false;
            let mut seen_stop = false;
            for _ in 0..800 {
                table.tick();
                let sim = table.state();
                entries += sim
                    .facts
                    .iter()
                    .filter(|f| matches!(f.kind, FactKind::Pocketed { .. }))
                    .count();
                if let Some(b) = sim.returns.first() {
                    let r = setup.table.ball_radius_m;
                    if !reached_net && b.pose.position.y > r - 0.0005 {
                        seen_edge = true;
                        assert!(
                            b.previous.position.distance(b.pose.position) < 0.0015,
                            "pulled off lip {p:?} {b:?}"
                        );
                    }
                    reached_net |= b.pose.position.y < -0.05;
                    if !b.parked() {
                        assert!(sim.moving && !sim.only_spinning());
                    }
                }
                if !sim.moving {
                    seen_stop = true;
                    break;
                }
            }
            assert!(seen_stop, "did not settle at {}", p.id);
            assert_eq!(entries, sinks as usize, "{} gap {gap}", p.id);
            assert_eq!(seen_edge && reached_net, sinks);
            assert_eq!(table.state().balls[&table.cue].pocketed, sinks);
        }
    }
}

#[test]
fn draw_can_pull_a_ball_back_across_the_edge_before_it_tips_in() {
    let setup = equipment();
    for p in setup.table.geometry().pockets.into_iter().take(2) {
        let lip = p.shelf(0.5);
        let start = lip - p.outward * 0.0001;
        let mut table = Table::level(setup.clone(), start, AWAY, p.outward, 0.08);
        let into = Vec3::new(p.outward.x, 0., p.outward.z);
        table.impact_tick(
            Velocity {
                linear: into * 0.07,
                angular: Vec3::Y.cross(into) * -15.,
            },
            Vec3::ZERO,
        );
        let mut overhang = 0_f32;
        for _ in 0..500 {
            table.tick();
            let state = table.state();
            let ball = &state.balls[&table.cue];
            assert!(!ball.pocketed, "{}: {ball:?}", p.id);
            overhang = overhang.max((ball.position - lip).dot(p.outward));
            if !state.moving {
                break;
            }
        }
        assert!(overhang > 0.0005, "overhang {overhang}");
        assert!(!table.state().moving);
        assert!((table.state().balls[&table.cue].position - lip).dot(p.outward) < -0.002);
    }
}

#[test]
fn a_fast_oblique_entry_can_still_contact_the_far_facing() {
    let setup = equipment();
    let geometry = setup.table.geometry();
    for (i, p) in geometry.pockets.iter().take(2).enumerate() {
        let [a, b] = p.shelf_edge.ends;
        let side = (b - a) * (1. / (b - a).length());
        let half = (p.mouth[1] - p.mouth[0]).length() * 0.5 - setup.table.ball_radius_m;
        for sign in [-1., 1.] {
            let at = (a + b) * 0.5 + side * (sign * (half - 0.0015));
            let dir = p.outward + side * (sign * 0.32);
            let mut table = Table::level(
                setup.clone(),
                at - dir * 0.15,
                AWAY,
                dir * (1. / dir.length()),
                3.6,
            );
            let expected = &geometry.rails[if sign > 0. { i } else { (i + 5) % 6 }].id;
            let mut rail = None;
            for _ in 0..80 {
                table.tick();
                for event in &table.state().facts {
                    match &event.kind {
                        FactKind::RailContact { rail: hit, .. } => {
                            rail.get_or_insert(hit.clone());
                        }
                        FactKind::Pocketed { .. } => {
                            assert!(rail.is_some(), "premature capture at {}", p.id)
                        }
                        _ => {}
                    }
                }
                if rail.is_some() {
                    break;
                }
            }
            assert_eq!(rail.as_ref(), Some(expected), "{} {sign}", p.id);
        }
    }
}

#[test]
fn off_center_shot_near_side_pocket_contacts_the_rounded_jaw() {
    let setup = equipment();
    let half_width = setup.table.width_m / 2.0;
    let side_lip = setup.table.side_mouth_m / 2.0;
    let mut table = Table::level(
        setup,
        Point::new(side_lip, half_width - 0.16),
        AWAY,
        Point::new(0.0, 1.0),
        1.7,
    );
    for _ in 0..60 {
        table.tick();
        let state = table.state();
        let ball = &state.balls[&table.cue];
        assert!(!ball.pocketed, "lip failed to deflect ball");
        if state
            .facts
            .iter()
            .any(|f| matches!(f.kind, FactKind::RailContact { .. }))
        {
            let hit = table.release(ImpactKind::Jaw);
            assert!(
                hit.outgoing.x < -0.15,
                "straight rail response at a round jaw: {hit:?}"
            );
            return;
        }
    }
    panic!("no jaw contact");
}

#[test]
fn spin_skip_rejects_a_draw_turnaround_even_if_the_cue_center_is_stationary() {
    let mut table = Table::level(equipment(), Point::default(), AWAY, EAST, 1.);
    table.tick();
    let mut sim = table.app.world_mut().resource_mut::<SimState>();
    assert!(!sim.request_skip_spin());
    let ball = sim.balls.get_mut(&table.cue).unwrap();
    ball.velocity = Point::default();
    ball.angular_velocity = [0., 20., 10.];
    assert!(!sim.only_spinning() && !sim.request_skip_spin());
    sim.balls.get_mut(&table.cue).unwrap().angular_velocity = [0., 20., 0.];
    sim.balls.get_mut(&table.object).unwrap().velocity = Point::new(0.001, 0.);
    assert!(!sim.request_skip_spin());
    sim.balls.get_mut(&table.object).unwrap().velocity = Point::default();
    assert!(sim.request_skip_spin());
}

#[test]
fn an_invalid_tip_is_also_rejected_by_the_direct_simulation_api() {
    for tip in [
        CueTipOffset {
            side: 0.4,
            height: 0.4,
        },
        CueTipOffset {
            side: f32::NAN,
            height: 0.,
        },
    ] {
        let shot = ShotCommand {
            tip,
            ..ShotCommand::centered(EAST, 1.)
        };
        let mut table = Table::play(equipment(), Point::default(), AWAY, shot);
        table.tick();
        assert!(!table.state().moving && table.state().facts.is_empty());
        assert_eq!(table.state().balls[&table.cue].position, Point::default());
    }
}

#[test]
fn slow_ball_stops_once_without_drifting_or_reversing() {
    let mut table = Table::level(equipment(), Point::default(), AWAY, EAST, 0.08);
    let mut settled = 0;
    for _ in 0..250 {
        table.tick();
        let state = table.state();
        assert!(state.balls[&table.cue].velocity.x >= 0.0);
        settled += state
            .facts
            .iter()
            .filter(|f| matches!(f.kind, FactKind::Settled))
            .count();
    }
    assert_eq!(settled, 1);
    let stopped = table.state().balls[&table.cue].position;
    assert!(stopped.x > 0.0);
    for _ in 0..30 {
        table.tick();
    }
    assert_eq!(table.state().balls[&table.cue].position, stopped);
    assert_eq!(table.state().balls[&table.object].position, AWAY);
    assert!(!table.state().moving);
}

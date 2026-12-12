use std::path::Path;

use bevy::prelude::*;
use bevy_rapier3d::prelude::{PhysicsSet, RapierBevyComponentApply, Velocity};
use billiards_domain::{BallFriction, BallRole, Catalog, FactKind, Point, Setup, ShotCommand};
use billiards_sim::{BallState, HZ, SimControl, SimState, SimulationPlugin};

fn equipment() -> Setup {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron");
    Catalog::load(&path).unwrap().setup(0).unwrap()
}

struct Table {
    app: App,
    cue: String,
    object: String,
}

impl Table {
    fn start(mut setup: Setup, cue: Point, object: Point, direction: Point, speed: f32) -> Self {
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
        app.world_mut()
            .resource_mut::<SimControl>()
            .strike(ShotCommand {
                direction,
                speed_mps: speed,
            });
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
            .in_set(PhysicsSet::SyncBackend)
            .before(RapierBevyComponentApply),
        );
        self.tick();
    }

    fn state(&self) -> &SimState {
        self.app.world().resource()
    }
}

const AWAY: Point = Point::new(-0.8, -0.42);
const EAST: Point = Point::new(1.0, 0.0);

#[test]
fn sliding_center_hit_reaches_pure_rolling_at_the_analytical_time_and_speed() {
    let setup = equipment();
    let radius = setup.table.ball_radius_m;
    let mut table = Table::start(setup, Point::new(-0.5, 0.0), AWAY, EAST, 1.0);
    for step in 1..=45 {
        table.tick();
        let ball = &table.state().balls[&table.cue];
        let slip = ball.velocity.x + ball.angular_velocity[2] * radius;
        if slip.abs() < 1.0e-5 {
            let time = step as f32 / HZ as f32;
            assert!((time - 0.146).abs() < 0.146 * 0.05, "transition at {time}s");
            assert!((ball.velocity.x - 0.714).abs() < 0.714 * 0.05, "{ball:?}");
            return;
        }
    }
    panic!("cue ball did not transition to rolling");
}

#[test]
fn head_on_collision_transfers_normal_velocity_to_equal_mass_target() {
    let mut table = Table::start(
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
        let mut table = Table::start(setup.clone(), Point::new(-0.14, 0.0), target, EAST, speed);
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
    let mut setup = equipment();
    setup.cloth.ball_friction = BallFriction::Frictionless;
    let diameter = 2.0 * setup.table.ball_radius_m;
    let mut worst = 0.0_f32;
    for offset in [0.5_f32, 0.9, 0.975] {
        let normal = Point::new((1.0 - offset * offset).sqrt(), offset);
        for phase in 1..=7 {
            let gap = phase as f32 * 0.00036;
            let start = normal * -diameter - EAST * gap;
            let mut table = Table::start(setup.clone(), start, Point::default(), EAST, 5.0);
            table.impact_tick(Velocity::linear(Vec3::X * 5.0), Vec3::ZERO);
            let v = table.state().balls[&table.object].velocity;
            assert!(v.length() > 0.9);
            let error = (v.z.atan2(v.x) - offset.asin()).to_degrees().abs();
            worst = worst.max(error);
        }
    }
    println!("Worst object-ball angle error: {worst:.4} degrees");
    assert!(worst < 0.08);
}

#[test]
fn mirrored_stun_cuts_throw_the_object_ball_towards_the_incoming_line() {
    let mut setup = equipment();
    setup.cloth.ball_friction_scale = 1.0;
    let r = setup.table.ball_radius_m;
    for side in [-1.0, 1.0] {
        let normal = Point::new(30_f32.to_radians().cos(), side * 0.5);
        let start = normal * (-2.0 * r) - EAST * 0.0005;
        let mut table = Table::start(setup.clone(), start, Point::default(), EAST, 2.0);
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
fn ball_contact_uses_both_surface_spins_and_stops_friction_at_grip() {
    let setup = equipment();
    let r = setup.table.ball_radius_m;
    for (cue_spin, object_spin) in [(40.0, 0.0), (0.0, -80.0), (5.0, 0.0), (40.0, -40.0)] {
        let mut table = Table::start(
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
        let mu = setup.cloth.ball_friction_scale * (0.009951 + 0.108 * (-1.088 * slip.abs()).exp());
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
    let mut table = Table::start(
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
        let after = table.state().balls[&table.cue].clone();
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
    let setup = equipment();
    let rebound = |speed| {
        let (before, after) = straight_rail_impact(setup.clone(), Point::new(0.0, 1.0), speed);
        -after.velocity.z / before.velocity.z
    };
    let ordinary = rebound(1.8);
    let hard = rebound(setup.cloth.max_speed_mps);
    assert!(
        (ordinary - 0.775).abs() <= 0.012 && (hard - 0.59).abs() <= 0.012,
        "normal rebound ratios: ordinary {ordinary}, hard {hard}"
    );
}

#[test]
fn centre_ball_rail_calibration_at_three_speeds() {
    let setup = equipment();
    // Start 0.60 m from a long rail. Measure right after contact and again
    // after 0.20 s of cloth traction (well before the opposite rail).
    for speed in [1.0, 2.0, 4.5] {
        let mut table = Table::start(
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
        let off_rail = -table.state().balls[&table.cue].velocity.z;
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
        assert!((fraction - expected).abs() < 0.01);
    }
}

#[test]
fn ball_impact_tuning_controls_speed_throw_and_energy() {
    let mut setup = equipment();
    let r = setup.table.ball_radius_m;
    let start = Point::new(-2.0 * r - 0.0001, 0.0);
    for speed in [0.6, 2.65, 5.0] {
        for scale in [0.0, 0.5, 1.0] {
            setup.cloth.ball_friction_scale = scale;
            let mut table = Table::start(setup.clone(), start, Point::default(), EAST, speed);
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
            let expected = match speed {
                0.6 => 0.98,
                2.65 => 0.97125,
                _ => 0.9625,
            };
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
    let mut table = Table::start(setup, start, AWAY, Point::new(0., 1.), 0.8);
    table.impact_tick(
        Velocity {
            linear: Vec3::Z * 0.8,
            angular: Vec3::X * (0.8 / r),
        },
        Vec3::ZERO,
    );
    for tick in 0..=24 {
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
            24 => {
                assert!((roll + 16.).abs() < 1.5, "return roll: {ball:?}");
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
        let mut table = Table::start(setup, start, AWAY, EAST, 1.);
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
            if !state.facts.is_empty() {
                assert!(
                    matches!(state.facts.as_slice(), [f] if matches!(f.kind, FactKind::RailContact { .. }))
                );
                hits += 1;
                last = tick;
                if hits == 1 {
                    assert_eq!(tick, 0);
                    assert!(wz.abs() < 4. && (wx - 23.).abs() < 2., "{ball:?}");
                } else {
                    assert_eq!(hits, 2);
                    assert!((75..=98).contains(&tick), "second rail at tick {tick}");
                    assert!(wx.abs() < 3. && wz * sign > 10., "{ball:?}");
                }
            }
            if tick == last + 24 {
                let v = ball.velocity;
                println!(
                    "Mirror {sign}, rail {hits} + 0.10 s: {v:?}, spin {:?}",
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
    setup.cloth.rail_friction = grip;
    setup.cloth.rail_restitution = 0.95;
    setup.cloth.rail_restitution_drop = 0.015;
    setup.cloth.slide_friction = 0.13;
    setup.cloth.spin_decel_rad_s2 = 12.0;
    let z = setup.table.width_m * 0.5 - setup.table.ball_radius_m - 0.0005;
    let mut table = Table::start(setup, Point::new(0.48, z), AWAY, Point::new(0., 1.), 2.);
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
            assert!((ball.angular_velocity[0] - expected).abs() < 1e-4);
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
            assert!((off_rail - spin).abs() < 1e-3, "{scale} {spin} {rebound:?}");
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
    setup.cloth.rail_friction = 0.;
    setup.cloth.ball_friction = BallFriction::Frictionless;
    let normal_step = setup.cloth.slide_friction * 9.81 / HZ as f32;
    let mut table = Table::start(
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
            let before = state.balls[&table.cue].velocity.z;
            table.tick();
            let after = table.state().balls[&table.cue].velocity.z;
            assert!((after - before - normal_step).abs() < 1e-5);
            return;
        }
    }
    panic!("expected the returning cue ball to hit the object ball");
}

#[test]
fn smooth_cushion_does_not_torque_an_oblique_spinning_ball() {
    let mut setup = equipment();
    setup.cloth.rail_friction = 0.;
    let z = setup.table.width_m * 0.5 - setup.table.ball_radius_m;
    let spin = Vec3::new(-30., 45., -65.);
    let linear = Vec3::new(3., 0., 4.);
    // Vary the substep phase so a deeper contact cannot change the lever arm.
    for gap in [0.0001, 0.0009, 0.0017] {
        let mut table = Table::start(setup.clone(), Point::new(0.48, z - gap), AWAY, EAST, 5.);
        table.impact_tick(
            Velocity {
                linear,
                angular: spin,
            },
            Vec3::ZERO,
        );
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
    let mut table = Table::start(setup, start, AWAY, Point::new(0.6, -0.8), 1.0);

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
    let world = table.app.world_mut();
    let (pose, velocity) = world
        .query::<(&Transform, &Velocity)>()
        .iter(world)
        .find(|(_, v)| v.linear != Vec3::ZERO)
        .unwrap();
    assert!((pose.translation.y - radius).abs() < 1e-6 && velocity.linear.y.abs() < 1e-6);
    let v = table.state().balls[&table.cue].velocity;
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
    for pocket in setup.table.geometry().pockets {
        let center = (pocket.mouth[0] + pocket.mouth[1]) * 0.5;
        let start = center - pocket.outward * 0.20;
        let mut table = Table::start(
            setup.clone(),
            start,
            Point::default(),
            pocket.outward,
            setup.cloth.max_speed_mps,
        );
        let mut hits = 0;
        let mut settled = 0;
        for _ in 0..75 {
            table.tick();
            for fact in &table.state().facts {
                match &fact.kind {
                    FactKind::Pocketed { ball, pocket: id } => {
                        assert_eq!(ball, &table.cue);
                        assert_eq!(id, &pocket.id);
                        hits += 1;
                    }
                    FactKind::Settled => settled += 1,
                    other => panic!("centered shot into {} touched {other:?}", pocket.id),
                }
            }
        }
        assert_eq!((hits, settled), (1, 1), "{}", pocket.id);
        assert!(table.state().balls[&table.cue].pocketed);
        assert!(!table.state().moving);
    }
}

#[test]
fn off_center_shot_near_side_pocket_contacts_the_rounded_jaw() {
    let setup = equipment();
    let half_width = setup.table.width_m / 2.0;
    let side_lip = setup.table.side_mouth_m / 2.0;
    let mut table = Table::start(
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
            assert!(
                ball.velocity.x < -0.15,
                "straight rail response at a round jaw: {ball:?}"
            );
            return;
        }
    }
    panic!("no jaw contact");
}

#[test]
fn slow_ball_stops_once_without_drifting_or_reversing() {
    let mut table = Table::start(equipment(), Point::default(), AWAY, EAST, 0.08);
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

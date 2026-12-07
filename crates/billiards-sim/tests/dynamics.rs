use std::path::Path;

use bevy::prelude::*;
use billiards_domain::{BallRole, Catalog, FactKind, Point, Setup, ShotCommand};
use billiards_sim::{HZ, SimControl, SimState, SimulationPlugin};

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
fn cut_impact_sends_target_along_contact_normal() {
    let setup = equipment();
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
fn cushion_reverses_normal_velocity_preserving_the_tangent_even_at_full_power() {
    for (dx, max_power) in [(0.0, false), (0.45, false), (0.45, true)] {
        let setup = equipment();
        let speed = if max_power {
            setup.cloth.max_speed_mps
        } else {
            1.8
        };
        let half_width = setup.table.width_m / 2.0;
        let mut table = Table::start(
            setup,
            Point::new(0.48, half_width - 0.12),
            AWAY,
            Point::new(dx, 1.0),
            speed,
        );
        let mut incoming = Point::default();
        for _ in 0..80 {
            table.tick();
            let state = table.state();
            let ball = &state.balls[&table.cue];
            assert!(!ball.pocketed && ball.position.z < half_width, "{ball:?}");
            if state
                .facts
                .iter()
                .any(|f| matches!(f.kind, FactKind::RailContact { .. }))
            {
                assert!(
                    (ball.velocity.z / incoming.z + 0.85).abs() < 0.05,
                    "{ball:?}, in {incoming:?}"
                );
                assert!((ball.velocity.x - incoming.x).abs() < 0.04);
                break;
            }
            incoming = ball.velocity;
        }
        assert!(
            table.state().balls[&table.cue].velocity.z < 0.0,
            "no rebound"
        );
    }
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

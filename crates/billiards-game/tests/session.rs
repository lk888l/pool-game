use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use bevy::{prelude::*, time::TimeUpdateStrategy};
use billiards_domain::{
    BallRole, BallSpec, Catalog, CueTipOffset, FactKind, Point, Setup, ShotCommand,
};
use billiards_game::{
    GamePlugin, Rack, RuleSet, Ruling, Session, SessionPhase, ShotReport, TrainingRules,
};
use billiards_sim::{SimControl, SimState, SimulationPlugin};

fn catalog() -> Catalog {
    Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron")).unwrap()
}

fn host<R: RuleSet + Clone>(catalog: Catalog, rules: R, steps_per_frame: u32) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(
            GamePlugin::new(catalog)
                .with_rack_seed(42)
                .with_rules(rules),
        )
        .insert_resource(TimeUpdateStrategy::ManualDuration(
            Duration::from_nanos(4_166_667) * steps_per_frame,
        ));
    app.finish();
    app.cleanup();
    app.update();
    app.update();
    app
}

fn shoot(app: &mut App, speed: f32) -> ShotCommand {
    let mut session = app.world_mut().resource_mut::<Session>();
    let shot = ShotCommand::centered(session.setup().practice.aim, speed);
    assert!(session.shoot(shot));
    assert!(
        !session.shoot(shot),
        "only one command may be accepted per stroke"
    );
    shot
}

fn place(app: &mut App, id: &str, at: Point) -> bool {
    app.world_mut()
        .resource_scope(|world, mut sim: Mut<SimState>| {
            world.resource_mut::<Session>().place_ball(&mut sim, id, at)
        })
}

fn shuffle(app: &mut App) -> bool {
    app.world_mut()
        .resource_scope(|world, mut sim: Mut<SimState>| {
            world.resource_mut::<Session>().shuffle_objects(&mut sim)
        })
}

fn skip_spin(app: &mut App) -> bool {
    app.world_mut()
        .resource_scope(|world, mut sim: Mut<SimState>| {
            world.resource::<Session>().skip_spin(&mut sim)
        })
}

#[test]
fn delayed_strikes_reserve_one_turn_and_preserve_the_physical_clock() {
    let mut app = host(catalog(), TrainingRules, 1);
    let mut reference = host(catalog(), TrainingRules, 1);
    let shot = ShotCommand::centered(Point::new(1., 0.), 2.);
    let start = app.world().resource::<SimState>().balls["cue"].position;
    for cancel in [true, false] {
        let mut session = app.world_mut().resource_mut::<Session>();
        assert!(session.shoot_after_ticks(shot, 3));
        assert_eq!(session.phase(), SessionPhase::InMotion);
        assert!(!session.shoot(shot));
        for _ in 0..3 {
            app.update();
            assert!(app.world().resource::<Session>().active_command().is_none());
            let state = app.world().resource::<SimState>();
            assert_eq!(state.tick(), 0);
            assert_eq!(state.balls["cue"].position, start);
        }
        if cancel {
            app.world_mut().resource_mut::<Session>().reset();
            app.update();
            assert_eq!(
                app.world().resource::<Session>().phase(),
                SessionPhase::Ready
            );
        }
    }
    assert!(reference.world_mut().resource_mut::<Session>().shoot(shot));
    for tick in 1..=200 {
        app.update();
        reference.update();
        let actual = app.world().resource::<SimState>();
        let expected = reference.world().resource::<SimState>();
        assert_eq!(actual.tick(), tick);
        assert_eq!(actual.facts, expected.facts);
        for id in expected.balls.keys() {
            assert_eq!(actual.poses(id), expected.poses(id));
        }
    }
}

#[test]
fn invalid_offsets_grip_and_squirt_are_rejected_before_queueing() {
    let mut app = host(catalog(), TrainingRules, 4);
    let mut session = app.world_mut().resource_mut::<Session>();
    let shot = ShotCommand::centered(Point::new(1., 0.), 1.);
    for (side, height) in [
        (0.4, 0.4),
        (0., -0.501),
        (f32::NAN, 0.),
        (0., f32::INFINITY),
    ] {
        assert!(!session.shoot(ShotCommand {
            tip: CueTipOffset { side, height },
            ..shot
        }));
    }
    for tip_grip in [-0.1, 1.01, f32::NAN, f32::INFINITY] {
        assert!(!session.shoot(ShotCommand { tip_grip, ..shot }));
    }
    for squirt_scale in [-0.1, 2.01, f32::NAN] {
        assert!(!session.shoot(ShotCommand {
            squirt_scale,
            ..shot
        }));
    }
    assert_eq!(session.phase(), SessionPhase::Ready);
    assert!(session.shoot(ShotCommand {
        tip: CueTipOffset {
            side: 0.3,
            height: -0.4
        },
        ..shot
    }));
}

#[test]
fn skipping_residual_side_preserves_the_shot_and_adjudicates_exactly_once() {
    let mut app = host(three_ball_catalog(), TrainingRules, 4);
    let shot = ShotCommand {
        direction: Point::new(-1., 0.),
        speed_mps: 0.6,
        elevation_rad: billiards_domain::DEFAULT_ELEVATION_RAD,
        tip: CueTipOffset {
            side: 0.48,
            height: -0.12,
        },
        tip_grip: 1.,
        squirt_scale: 1.25,
    };
    assert!(!skip_spin(&mut app));
    let mut session = app.world_mut().resource_mut::<Session>();
    let mut cloth = session.original_cloth();
    cloth.roll_friction = 0.03;
    cloth.spin_decel_rad_s2 = 2.;
    assert!(session.set_cloth(cloth));
    assert!(session.shoot(shot));
    app.update();
    assert!(!skip_spin(&mut app));
    for _ in 0..200 {
        app.update();
        if app.world().resource::<SimState>().only_spinning() {
            break;
        }
    }
    let white = &app.world().resource::<SimState>().balls["white"];
    assert_eq!(white.velocity, Point::default());
    assert!(white.angular_velocity[1] > 10.);
    let at_rest = white.position;
    assert!(
        skip_spin(&mut app),
        "{:?}",
        app.world().resource::<SimState>().balls
    );
    assert!(!skip_spin(&mut app));
    let report = finish_shot(&mut app);
    assert_eq!(report.command, shot);
    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].kind, FactKind::Settled);
    let sim = app.world().resource::<SimState>();
    assert_eq!(sim.balls["white"].position, at_rest);
    assert_eq!(sim.balls["white"].angular_velocity, [0.; 3]);
    assert!(!sim.moving && !skip_spin(&mut app));
    app.update();
    assert!(app.world().resource::<SimState>().facts.is_empty());
    assert_eq!(
        app.world().resource::<Session>().last_report(),
        Some(&report)
    );
    shoot(&mut app, 0.3);
    app.update();
    assert!(app.world().resource::<SimState>().moving);
}

fn finish_shot(app: &mut App) -> ShotReport {
    for _ in 0..4000 {
        app.update();
        let session = app.world().resource::<Session>();
        if session.phase() != SessionPhase::InMotion {
            return session.last_report().unwrap().clone();
        }
    }
    panic!("shot did not settle");
}

#[test]
fn rendering_cadence_does_not_change_the_report_or_resting_positions() {
    let run = |steps| {
        let mut app = host(catalog(), TrainingRules, steps);
        shoot(&mut app, 1.6);
        let report = finish_shot(&mut app);
        // Only the object ball reaches a cushion on this line.
        assert_eq!(report.first_cue_rail_mps, None);
        assert!(report.cue_path_m > 0.80);
        assert!(
            report
                .facts
                .iter()
                .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
        );
        assert!(matches!(
            report.facts.last().unwrap().kind,
            FactKind::Settled
        ));
        assert!(
            report
                .facts
                .windows(2)
                .all(|pair| pair[0].tick <= pair[1].tick)
        );
        let positions: Vec<_> = app
            .world()
            .resource::<SimState>()
            .balls
            .iter()
            .map(|(id, b)| (id.clone(), b.position, b.pocketed))
            .collect();
        (report, positions)
    };
    assert_eq!(run(4), run(8));
}

#[test]
fn mixed_english_preserves_the_report_and_ball_orientations_across_frame_rates() {
    let shot = ShotCommand {
        tip: CueTipOffset {
            side: 0.24,
            height: -0.32,
        },
        squirt_scale: 1.35,
        ..ShotCommand::centered(Point::new(0.6, 0.8), 1.2)
    };
    let run = |steps| {
        let mut app = host(three_ball_catalog(), TrainingRules, steps);
        assert!(place(&mut app, "white", Point::default()));
        assert!(place(&mut app, "first", shot.direction * 0.18));
        let mut session = app.world_mut().resource_mut::<Session>();
        let mut cloth = session.original_cloth();
        cloth.roll_friction = 0.03;
        cloth.spin_decel_rad_s2 = 24.;
        assert!(session.set_cloth(cloth));
        assert!(session.shoot(shot));
        let report = finish_shot(&mut app);
        assert_eq!(report.command, shot);
        assert!(matches!(report.facts[0].kind, FactKind::BallContact { .. }));
        let poses: Vec<_> = app
            .world()
            .resource::<SimState>()
            .balls
            .values()
            .map(|b| (b.position, b.rotation, b.pocketed))
            .collect();
        (report, poses)
    };
    let reference = run(4);
    assert_eq!(run(2), reference);
    assert_eq!(run(8), reference);
}

#[test]
fn reset_replaces_live_bodies_and_cancels_unconsumed_input() {
    let mut app = host(catalog(), TrainingRules, 4);
    let shot = shoot(&mut app, 2.0);
    app.update();
    assert!(app.world().resource::<SimState>().moving);
    {
        let mut session = app.world_mut().resource_mut::<Session>();
        session.reset();
        assert!(session.reset_pending());
        assert!(session.shoot(shot));
        session.reset();
        assert!(!session.shoot(ShotCommand {
            speed_mps: f32::NAN,
            ..shot
        }));
        assert!(!session.shoot(ShotCommand {
            direction: Point::default(),
            ..shot
        }));
        assert!(!session.select(usize::MAX));
    }
    app.update();
    let session = app.world().resource::<Session>();
    let sim = app.world().resource::<SimState>();
    assert_eq!(session.phase(), SessionPhase::Ready);
    assert!(!session.reset_pending());
    assert!(session.last_report().is_none());
    assert!(!sim.moving && sim.facts.is_empty());
    for initial in &session.setup().practice.balls {
        let b = &sim.balls[&initial.id];
        assert!((b.position - initial.position).length() < 1e-5);
        assert_eq!(b.previous_position, b.position);
        assert_eq!(b.previous_rotation, b.rotation);
        assert_eq!(b.velocity, Point::default());
        assert_eq!(b.angular_velocity, [0.0; 3]);
        assert!(!b.pocketed);
    }
}

/// Exercise the file loader just as an external training tool would. The first
/// two layouts have identical placements and different cloth references.
fn three_ball_catalog() -> Catalog {
    let dir = tempfile::tempdir().unwrap();
    let Setup {
        table,
        cloth,
        mut practice,
    } = catalog().setup(0).unwrap();
    let write = |file: &str, content: String| fs::write(dir.path().join(file), content).unwrap();
    write("table.ron", ron::to_string(&table).unwrap());
    let mut slow = cloth.clone();
    slow.id = "slow".into();
    slow.roll_friction *= 3.0;
    write("cloth.ron", ron::to_string(&cloth).unwrap());
    write("slow.ron", ron::to_string(&slow).unwrap());
    practice.id = "three".into();
    practice.aim = Point::new(0.0, 1.0);
    practice.balls = [
        ("white", BallRole::Cue, 0.55, 0.24),
        ("first", BallRole::Object, -0.6, 0.0),
        ("second", BallRole::Object, -0.2, 0.3),
    ]
    .map(|(id, role, x, z)| BallSpec {
        id: id.into(),
        role,
        position: Point::new(x, z),
    })
    .into();
    write("three.ron", ron::to_string(&practice).unwrap());
    practice.id = "three_slow".into();
    practice.cloth = slow.id;
    write("three_slow.ron", ron::to_string(&practice).unwrap());
    practice.id = "scratch".into();
    practice.balls[0].position = Point::new(0.0, 0.42);
    write("scratch.ron", ron::to_string(&practice).unwrap());
    write("catalog.ron", r#"(tables:["table.ron"],cloths:["cloth.ron","slow.ron"],practices:["three.ron","three_slow.ron","scratch.ron"])"#.into());
    Catalog::load(dir.path().join("catalog.ron")).unwrap()
}

#[test]
fn scratch_returns_the_cue_to_the_center_and_allows_an_immediate_next_shot() {
    let mut app = host(three_ball_catalog(), TrainingRules, 4);
    assert!(app.world_mut().resource_mut::<Session>().select(2));
    let shot = shoot(&mut app, 1.15);
    let report = finish_shot(&mut app);
    assert!(
        report
            .facts
            .iter()
            .any(|f| matches!(&f.kind, FactKind::Pocketed { ball, .. } if ball == "white"))
    );
    assert_eq!(
        app.world().resource::<Session>().phase(),
        SessionPhase::Ready
    );
    let cue = &app.world().resource::<SimState>().balls["white"];
    assert!(!cue.pocketed);
    assert_eq!(cue.position, Point::default());
    assert_eq!(cue.position, cue.previous_position);
    assert!(report.cue_path_m < 0.30, "re-spot must not count as travel");
    let shot = ShotCommand {
        speed_mps: 0.05,
        ..shot
    };
    assert!(app.world_mut().resource_mut::<Session>().shoot(shot));
    finish_shot(&mut app);
    assert!(app.world().resource::<SimState>().balls["white"].position.z > 0.0);
    assert_eq!(
        app.world().resource::<Session>().phase(),
        SessionPhase::Ready
    );
}

#[test]
fn a_crowded_center_does_not_block_a_scratch_or_move_any_object_balls() {
    let mut app = host(catalog(), TrainingRules, 1);
    let d = app
        .world()
        .resource::<Session>()
        .setup()
        .table
        .ball_radius_m
        * 2.0;
    let mut cluster = vec![("1".to_owned(), Point::default())];
    for i in 0..6 {
        let angle = i as f32 * std::f32::consts::FRAC_PI_3;
        cluster.push((
            (i + 2).to_string(),
            Point::new(angle.cos(), angle.sin()) * (d + 0.001),
        ));
    }
    for (id, position) in &cluster {
        assert!(place(&mut app, id, *position));
    }
    assert!(place(&mut app, "cue", Point::new(0.0, 0.42)));
    assert!(
        app.world_mut()
            .resource_mut::<Session>()
            .shoot(ShotCommand::centered(Point::new(0., 1.), 1.15))
    );
    assert!(!place(&mut app, "1", Point::new(-0.5, 0.2)));
    let report = finish_shot(&mut app);
    assert!(
        report
            .facts
            .iter()
            .any(|f| matches!(&f.kind, FactKind::Pocketed { ball, .. } if ball == "cue"))
    );
    let sim = app.world().resource::<SimState>();
    let cue = &sim.balls["cue"];
    assert!(!cue.pocketed && cue.position.length() > d && cue.position.length() < 3.0 * d);
    for (id, at) in &cluster {
        assert_eq!(sim.balls[id].position, *at);
        assert!((cue.position - *at).length() >= d);
    }
    shoot(&mut app, 0.1);
    finish_shot(&mut app);
}

#[test]
fn pocketed_targets_can_be_played_again_and_invalid_edits_are_atomic() {
    let mut app = host(three_ball_catalog(), TrainingRules, 4);
    assert!(!place(&mut app, "missing", Point::default()));
    for at in [
        Point::new(0.55, 0.24),
        Point::new(f32::NAN, 0.),
        Point::new(1.265, 0.630),
        Point::new(0.3, 0.615),
        Point::new(0.0, 0.9),
    ] {
        assert!(!place(&mut app, "first", at));
    }
    assert_eq!(
        app.world().resource::<SimState>().balls["first"].position,
        Point::new(-0.6, 0.0)
    );
    for _ in 0..4 {
        assert!(place(&mut app, "white", Point::new(0., 0.28)));
        assert!(place(&mut app, "first", Point::new(0., 0.46)));
        assert!(!place(&mut app, "white", Point::new(0., 0.43)));
        shoot(&mut app, 1.0);
        let report = finish_shot(&mut app);
        assert_eq!(
            report
                .facts
                .iter()
                .filter(
                    |fact| matches!(&fact.kind, FactKind::Pocketed { ball, .. } if ball == "first")
                )
                .count(),
            1
        );
        assert_eq!(
            app.world().resource::<Session>().phase(),
            SessionPhase::Ready
        );
        let sim = app.world().resource::<SimState>();
        assert!(sim.balls["first"].pocketed);
        assert_eq!(sim.balls["second"].position, Point::new(-0.2, 0.3));
        assert!(!place(&mut app, "first", Point::new(-0.2, 0.3)));
        assert!(app.world().resource::<SimState>().balls["first"].pocketed);
        shoot(&mut app, 0.05);
        finish_shot(&mut app);
        assert!(app.world().resource::<SimState>().balls["first"].pocketed);
    }
}

#[test]
fn restoring_a_practice_keeps_earlier_pots_and_only_undoes_the_last_shot() {
    let mut app = host(three_ball_catalog(), TrainingRules, 4);
    let start = Point::new(0., 0.28);
    let target = Point::new(0., 0.46);
    assert!(place(&mut app, "white", start));
    assert!(place(&mut app, "first", target));
    shoot(&mut app, 1.);
    finish_shot(&mut app);

    // Neither edit has reached Rapier yet. Capture exactly what is visible.
    assert!(place(&mut app, "white", start));
    assert!(place(&mut app, "second", target));
    let sim = app.world().resource::<SimState>();
    let parked = sim.poses("first").unwrap()[1];
    let saved = app
        .world()
        .resource::<Session>()
        .practice_snapshot(sim)
        .unwrap();
    shoot(&mut app, 1.);
    assert!(
        !app.world_mut()
            .resource_mut::<Session>()
            .restore_practice(&saved)
    );
    finish_shot(&mut app);
    assert_eq!(app.world().resource::<SimState>().returns.len(), 2);

    // Switch drills, restore the old one and then tune its cloth for a retry.
    assert!(app.world_mut().resource_mut::<Session>().select(1));
    app.update();
    assert!(
        app.world_mut()
            .resource_mut::<Session>()
            .restore_practice(&saved)
    );
    app.update();
    let session = app.world().resource::<Session>();
    assert_eq!(session.practice_index(), 0);
    let mut cloth = session.original_cloth();
    cloth.roll_friction *= 1.25;
    let sim = app.world().resource::<SimState>();
    assert_eq!(sim.poses("first"), Some([parked; 2]));
    assert!(sim.balls["first"].pocketed);
    assert_eq!(sim.returns.len(), 1);
    assert!(!sim.balls["second"].removed());
    assert_eq!(sim.balls["second"].position, target);
    assert_eq!(sim.balls["white"].position, start);
    assert_eq!(sim.tick(), 0);

    let mut session = app.world_mut().resource_mut::<Session>();
    assert!(session.set_cloth(cloth.clone()));
    assert!(session.restore_practice(&saved));
    assert_eq!(session.setup().cloth, cloth);
    // A shot queued before the first tick must use the restored bodies.
    shoot(&mut app, 1.);
    finish_shot(&mut app);
    assert_eq!(app.world().resource::<SimState>().returns.len(), 2);
}

#[test]
fn shuffles_keep_the_actual_cue_and_publish_legal_stationary_positions() {
    let mut app = host(catalog(), TrainingRules, 4);
    let cue = Point::new(0.41, -0.22);
    assert!(place(&mut app, "cue", cue));
    let table = app.world().resource::<Session>().setup().table.clone();
    let geometry = table.geometry();
    let radius = table.ball_radius_m;
    let positions = |app: &App| {
        app.world()
            .resource::<SimState>()
            .balls
            .values()
            .map(|b| b.position)
            .collect::<Vec<_>>()
    };
    fastrand::seed(12345);
    for _ in 0..32 {
        let before = positions(&app);
        assert!(shuffle(&mut app));
        let after = positions(&app);
        assert_eq!(after.len(), 16);
        assert_eq!(before.iter().zip(&after).filter(|(a, b)| a == b).count(), 1);
        for (i, &at) in after.iter().enumerate() {
            assert!(geometry.supports_ball(at, radius));
            assert!(
                after[..i]
                    .iter()
                    .all(|&other| (other - at).length() >= 2. * radius)
            );
        }
        app.update();
        assert_eq!(positions(&app), after);
        let sim = app.world().resource::<SimState>();
        assert_eq!(sim.balls["cue"].position, cue);
        assert!(!sim.moving && sim.facts.is_empty());
        assert!(sim.balls.values().all(|b| !b.pocketed
            && b.previous_position == b.position
            && b.velocity == Point::default()
            && b.angular_velocity == [0.; 3]));
    }
    shoot(&mut app, 0.2);
    assert!(!shuffle(&mut app));
    app.update();
    assert!(!shuffle(&mut app));
    app.world_mut().resource_mut::<Session>().reset();
    assert!(!shuffle(&mut app));
}

#[test]
fn an_incomplete_scatter_changes_nothing_and_old_target_spots_can_be_reused() {
    let mut app = host(three_ball_catalog(), TrainingRules, 4);
    let mut sim = app.world_mut().resource_mut::<SimState>();
    let cue = sim.balls["white"].position;
    let first = sim.balls["first"].position;
    let second = sim.balls["second"].position;
    let at = Point::new(0., 0.12);
    assert!(!sim.place_object_balls("white", [at, cue, at, Point::new(3., 1.)]));
    assert_eq!(sim.balls["first"].position, first);
    assert_eq!(sim.balls["second"].position, second);
    assert!(sim.place_object_balls("white", [second, first]));
    assert_eq!(sim.balls["first"].position, second);
    assert_eq!(sim.balls["second"].position, first);
    assert_eq!(sim.balls["white"].position, cue);
}

#[test]
fn clearing_the_whole_table_still_allows_solo_shots_and_reusing_every_ball() {
    let mut app = host(catalog(), TrainingRules, 8);
    let shot = ShotCommand::centered(Point::new(0., 1.), 1.0);
    for n in 1..=15 {
        let id = n.to_string();
        assert!(place(&mut app, "cue", Point::new(0., 0.53)));
        assert!(place(&mut app, &id, Point::new(0., 0.60)));
        assert!(app.world_mut().resource_mut::<Session>().shoot(shot));
        finish_shot(&mut app);
        let sim = app.world().resource::<SimState>();
        assert!(sim.balls[&id].pocketed);
        assert_eq!(sim.balls.values().filter(|b| b.pocketed).count(), n);
    }
    // Play on with only the white, then re-use every target in the same session.
    assert!(app.world_mut().resource_mut::<Session>().shoot(shot));
    finish_shot(&mut app);
    assert_eq!(
        app.world().resource::<SimState>().balls["cue"].position,
        Point::default()
    );
    assert!(shuffle(&mut app));
    assert_eq!(
        app.world().resource::<SimState>().balls["cue"].position,
        Point::default()
    );
    shoot(&mut app, 0.1);
    finish_shot(&mut app);
    assert!(
        app.world()
            .resource::<SimState>()
            .balls
            .values()
            .all(|b| !b.pocketed)
    );
    assert_eq!(app.world().resource::<Session>().generation(), 0);
}

#[derive(Clone, Default)]
struct CountBanks(Arc<Mutex<Vec<usize>>>);

impl RuleSet for CountBanks {
    fn adjudicate(&mut self, _: &Setup, report: &ShotReport) -> Ruling {
        let count = report
            .facts
            .iter()
            .filter(|f| matches!(f.kind, FactKind::RailContact { .. }))
            .count();
        self.0.lock().unwrap().push(count);
        Ruling::AwaitReset
    }
}

#[test]
fn extra_balls_alternate_cloth_and_custom_rules_use_the_public_session() {
    let rules = CountBanks::default();
    let mut app = host(three_ball_catalog(), rules.clone(), 4);
    let mut durations = Vec::new();
    for index in 0..2 {
        assert!(app.world_mut().resource_mut::<Session>().select(index));
        app.update();
        assert_eq!(app.world().resource::<SimState>().balls.len(), 3);
        let shot = shoot(&mut app, 1.2);
        let report = finish_shot(&mut app);
        durations.push(report.facts.last().unwrap().tick);
        let mut session = app.world_mut().resource_mut::<Session>();
        assert_eq!(session.phase(), SessionPhase::AwaitReset);
        assert!(!session.shoot(shot));
    }
    let counts = rules.0.lock().unwrap();
    assert_eq!(counts.len(), 2);
    assert!(counts.iter().all(|&n| n > 0));
    assert!(
        durations[1] < durations[0],
        "higher rolling resistance must shorten this shot"
    );
}

#[test]
fn tuning_preserves_the_layout_and_only_changes_following_strokes() {
    let mut app = host(three_ball_catalog(), TrainingRules, 4);
    let mut session = app.world_mut().resource_mut::<Session>();
    let original = session.original_cloth();
    let mut dead = original.clone();
    dead.rail_restitution = 0.40;
    let generation = session.generation();
    assert!(session.set_cloth(dead.clone()));
    assert_eq!(session.generation(), generation);
    assert_eq!(session.original_cloth(), original);
    app.update();
    shoot(&mut app, 2.);
    assert!(
        !app.world_mut()
            .resource_mut::<Session>()
            .set_cloth(original.clone())
    );
    let first = finish_shot(&mut app);
    let before = app.world().resource::<SimState>().balls["white"].clone();
    let mut session = app.world_mut().resource_mut::<Session>();
    assert!(session.set_cloth(original));
    assert_eq!(session.last_report(), Some(&first));
    app.update();
    let after = &app.world().resource::<SimState>().balls["white"];
    assert_eq!(before.position, after.position);
    assert_eq!(before.rotation, after.rotation);

    // Same starting pose, no reset between changing calibration and shooting.
    app.world_mut().resource_mut::<Session>().reset();
    app.update();
    shoot(&mut app, 2.);
    let second = finish_shot(&mut app);
    let [in_soft, out_soft] = first.first_cue_rail_mps.unwrap();
    let [in_default, out_default] = second.first_cue_rail_mps.unwrap();
    println!(
        "2 m/s bank with soft rail: {in_soft:.3} -> {out_soft:.3} m/s, path {:.3} m",
        first.cue_path_m
    );
    println!(
        "2 m/s bank with default rail: {in_default:.3} -> {out_default:.3} m/s, path {:.3} m",
        second.cue_path_m
    );
    let hit = second
        .impacts
        .iter()
        .find(|hit| hit.ball == "white" && matches!(hit.kind, billiards_sim::ImpactKind::Cushion))
        .unwrap();
    assert_eq!(
        [in_default, out_default],
        [hit.incoming.length(), hit.outgoing.length()]
    );
    assert_eq!(in_soft, in_default);
    assert!(0.0 < out_soft && out_soft < out_default && out_default < in_default);
    assert!(first.cue_path_m < second.cue_path_m);
    let end = app.world().resource::<SimState>().balls["white"].position;
    assert!((before.position - end).length() > 0.05);
    assert_ne!(first.facts, second.facts);
    app.world_mut().resource_mut::<Session>().reset();
    app.update();
    assert!(app.world_mut().resource_mut::<Session>().set_cloth(dead));
    shoot(&mut app, 2.);
    assert_eq!(finish_shot(&mut app), first);
}

#[test]
fn full_tv_rack_breaks_and_settles_without_losing_a_ball() {
    let mut app = host(catalog(), TrainingRules, 8);
    shoot(&mut app, 4.5);
    let report = finish_shot(&mut app);
    let contacts = report
        .facts
        .iter()
        .filter(|f| matches!(f.kind, FactKind::BallContact { .. }))
        .count();
    assert!(contacts >= 15, "only {contacts} contacts across the rack");
    let sim = app.world().resource::<SimState>();
    assert_eq!(sim.balls.len(), 16);
    for ball in sim.balls.values() {
        assert_eq!(ball.velocity, Point::default());
        assert_eq!(ball.angular_velocity, [0.; 3]);
        assert!(ball.position.x.abs() < 1.35 && ball.position.z.abs() < 0.72);
    }
}

#[test]
fn moving_the_cue_or_rejecting_an_edit_keeps_the_template_until_settled() {
    let mut app = host(catalog(), TrainingRules, 1);
    let paper = |app: &App| app.world().resource::<Session>().rack_template();
    let eight = app.world().resource::<SimState>().balls["8"].position;
    assert_eq!(paper(&app), Some(Rack::ChineseEight));
    assert!(place(&mut app, "cue", Point::new(-0.62, 0.04)));
    assert!(!place(&mut app, "2", eight));
    assert!(place(&mut app, "8", eight));
    assert_eq!(paper(&app), Some(Rack::ChineseEight));
    let shot = ShotCommand::centered(Point::new(1., 0.), 0.3);
    assert!(
        app.world_mut()
            .resource_mut::<Session>()
            .shoot_after_ticks(shot, 3)
    );
    for _ in 0..12 {
        app.update();
        assert_eq!(paper(&app), Some(Rack::ChineseEight));
    }
    finish_shot(&mut app);
    assert_eq!(paper(&app), None);
    app.world_mut().resource_mut::<Session>().reset();
    app.update();
    assert_eq!(paper(&app), Some(Rack::ChineseEight));
    assert!(place(&mut app, "8", Point::default()));
    assert_eq!(paper(&app), None);
}

#[test]
fn centered_breaks_reach_both_second_row_balls_across_number_draws() {
    let mut app = host(catalog(), TrainingRules, 1);
    let mut scored = 0;
    for _ in 0..16 {
        let world = app.world_mut();
        assert!(world.resource_mut::<Session>().rerack(Rack::ChineseEight));
        let rack = &world.resource::<Session>().setup().practice.balls;
        let second = [rack[2].id.clone(), rack[3].id.clone()];
        shoot(&mut app, 11.);
        // Watch just the opening spread, excluding later incidental pots.
        for _ in 0..312 {
            app.world_mut().run_schedule(FixedUpdate);
        }
        let mut session = app.world_mut().resource_mut::<Session>();
        let report = session.active_report().unwrap();
        for id in &second {
            assert!(report.facts.iter().any(|fact| {
                matches!(&fact.kind, FactKind::BallContact { first, second }
                    if first == id || second == id)
            }));
        }
        let made = report.facts.iter().any(|fact| {
            matches!(&fact.kind, FactKind::Pocketed { ball, pocket }
                if second.contains(ball) && matches!(pocket.as_str(), "pocket-north-middle" | "pocket-south-middle"))
        });
        scored += usize::from(made);
        session.reset();
        app.world_mut().run_schedule(FixedUpdate);
    }
    println!("{scored}/16 second-row side-pocket pots");
}

#[test]
fn retry_restores_the_same_random_rack_and_motion_including_banks() {
    let mut app = host(catalog(), TrainingRules, 1);
    let world = app.world();
    let original = world.resource::<Session>().setup().practice.clone();
    let saved = world
        .resource::<Session>()
        .practice_snapshot(world.resource::<SimState>())
        .unwrap();
    let run = |app: &mut App| {
        shoot(app, 11.);
        let mut frames = Vec::new();
        for _ in 0..6000 {
            app.world_mut().run_schedule(FixedUpdate);
            let sim = app.world().resource::<SimState>();
            let frame = sim
                .balls
                .values()
                .map(|b| {
                    (
                        b.position,
                        b.velocity,
                        b.angular_velocity,
                        b.rotation,
                        b.pocketed,
                        b.out_of_bounds,
                        b.height,
                        b.vertical_speed,
                        b.support,
                    )
                })
                .collect::<Vec<_>>();
            frames.push(frame);
            if !sim.moving {
                return frames;
            }
        }
        panic!("break did not settle");
    };
    let initial = run(&mut app);
    assert_eq!(app.world().resource::<Session>().rack_template(), None);
    assert!(
        app.world_mut()
            .resource_mut::<Session>()
            .rerack(Rack::ChineseEight)
    );
    app.update();
    let mut session = app.world_mut().resource_mut::<Session>();
    assert_ne!(session.setup().practice, original);
    assert!(session.restore_practice(&saved));
    assert_eq!(session.setup().practice, original);
    assert_eq!(session.rack_template(), Some(Rack::ChineseEight));
    app.update();
    let repeated = run(&mut app);
    for (tick, (a, b)) in initial.iter().zip(&repeated).enumerate() {
        for (i, (one, two)) in a.iter().zip(b).enumerate() {
            assert_eq!(
                one,
                two,
                "different motion on tick {}, ball index {i}",
                tick + 1
            );
        }
    }
    assert_eq!(initial.len(), repeated.len());
}

#[test]
fn breaking_a_tight_rack_transfers_energy_across_the_table() {
    use std::collections::BTreeSet;
    // Retain an exactly symmetric reference for the coupled collision solver.
    let setup = catalog().setup(0).unwrap();
    let table = setup.table.clone();
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    // Include gravitational potential, vertical motion and any contact
    // spring still compressed across a step boundary.
    let energy = |sim: &SimState| 2. * sim.mechanical_energy_j(&table) as f32 / table.ball_mass_kg;
    for (speed, angle) in [
        (4.5, 0_f32),
        (8.5, 0.),
        (11., 0.),
        (12., 0.),
        (11., -0.5),
        (11., 0.5),
    ] {
        let mut control = app.world_mut().resource_mut::<SimControl>();
        control.reset(setup.clone());
        let direction = Point::new(1., angle.to_radians().tan());
        control.strike(ShotCommand::centered(direction, speed));
        let mut crossed = BTreeSet::new();
        let mut previous_energy = 0.;
        let mut first = None;
        let mut retained = 0.;
        let mut path = 0.;
        for tick in 1..=6000 {
            app.world_mut().run_schedule(FixedUpdate);
            let sim = app.world().resource::<SimState>();
            let now = energy(sim);
            assert!(now <= speed * speed * 1.001, "energy gain at {tick}");
            if sim
                .facts
                .iter()
                .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
            {
                first.get_or_insert((tick, previous_energy));
            }
            if let Some((impact, before)) = first
                && tick == impact + 2
            {
                retained = now / before;
                // No rail is reachable yet. The impulse must reach both
                // rear corners without a bias from ball numbering.
                if angle == 0. {
                    let (a, b) = (sim.balls["7"].velocity, sim.balls["9"].velocity);
                    assert!(
                        a.x > 0.3 * speed && a.z < -0.1 * speed,
                        "{speed}: {a:?} {b:?} retained={retained}"
                    );
                    assert!((a.x - b.x).abs() < 0.001 && (a.z + b.z).abs() < 0.001);
                }
            }
            previous_energy = now;
            for (id, ball) in &sim.balls {
                if id != "cue" && !ball.removed() {
                    path += (ball.position - ball.previous_position).length();
                    if ball.position.x < 0. {
                        crossed.insert(id.clone());
                    }
                }
            }
            if !sim.moving {
                break;
            }
        }
        let sim = app.world().resource::<SimState>();
        let spread = sim
            .balls
            .iter()
            .filter(|(id, b)| {
                id.as_str() != "cue"
                    && (b.pocketed || (b.position - Point::new(0.734, 0.)).length() > 0.25)
            })
            .count();
        println!(
            "{speed} m/s {angle}°: {:.1}% energy, {path:.2} m object travel, {} crossed centre, {spread}/15 outside rack",
            retained * 100.,
            crossed.len()
        );
        assert!(!sim.moving && (0.60..0.95).contains(&retained));
        if speed >= 8.5 {
            assert!(crossed.len() >= 4 && spread >= 10 && path > 20.);
        } else {
            assert!(!crossed.is_empty() && path > 9.);
        }
    }
}

#[test]
fn opening_presets_replace_the_whole_set_and_only_shuffle_active_balls() {
    let mut app = host(catalog(), TrainingRules, 4);
    let original = app.world().resource::<Session>().setup().clone();
    let mut tuned = original.cloth.clone();
    tuned.roll_friction = 0.012;
    assert!(
        app.world_mut()
            .resource_mut::<Session>()
            .set_cloth(tuned.clone())
    );
    for (rack, widths, center) in [
        (Rack::Nine, &[1, 2, 3, 2, 1][..], "9"),
        (Rack::Six, &[1, 2, 3], "9"),
        (Rack::Four, &[1, 2, 1], "9"),
        (Rack::ChineseEight, &[1, 2, 3, 4, 5], "8"),
    ] {
        let mut session = app.world_mut().resource_mut::<Session>();
        assert!(session.rerack(rack));
        assert!(!session.rerack(rack));
        assert!(session.reset_pending());
        assert_eq!(session.current_rack(), Some(rack));
        assert_eq!(session.setup().cloth, tuned);
        assert_eq!(session.setup().practice.aim, Point::new(1., 0.));
        app.update();
        let sim = app.world().resource::<SimState>();
        let count = widths.iter().sum::<usize>();
        assert_eq!(sim.balls.len(), count + 1);
        assert!(sim.returns.is_empty());
        assert_eq!(
            sim.balls["cue"].position,
            original.practice.cue_ball().position
        );
        let foot = original.table.length_m / 4.;
        let apex = &app.world().resource::<Session>().setup().practice.balls[1].id;
        assert_eq!(sim.balls[apex].position, Point::new(foot, 0.));
        let mut rows = vec![0; widths.len()];
        let diameter = original.table.ball_radius_m * 2.;
        let numbers = match rack {
            Rack::Six => vec![1, 2, 3, 4, 5, 9],
            Rack::Four => vec![1, 2, 3, 9],
            _ => (1..=count).collect(),
        };
        for n in numbers {
            let id = n.to_string();
            let at = sim.balls[&id].position;
            assert!(sim.can_place(&id, at));
            let i = ((at.x - foot) / (diameter * 0.866)).round() as usize;
            rows[i] += 1;
            if &id != apex {
                assert!(sim.balls.values().any(|b| {
                    b.position.x < at.x && (at - b.position).length() < diameter + 0.0002
                }));
            }
        }
        assert_eq!(rows, widths);
        assert_eq!(sim.balls[center].position.z, 0.);
        assert!((sim.balls[center].position.x - foot - diameter * 3_f32.sqrt()).abs() < 0.0004);
        let paper = (rack != Rack::Four).then_some(rack);
        assert_eq!(app.world().resource::<Session>().rack_template(), paper);
        assert!(shuffle(&mut app));
        assert_eq!(app.world().resource::<Session>().rack_template(), None);
        app.update();
        assert_eq!(app.world().resource::<SimState>().balls.len(), count + 1);
        assert!(app.world_mut().resource_mut::<Session>().rerack(rack));
        app.update();
        let session = app.world().resource::<Session>();
        let apex = &session.setup().practice.balls[1].id;
        assert_eq!(
            app.world().resource::<SimState>().balls[apex].position,
            Point::new(foot, 0.)
        );
        assert_eq!(session.rack_template(), paper);
    }
    let mut drill = host(three_ball_catalog(), TrainingRules, 4);
    let mut session = drill.world_mut().resource_mut::<Session>();
    assert_eq!(session.current_rack(), None);
    assert!(!session.rerack(Rack::Nine));
    assert!(!session.rerack(Rack::SnakeHorizontal));
}

#[test]
fn snake_racks_restore_all_fifteen_balls_and_aim_through_one_at_the_upper_left_corner() {
    let mut app = host(catalog(), TrainingRules, 4);
    let table = app.world().resource::<Session>().setup().table.clone();
    let [a, b] = table.geometry().pockets[0].mouth;
    let pocket = (a + b) * 0.5;
    assert!(pocket.x < 0. && pocket.z < 0.);
    // Start from a subset to exercise restoring omitted numbers as well.
    assert!(app.world_mut().resource_mut::<Session>().rerack(Rack::Four));
    app.update();
    for (rack, pitch) in [
        (Rack::SnakeHorizontal, Point::new(0.15875, 0.)),
        (Rack::SnakeVertical, Point::new(0., 0.079375)),
    ] {
        assert!(app.world_mut().resource_mut::<Session>().rerack(rack));
        app.update();
        let session = app.world().resource::<Session>();
        let practice = session.setup().practice.clone();
        assert_eq!(session.current_rack(), Some(rack));
        assert_eq!(session.rack_template(), None);
        let sim = app.world().resource::<SimState>();
        assert_eq!(sim.balls.len(), 16);
        assert!(sim.returns.is_empty() && !sim.moving);
        for n in 1..=15 {
            let id = n.to_string();
            let at = sim.balls[&id].position;
            assert!((at - pitch * (n as f32 - 8.)).length() < 1e-6);
            assert!(sim.can_place(&id, at));
        }
        let first = sim.balls["1"].position;
        let cue = sim.balls["cue"].position;
        assert!(sim.can_place("cue", cue));
        assert!((cue + practice.aim * (table.width_m / 4.) - first).length() < 1e-6);
        assert!((first + practice.aim * (pocket - first).length() - pocket).length() < 1e-6);

        shoot(&mut app, 2.);
        assert!(!app.world_mut().resource_mut::<Session>().rerack(rack));
        let report = finish_shot(&mut app);
        assert!(matches!(
            &report.facts[0].kind, FactKind::BallContact { first, second }
            if (first == "cue" && second == "1") || (first == "1" && second == "cue")
        ));
        assert!(shuffle(&mut app));
        assert!(app.world_mut().resource_mut::<Session>().rerack(rack));
        app.update();
        assert_eq!(app.world().resource::<Session>().setup().practice, practice);
        let sim = app.world().resource::<SimState>();
        for ball in &practice.balls {
            assert_eq!(sim.balls[&ball.id].position, ball.position);
        }
    }
}

#[test]
fn full_power_breaks_hit_every_opening_rack_and_settle_before_the_next_rerack() {
    let mut app = host(catalog(), TrainingRules, 8);
    for rack in Rack::ALL.into_iter().filter(|rack| !rack.is_practice()) {
        assert!(app.world_mut().resource_mut::<Session>().rerack(rack));
        app.update();
        let count = app.world().resource::<SimState>().balls.len();
        let speed = app
            .world()
            .resource::<Session>()
            .setup()
            .cloth
            .max_speed_mps;
        let shot = shoot(&mut app, speed);
        assert!(!app.world_mut().resource_mut::<Session>().rerack(Rack::Four));
        app.update();
        assert_eq!(
            app.world().resource::<Session>().rack_template(),
            (rack != Rack::Four).then_some(rack)
        );
        let setup = app.world().resource::<Session>().setup();
        let launch =
            billiards_sim::launch_velocity(shot, setup.table.ball_radius_m, &setup.cloth).unwrap();
        let cue = &app.world().resource::<SimState>().balls["cue"];
        assert!((cue.velocity.x - launch.linear.x).abs() < 1e-4);
        assert!(cue.vertical_speed > 0. && cue.height > 0.);
        let report = finish_shot(&mut app);
        assert!(
            report
                .impacts
                .windows(2)
                .all(|p| p[0].time_secs() <= p[1].time_secs())
        );
        assert_eq!(app.world().resource::<Session>().rack_template(), None);
        assert_eq!(report.command, shot);
        let contacts = report
            .facts
            .iter()
            .filter(|f| matches!(f.kind, FactKind::BallContact { .. }))
            .count();
        let sim = app.world().resource::<SimState>();
        let spread = sim
            .balls
            .values()
            .filter(|b| b.pocketed || (b.position - Point::new(0.735, 0.)).length() > 0.25)
            .count();
        println!(
            "{rack:?}: {contacts} contacts, {spread}/{count} outside the rack area, {} potted",
            sim.returns.len()
        );
        assert!(contacts >= count - 1 && spread >= count / 2);
        assert_eq!(sim.balls.len(), count);
        assert!(sim.balls.values().all(|b| {
            b.velocity == Point::default()
                && b.angular_velocity == [0.; 3]
                && b.position.x.abs() < 1.35
                && b.position.z.abs() < 0.72
        }));
    }
}

#[test]
fn flying_off_the_table_respawns_only_the_cue_and_never_awards_a_pot() {
    let run = |steps| {
        let mut app = host(catalog(), TrainingRules, steps);
        assert!(place(&mut app, "cue", Point::new(0.4, 0.335)));
        let shot = ShotCommand {
            elevation_rad: 30_f32.to_radians(),
            ..ShotCommand::centered(Point::new(0., 1.), 4.5)
        };
        assert!(app.world_mut().resource_mut::<Session>().shoot(shot));
        let report = finish_shot(&mut app);
        assert!(matches!(report.facts.as_slice(),[out,settled]
            if matches!(&out.kind,FactKind::OutOfBounds{ball} if ball=="cue") &&
            matches!(settled.kind,FactKind::Settled)));
        assert!(
            report
                .impacts
                .windows(2)
                .all(|hits| hits[0].time_secs() <= hits[1].time_secs())
        );
        assert_eq!(
            app.world().resource::<Session>().phase(),
            SessionPhase::Ready
        );
        let state = app.world().resource::<SimState>();
        assert!(state.returns.is_empty() && !state.balls["cue"].removed());
        let white = &state.balls["cue"];
        assert!(white.height == 0. && white.speed() == 0.);
        assert!(white.position.z.abs() < 0.6);
        assert!(
            app.world_mut()
                .resource_mut::<Session>()
                .shoot(ShotCommand::centered(Point::new(1., 0.), 0.25))
        );
        app.update();
        assert!(app.world().resource::<SimState>().balls["cue"].speed() > 0.);
        report
    };
    assert_eq!(run(1), run(9));
}

#[test]
fn an_object_knocked_over_the_cushion_stays_available_for_placement() {
    let mut app = host(catalog(), TrainingRules, 6);
    // A downward blow on a supported object no longer rebounds off the
    // bed. Use a grippy set of balls and draw to give it an upward impulse.
    let mut session = app.world_mut().resource_mut::<Session>();
    let mut cloth = session.setup().cloth.clone();
    cloth.ball_friction_scale = 2.;
    assert!(session.set_cloth(cloth));
    assert!(place(&mut app, "cue", Point::new(0.4, 0.2)));
    assert!(place(&mut app, "1", Point::new(0.4, 0.3)));
    let shot = ShotCommand {
        tip: CueTipOffset {
            side: 0.,
            height: -0.09,
        },
        elevation_rad: 0.,
        ..ShotCommand::centered(Point::new(0., 1.), 12.)
    };
    assert!(app.world_mut().resource_mut::<Session>().shoot(shot));
    let report = finish_shot(&mut app);
    let target = &app.world().resource::<SimState>().balls["1"];
    assert!(
        target.out_of_bounds && !target.pocketed && target.speed() == 0.,
        "{target:?}"
    );
    assert_eq!(
        report
            .facts
            .iter()
            .filter(|f| matches!(&f.kind,FactKind::OutOfBounds{ball} if ball=="1"))
            .count(),
        1
    );
    assert!(app.world().resource::<SimState>().poses("1").is_none());
    assert!(place(&mut app, "1", Point::new(-0.5, 0.25)));
    app.update();
    let sim = app.world().resource::<SimState>();
    assert!(!sim.balls["1"].removed());
    assert_eq!(sim.balls["1"].height, 0.);
    assert!(sim.poses("1").is_some());
}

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
    GamePlugin, RuleSet, Ruling, Session, SessionPhase, ShotReport, TrainingRules,
};
use billiards_sim::SimState;

fn catalog() -> Catalog {
    Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron")).unwrap()
}

fn host<R: RuleSet + Clone>(catalog: Catalog, rules: R, steps_per_frame: u32) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(GamePlugin::new(catalog).with_rules(rules))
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
            world.resource::<Session>().place_ball(&mut sim, id, at)
        })
}

fn shuffle(app: &mut App) -> bool {
    app.world_mut()
        .resource_scope(|world, mut sim: Mut<SimState>| {
            world.resource::<Session>().shuffle_objects(&mut sim)
        })
}

fn skip_spin(app: &mut App) -> bool {
    app.world_mut()
        .resource_scope(|world, mut sim: Mut<SimState>| {
            world.resource::<Session>().skip_spin(&mut sim)
        })
}

#[test]
fn invalid_offsets_and_squirt_are_rejected_before_queueing() {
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
        tip: CueTipOffset {
            side: 0.48,
            height: -0.12,
        },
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

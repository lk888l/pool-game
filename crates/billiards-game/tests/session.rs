use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use bevy::{prelude::*, time::TimeUpdateStrategy};
use billiards_domain::{BallRole, BallSpec, Catalog, FactKind, Point, Setup, ShotCommand};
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
    let shot = ShotCommand {
        direction: session.setup().practice.aim,
        speed_mps: speed,
    };
    assert!(session.shoot(shot));
    assert!(
        !session.shoot(shot),
        "only one command may be accepted per stroke"
    );
    shot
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
fn pocketing_the_cue_waits_for_reset_then_restores_a_playable_session() {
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
    let mut session = app.world_mut().resource_mut::<Session>();
    assert_eq!(session.phase(), SessionPhase::AwaitReset);
    assert!(!session.shoot(shot));
    session.reset();
    app.update();
    assert!(!app.world().resource::<SimState>().balls["white"].pocketed);
    let shot = ShotCommand {
        speed_mps: 0.05,
        ..shot
    };
    assert!(app.world_mut().resource_mut::<Session>().shoot(shot));
    finish_shot(&mut app);
    assert_eq!(
        app.world().resource::<Session>().phase(),
        SessionPhase::Ready
    );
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
    let mut app = host(catalog(), TrainingRules, 4);
    let mut session = app.world_mut().resource_mut::<Session>();
    assert!(session.select(2));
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
    let before = app.world().resource::<SimState>().balls["cue"].clone();
    let mut session = app.world_mut().resource_mut::<Session>();
    assert!(session.set_cloth(original));
    assert_eq!(session.last_report(), Some(&first));
    app.update();
    let after = &app.world().resource::<SimState>().balls["cue"];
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
    let end = app.world().resource::<SimState>().balls["cue"].position;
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
    assert!(app.world_mut().resource_mut::<Session>().select(3));
    app.update();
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

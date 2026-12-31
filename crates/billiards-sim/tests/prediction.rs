use std::path::Path;

use bevy::prelude::*;
use billiards_domain::{Catalog, CueTipOffset, Point, Setup, ShotCommand};
use billiards_sim::{
    SimControl, SimState, SimulationPlugin,
    prediction::{Paths, Predictor, Scope},
};

fn opening() -> Setup {
    Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
        .unwrap()
        .setup(0)
        .unwrap()
}

fn table(positions: &[(f32, f32)]) -> Setup {
    let mut setup = opening();
    setup.practice.balls.truncate(positions.len());
    for (ball, &(x, z)) in setup.practice.balls.iter_mut().zip(positions) {
        ball.position = Point::new(x, z);
    }
    setup
}

fn live(setup: &Setup) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    app.world_mut()
        .resource_mut::<SimControl>()
        .reset(setup.clone());
    app.world_mut().run_schedule(FixedUpdate);
    app
}

fn preview(app: &App, setup: &Setup, shot: ShotCommand, scope: Scope) -> Paths {
    let layout = app.world().resource::<SimState>().resting_layout().unwrap();
    Predictor::default()
        .predict(setup.clone(), layout, shot, scope, || false)
        .unwrap()
}

fn straight() -> ShotCommand {
    ShotCommand::centered(Point::new(1., 0.), 3.25)
}

#[test]
fn first_starts_at_contact_and_stops_each_ball_separately() {
    let setup = table(&[(-0.5, 0.), (0., 0.024)]);
    let app = live(&setup);
    let first = preview(&app, &setup, straight(), Scope::First);
    let all = preview(&app, &setup, straight(), Scope::All);
    let cue = &first["cue"];
    let object = &first["1"];
    assert_eq!(first.len(), 2);
    assert_eq!(all["cue"][0], Vec3::new(-0.5, 0., 0.));
    assert_eq!(object[0], Vec3::new(0., 0., 0.024));
    assert!((cue[0].distance(object[0]) - 2. * setup.table.ball_radius_m).abs() < 1e-5);
    assert!(cue[0].x < 0. && cue[0].x > -0.06);
    assert!(cue.last().unwrap().z < -0.5);
    assert!(object.last().unwrap().x > 1.);
    for (id, points) in &first {
        let path = &all[id];
        let end = path
            .iter()
            .position(|p| p == points.last().unwrap())
            .unwrap();
        assert!(end + 1 < path.len(), "missing rebound for {id}");
        assert_eq!(&path[end + 1 - points.len()..=end], points);
    }
}

#[test]
fn miss_shows_only_the_incoming_ball_in_all_mode() {
    let setup = table(&[(0., -0.18), (-1., 0.4)]);
    let app = live(&setup);
    let shot = ShotCommand::centered(Point::new(0., 1.), 3.25);
    assert!(preview(&app, &setup, shot, Scope::First).is_empty());
    let paths = preview(&app, &setup, shot, Scope::All);
    assert_eq!(paths.len(), 1);
    let last = paths["cue"].last().unwrap();
    assert!(last.z > 0.58 && last.y > -0.03, "{last:?}");
}

#[test]
fn next_ball_stops_first_segment_but_continues_the_chain_in_all_mode() {
    let setup = table(&[(-0.42, -0.1), (0., -0.1), (0.34, -0.1)]);
    let app = live(&setup);
    let first = preview(&app, &setup, straight(), Scope::First);
    let all = preview(&app, &setup, straight(), Scope::All);
    assert!(!first.contains_key("10"));
    let last = first["1"].last().unwrap();
    assert!((last.x - (0.34 - 2. * setup.table.ball_radius_m)).abs() < 1e-5);
    assert!(all["10"].iter().any(|p| p.x > 1.1));
}

#[test]
fn draw_keeps_the_reversal_and_uses_the_edited_table() {
    let setup = table(&[(-0.75, 0.), (0.82, 0.)]);
    let mut app = live(&setup);
    {
        let mut state = app.world_mut().resource_mut::<SimState>();
        assert!(state.place_ball("cue", Point::new(-0.21, -0.1)));
        assert!(state.place_ball("1", Point::new(-0.07, -0.1)));
    }
    let shot = ShotCommand {
        tip: CueTipOffset {
            side: 0.,
            height: -0.48,
        },
        speed_mps: 2.75,
        ..straight()
    };
    let first = preview(&app, &setup, shot, Scope::First);
    let all = preview(&app, &setup, shot, Scope::All);
    assert_eq!(all["cue"][0], Vec3::new(-0.21, 0., -0.1));
    assert_eq!(first["1"][0], Vec3::new(-0.07, 0., -0.1));
    let cue = &first["cue"];
    assert!(cue.iter().any(|p| p.x > cue[0].x));
    assert!(cue.last().unwrap().x < cue[0].x - 0.2);
    compare_live(&mut app, shot, &all);
}

#[test]
fn a_bank_before_the_first_ball_is_only_in_the_all_paths() {
    let setup = table(&[(0.81, -0.25), (0.19, -0.25)]);
    let mut app = live(&setup);
    let first = preview(&app, &setup, straight(), Scope::First);
    let all = preview(&app, &setup, straight(), Scope::All);
    assert!(all["cue"].iter().any(|p| p.x > 1.2));
    assert!(first["cue"][0].x < 0.26);
    assert!(first["1"].last().unwrap().x < 0.);
    compare_live(&mut app, straight(), &all);
}

#[test]
fn cancelled_preview_can_be_reused_and_matches_live_break() {
    let setup = opening();
    let mut app = live(&setup);
    let shot = ShotCommand::centered(Point::new(1., 0.), 6.);
    let layout = app.world().resource::<SimState>().resting_layout().unwrap();
    let mut predictor = Predictor::default();
    let ticks = std::cell::Cell::new(0);
    let cancelled = predictor.predict(setup.clone(), layout.clone(), shot, Scope::All, || {
        ticks.set(ticks.get() + 1);
        ticks.get() == 57
    });
    assert!(cancelled.is_none());
    let all = predictor
        .predict(setup, layout, shot, Scope::All, || false)
        .unwrap();
    assert_eq!(all.len(), 16);
    compare_live(&mut app, shot, &all);
}

#[test]
fn elevated_spin_and_pocket_capture_match_live_without_following_the_tray() {
    let setup = table(&[(0., -0.24), (0., 0.16)]);
    let mut app = live(&setup);
    let shot = ShotCommand {
        tip: CueTipOffset {
            side: 0.,
            height: -0.38,
        },
        tip_grip: 0.91,
        elevation_rad: 0.24,
        ..ShotCommand::centered(Point::new(0., 1.), 3.25)
    };
    let all = preview(&app, &setup, shot, Scope::All);
    assert!(all["cue"].iter().any(|p| p.y > 0.));
    assert!(all["1"].last().unwrap().z > 0.58);
    compare_live(&mut app, shot, &all);
    assert!(app.world().resource::<SimState>().balls["1"].pocketed);
}

// Match every real tick in sequence, allowing extra samples at sub-tick contacts.
fn compare_live(app: &mut App, shot: ShotCommand, paths: &Paths) {
    assert!(!app.world().resource::<SimState>().moving);
    let mut cursors = std::collections::BTreeMap::new();
    app.world_mut()
        .resource_mut::<SimControl>()
        .strike(shot.normalized().unwrap());
    for tick in 1..=7200 {
        app.world_mut().run_schedule(FixedUpdate);
        let state = app.world().resource::<SimState>();
        for (id, path) in paths {
            let b = &state.balls[id];
            let p = Vec3::new(b.position.x, b.height, b.position.z);
            let index = cursors.entry(id).or_insert(0);
            while *index + 1 < path.len() && p.distance(path[*index]) > 1e-5 {
                *index += 1;
            }
            assert!(
                p.distance(path[*index]) <= 1e-5,
                "{id} at tick {tick}: {p:?}"
            );
        }
        if !state.moving {
            for (id, path) in paths {
                let b = &state.balls[id];
                let p = Vec3::new(b.position.x, b.height, b.position.z);
                assert!(path.last().unwrap().distance(p) <= 1e-5, "{id}");
            }
            return;
        }
    }
    panic!("live shot did not settle");
}

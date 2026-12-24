//! Headless, reproducible breaks. Optional arguments: sample count, a player
//! profile path, and --compare for the simple two/three/four tight-row controls.
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::Path,
};

use bevy::prelude::*;
use billiards_domain::{Catalog, ClothSpec, FactKind, Point, Setup, ShotCommand};
use billiards_game::{GamePlugin, Rack, Session, SessionPhase};
use billiards_sim::{SimControl, SimState};

#[derive(serde::Deserialize)]
struct Profile {
    cloths: BTreeMap<String, ClothSpec>,
}

// For the controls, each loose row has its own 0.1 mm band behind the
// preceding one. This guarantees non-overlap even at the extreme draws.
fn control(mut setup: Setup, tight: usize, rng: &mut fastrand::Rng) -> Setup {
    let pitch = Rack::pitch(&setup.table);
    for row in tight..5 {
        let start = 1 + row * (row + 1) / 2;
        let x = setup.table.length_m * 0.25 + row as f32 * pitch * 3_f32.sqrt() * 0.5;
        for ball in &mut setup.practice.balls[start..=start + row] {
            let um = 100 * (row - tight) + rng.usize(0..=100);
            ball.position.x = ((x * 1e6).round() + um as f32) / 1e6;
        }
    }
    setup.practice.validate(&setup.table).unwrap();
    setup
}

fn run(catalog: &Catalog, n: usize, cloth: &ClothSpec, tight: Option<usize>, vary: bool) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        GamePlugin::new(catalog.clone()).with_rack_seed(20261224),
    ));
    app.finish();
    app.cleanup();
    app.update();
    let world = app.world_mut();
    world.run_schedule(FixedUpdate);
    assert!(world.resource_mut::<Session>().set_cloth(cloth.clone()));
    let table = world.resource::<Session>().setup().table.clone();
    let mut shots = fastrand::Rng::with_seed(3764);
    let mut gaps = fastrand::Rng::with_seed(8247);
    let mut pots = [0; 3];
    let mut scratches = 0;
    let mut layouts = BTreeSet::new();
    for i in 0..n {
        if i != 0 {
            assert!(world.resource_mut::<Session>().rerack(Rack::ChineseEight));
            world.run_schedule(FixedUpdate);
        }
        let setup = world.resource::<Session>().setup();
        let second = [&setup.practice.balls[2], &setup.practice.balls[3]].map(|b| b.id.clone());
        let cue = setup.practice.cue_ball().id.clone();
        if let Some(rows) = tight {
            let test = control(setup.clone(), rows, &mut gaps);
            world.resource_mut::<SimControl>().reset(test);
            world.run_schedule(FixedUpdate);
        }
        let (speed, angle) = if vary {
            (
                shots.u32(1000..=1200) as f32 * 0.01,
                (shots.i32(-100..=100) as f32 * 0.001).to_radians(),
            )
        } else {
            (11., 0.)
        };
        let shot = ShotCommand::centered(Point::new(angle.cos(), angle.sin()), speed);
        assert!(world.resource_mut::<Session>().shoot(shot));
        for _ in 0..6000 {
            world.run_schedule(FixedUpdate);
            let sim = world.resource::<SimState>();
            assert!(
                sim.mechanical_energy_j(&table)
                    <= 0.501 * table.ball_mass_kg as f64 * (speed as f64).powi(2),
                "energy gain on break {i}, tick {}",
                sim.tick()
            );
            if world.resource::<Session>().phase() == SessionPhase::Ready {
                break;
            }
        }
        let session = world.resource::<Session>();
        assert_eq!(session.phase(), SessionPhase::Ready, "unsettled break {i}");
        let report = session.last_report().unwrap();
        let mut potted = 0;
        for fact in &report.facts {
            if let FactKind::Pocketed { ball, pocket } = &fact.kind {
                scratches += usize::from(*ball == cue);
                if second.contains(ball)
                    && matches!(
                        pocket.as_str(),
                        "pocket-north-middle" | "pocket-south-middle"
                    )
                {
                    potted += 1;
                }
            }
        }
        pots[potted] += 1;
        // Ignore identities: a numbering change alone isn't a new spread.
        let mut positions: Vec<_> = world
            .resource::<SimState>()
            .balls
            .iter()
            .filter(|(id, b)| **id != cue && !b.removed())
            .map(|(_, b)| {
                (
                    (b.position.x * 1000.).round() as i32,
                    (b.position.z * 1000.).round() as i32,
                )
            })
            .collect();
        positions.sort_unstable();
        layouts.insert(positions);
    }
    let mode = tight.map_or_else(|| "game".into(), |r| format!("tight-{r}"));
    let input = if vary {
        "10-12m/s +/-0.1deg"
    } else {
        "11m/s straight"
    };
    println!(
        "{mode:8} {input:20} n={n} at_least_one={} both={} scratches={scratches} distinct_spreads={}",
        pots[1] + pots[2],
        pots[2],
        layouts.len()
    );
}

fn main() {
    let mut args = env::args().skip(1).filter(|s| s != "--compare");
    let n = args.next().map_or(100, |s| s.parse::<usize>().unwrap());
    assert!(n > 0);
    let catalog =
        Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
            .unwrap();
    let mut cloth = catalog.setup(0).unwrap().cloth;
    if let Some(path) = args.next() {
        let profile: Profile = ron::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        cloth = profile.cloths[&cloth.id].clone();
    }
    for vary in [false, true] {
        run(&catalog, n, &cloth, None, vary);
        if env::args().any(|s| s == "--compare") {
            for tight in 2..=4 {
                run(&catalog, n, &cloth, Some(tight), vary);
            }
        }
    }
}

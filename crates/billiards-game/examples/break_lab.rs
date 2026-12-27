//! Headless, reproducible breaks. Optional arguments: sample count, a player
//! profile path, --compare for gap controls and --matrix for spin/speed controls.
//! --inspect also traces the first second-row ball of the opening shot.
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::Path,
    time::Instant,
};

use bevy::prelude::*;
use billiards_domain::{Catalog, ClothSpec, CueTipOffset, FactKind, Point, Setup, ShotCommand};
use billiards_game::{GamePlugin, Rack, Session, SessionPhase};
use billiards_sim::{ImpactKind, SimControl, SimState};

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

#[derive(Default)]
struct Timings {
    steps: Vec<u64>,
    wave_peaks: Vec<u64>,
    shots: Vec<u64>,
}

impl Timings {
    fn finish_shot(&mut self, start: usize, first_tick: u64) {
        let steps = &self.steps[start..];
        let first = first_tick as usize - 1;
        // The peak cost around first contact is often lost in the tail of
        // thousands of inexpensive free-rolling steps per shot.
        self.wave_peaks
            .push(*steps[first..=first + 2].iter().max().unwrap());
        self.shots.push(steps.iter().sum());
    }

    fn print(mut self) {
        fn stats(ns: &mut [u64]) -> [f64; 4] {
            ns.sort_unstable();
            let percentile = |p: usize| ns[(ns.len() * p).div_ceil(100) - 1] as f64 * 1e-6;
            [
                ns.iter().sum::<u64>() as f64 / ns.len() as f64 * 1e-6,
                percentile(95),
                percentile(99),
                percentile(100),
            ]
        }
        let over = self
            .steps
            .iter()
            .filter(|&&ns| ns as f64 * billiards_sim::HZ > 1e9)
            .count();
        let [mean, p95, p99, max] = stats(&mut self.steps);
        println!(
            "   fixed_steps={} mean={mean:.4}ms p95={p95:.4}ms p99={p99:.4}ms max={max:.4}ms over_budget={over}",
            self.steps.len()
        );
        for (key, samples) in [("wave", &mut self.wave_peaks), ("shot", &mut self.shots)] {
            let [mean, p95, p99, max] = stats(samples);
            println!(
                "   {key}_mean={mean:.4}ms {key}_p95={p95:.4}ms {key}_p99={p99:.4}ms {key}_max={max:.4}ms"
            );
        }
    }
}

fn run(
    catalog: &Catalog,
    n: usize,
    cloth: &ClothSpec,
    tight: Option<usize>,
    input: Option<(f32, f32, f32)>,
) {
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
    let mut object_pots = 0;
    let mut jaw_contacts = 0;
    let mut intercepted = 0;
    let mut side_projections = Vec::new();
    let mut max_gain = 0_f64;
    let mut layouts = BTreeSet::new();
    let inspect =
        env::args().any(|s| s == "--inspect") && tight.is_none() && input == Some((11., 0., 0.));
    let mut timings = Timings::default();
    let mut energy_ratio = 0.;
    let mut row_speeds = [0.; 2];
    let mut retreat = 0.;
    let mut peak = 0.;
    let mut path = 0.;
    let mut spread = 0;
    for i in 0..n {
        if i != 0 {
            assert!(world.resource_mut::<Session>().rerack(Rack::ChineseEight));
            world.run_schedule(FixedUpdate);
        }
        let setup = world.resource::<Session>().setup();
        let head = setup.practice.balls[1].id.clone();
        let second = [&setup.practice.balls[2], &setup.practice.balls[3]].map(|b| b.id.clone());
        let cue = setup.practice.cue_ball().id.clone();
        if let Some(rows) = tight {
            let mut test = setup.clone();
            if rows == 5 {
                // The catalog stores the unperturbed symmetric opening.
                for (b, s) in test
                    .practice
                    .balls
                    .iter_mut()
                    .zip(catalog.setup(0).unwrap().practice.balls)
                {
                    b.position = s.position;
                }
            } else {
                test = control(test, rows, &mut gaps);
            }
            world.resource_mut::<SimControl>().reset(test);
            world.run_schedule(FixedUpdate);
        }
        let (speed, angle, height, side) = if let Some((speed, height, side)) = input {
            (speed, 0., height, side)
        } else {
            (
                shots.u32(1000..=1200) as f32 * 0.01,
                (shots.i32(-100..=100) as f32 * 0.001).to_radians(),
                0.,
                0.,
            )
        };
        let shot = ShotCommand {
            tip: CueTipOffset { height, side },
            ..ShotCommand::centered(Point::new(angle.cos(), angle.sin()), speed)
        };
        assert!(world.resource_mut::<Session>().shoot(shot));
        let mut first = None;
        let mut previous = 0.;
        let mut apex = 0_f32;
        let shot_start = timings.steps.len();
        for _ in 0..6000 {
            let start = Instant::now();
            world.run_schedule(FixedUpdate);
            timings.steps.push(start.elapsed().as_nanos() as u64);
            let sim = world.resource::<SimState>();
            let energy = sim.mechanical_energy_j(&table);
            assert!(
                energy
                    <= 0.501
                        * table.ball_mass_kg as f64
                        * (speed as f64).powi(2)
                        * (1. + 2.5 * (height * height + side * side) as f64),
                "energy gain on break {i}, tick {}",
                sim.tick()
            );
            let white = &sim.balls[&cue];
            if first.is_none()
                && sim
                    .facts
                    .iter()
                    .any(|f| matches!(f.kind, FactKind::BallContact { .. }))
            {
                first = Some((sim.tick(), previous, white.previous_position.x));
            }
            if let Some((tick, before, start_x)) = first {
                let t = sim.tick() - tick;
                if inspect && i == 0 && (t <= 4 || t <= 312 && t.is_multiple_of(24)) {
                    let b = &sim.balls[&second[0]];
                    println!(
                        "  second ball {} at +{t} ticks: ({:.4},{:.4}), v=({:.4},{:.4})",
                        second[0], b.position.x, b.position.z, b.velocity.x, b.velocity.z
                    );
                }
                if t == 2 {
                    energy_ratio += energy / before;
                    row_speeds[0] += sim.balls[&head].speed();
                    // Project the outgoing line to the side rail, before
                    // curvature and subsequent kisses or jaw contacts.
                    for id in &second {
                        let b = &sim.balls[id];
                        if b.velocity.z * b.position.z > 0. {
                            let t = (0.5 * table.width_m - b.position.z.abs()) / b.velocity.z.abs();
                            side_projections.push(b.position.x + b.velocity.x * t);
                        }
                    }
                    row_speeds[1] +=
                        second.iter().map(|id| sim.balls[id].speed()).sum::<f32>() * 0.5;
                }
                if t <= 48 && !white.removed() {
                    apex = apex.max(white.height);
                }
                if t == 48 {
                    retreat += start_x - white.position.x;
                    peak += apex;
                }
            }
            if sim.tick() > 1 {
                max_gain = max_gain.max(energy - previous);
            }
            previous = energy;
            for (id, b) in &sim.balls {
                if id != &cue && !b.removed() {
                    path += (b.position - b.previous_position).length() as f64;
                }
            }
            if world.resource::<Session>().phase() == SessionPhase::Ready {
                break;
            }
        }
        let (first_tick, _, _) = first.unwrap_or_else(|| panic!("missed the pack at shot {i}"));
        timings.finish_shot(shot_start, first_tick);
        spread += world
            .resource::<SimState>()
            .balls
            .iter()
            .filter(|(id, b)| {
                **id != cue && (b.removed() || (b.position - Point::new(0.734, 0.)).length() > 0.25)
            })
            .count();
        let session = world.resource::<Session>();
        assert_eq!(session.phase(), SessionPhase::Ready, "unsettled break {i}");
        let report = session.last_report().unwrap();
        // Ignore the initial compression wave. The next substantial
        // contact tells whether another ball intercepted this line
        // before a side facing, pocket or cushion could be reached.
        let after_pack = (first_tick + 2) as f64 / billiards_sim::HZ;
        for id in &second {
            let next = report
                .impacts
                .iter()
                .filter(|h| {
                    h.time_secs() > after_pack && h.time_secs() < 1.4 && h.impulse_ns > 0.001
                })
                .filter(|h| {
                    (h.ball == *id
                        && matches!(
                            h.kind,
                            ImpactKind::Ball(_) | ImpactKind::Cushion | ImpactKind::Jaw
                        ))
                        || matches!(&h.kind, ImpactKind::Ball(b) if b == id)
                })
                .min_by(|a, b| a.time_secs().total_cmp(&b.time_secs()));
            if next.is_some_and(|h| matches!(h.kind, ImpactKind::Ball(_))) {
                intercepted += 1;
            }
        }
        jaw_contacts += second
            .iter()
            .filter(|id| {
                report
                    .impacts
                    .iter()
                    .any(|h| h.ball == **id && h.kind == ImpactKind::Jaw && h.time_secs() < 1.4)
            })
            .count();
        if inspect && i == 0 {
            for hit in report.impacts.iter().filter(|h| {
                h.time_secs() < 1.6
                    && (h.ball == second[0]
                        || matches!(&h.kind, ImpactKind::Ball(id) if *id == second[0]))
            }) {
                println!(
                    "  {:.6}s {} {:?} impulse {:.4} Ns x={:.3} z={:.3}",
                    hit.time_secs(),
                    hit.ball,
                    hit.kind,
                    hit.impulse_ns,
                    hit.position.x,
                    hit.position.z
                );
            }
        }
        let mut potted = 0;
        for fact in &report.facts {
            if let FactKind::Pocketed { ball, pocket } = &fact.kind {
                scratches += usize::from(*ball == cue);
                object_pots += usize::from(*ball != cue);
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
    let input = input.map_or_else(
        || "10-12m/s +/-0.1deg".to_owned(),
        |(v, h, s)| format!("{v}m/s h={h} s={s}"),
    );
    println!(
        "{mode:8} {input:20} n={n} at_least_one={} both={} scratches={scratches} distinct_spreads={}",
        pots[1] + pots[2],
        pots[2],
        layouts.len()
    );
    let shots = n as f32;
    side_projections.sort_by(f32::total_cmp);
    if !side_projections.is_empty() {
        let middle = side_projections[side_projections.len() / 2] * 1000.;
        println!(
            "   projected_x_median={middle:.2}mm second_row_jaws={jaw_contacts} intercepted={intercepted} projections={}",
            side_projections.len()
        );
    }
    println!("   object_pots={object_pots} max_step_energy_gain={max_gain:.7}J");
    println!(
        "   energy={:.3}% row1={:.3}m/s row2={:.3}m/s cue_dx_back={:.3}m cue_peak={:.3}mm travel={:.3}m outside={:.2}",
        100. * energy_ratio / n as f64,
        row_speeds[0] / shots,
        row_speeds[1] / shots,
        retreat / shots,
        peak * 1000. / shots,
        path / n as f64,
        spread as f32 / shots
    );
    timings.print();
}

fn main() {
    let mut args = env::args()
        .skip(1)
        .filter(|s| !matches!(s.as_str(), "--compare" | "--matrix" | "--inspect"));
    let n = args.next().map_or(100, |s| s.parse::<usize>().unwrap());
    assert!(n > 0);
    let catalog =
        Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
            .unwrap();
    let mut cloth = catalog.setup(0).unwrap().cloth;
    if let Some(path) = args.next() {
        let profile: Profile = ron::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        if let Some(saved) = profile.cloths.get(&cloth.id) {
            cloth = saved.clone();
        }
    }
    for input in [Some((11., 0., 0.)), None] {
        run(&catalog, n, &cloth, None, input);
        if env::args().any(|s| s == "--compare") {
            for tight in 2..=4 {
                run(&catalog, n, &cloth, Some(tight), input);
            }
        }
    }
    if env::args().any(|s| s == "--matrix") {
        for speed in [4.5, 8.5, 11., 12.] {
            run(&catalog, 1, &cloth, Some(5), Some((speed, 0., 0.)));
        }
        for shot in [
            (4.5, 0., 0.),
            (8.5, 0., 0.),
            (12., 0., 0.),
            (11., 0.4, 0.),
            (11., -0.4, 0.),
            (11., 0., 0.12),
        ] {
            run(&catalog, n.min(16), &cloth, None, Some(shot));
        }
    }
}

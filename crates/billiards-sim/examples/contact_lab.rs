//! Run identical near-rail shots against two revisions. --trace emits per-tick CSV.
use bevy::prelude::*;
use billiards_domain::{Catalog, Point, ShotCommand};
use billiards_sim::{ImpactKind, SimControl, SimState, SimulationPlugin};
use std::{path::Path, time::Instant};

fn main() {
    let trace = std::env::args().any(|a| a == "--trace");
    let events = std::env::args().any(|a| a == "--events");
    let base =
        Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
            .unwrap()
            .setup(0)
            .unwrap();
    let d = base.table.ball_radius_m * 2.;
    let rail = 0.5 * (base.table.length_m - d);
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    let world = app.world_mut();
    let mut times = Vec::new();
    if events {
        println!("case,time_ms,ball,kind,other,impulse_ns,vx_in,vz_in,vx_out,vz_out");
    } else if trace {
        println!("case,tick,ball,x,z,y,vx,vz,vy,spin,energy_j");
    }
    let mut run = |label: &str, points: &[(f32, f32)], speed: f32, steps: usize, bench: bool| {
        let mut setup = base.clone();
        setup.practice.balls.truncate(points.len());
        for (b, &(x, z)) in setup.practice.balls.iter_mut().zip(points) {
            b.position = Point::new(x, z);
        }
        setup.practice.validate(&setup.table).unwrap();
        world.resource_mut::<SimControl>().reset(setup);
        world.run_schedule(FixedUpdate);
        world.resource_mut::<SimControl>().strike(ShotCommand {
            elevation_rad: 0.,
            ..ShotCommand::centered(Point::new(1., 0.), speed)
        });
        let mut hits = Vec::new();
        let mut min_gap = f32::INFINITY;
        for t in 0..=steps {
            if t > 0 {
                let start = Instant::now();
                world.run_schedule(FixedUpdate);
                if bench {
                    times.push(start.elapsed().as_nanos() as u64);
                }
            }
            let sim = world.resource::<SimState>();
            if trace && !events && !bench {
                for (id, b) in &sim.balls {
                    println!(
                        "{label},{t},{id},{},{},{},{},{},{},{},{}",
                        b.position.x,
                        b.position.z,
                        b.height,
                        b.velocity.x,
                        b.velocity.z,
                        b.vertical_speed,
                        b.angular_velocity[1],
                        sim.mechanical_energy_j(&base.table)
                    );
                }
            }
            if t > 0 && !bench {
                hits.extend(
                    sim.impacts
                        .iter()
                        .filter(|h| {
                            matches!(
                                h.kind,
                                ImpactKind::Ball(_) | ImpactKind::Cushion | ImpactKind::Jaw
                            )
                        })
                        .cloned(),
                );
                min_gap = min_gap.min(rail - sim.balls["1"].position.x);
            }
        }
        hits.sort_by(|a, b| a.time_secs().total_cmp(&b.time_secs()));
        if events {
            for h in hits {
                let (kind, other) = match &h.kind {
                    ImpactKind::Ball(id) => ("ball", id.as_str()),
                    ImpactKind::Cushion => ("cushion", ""),
                    ImpactKind::Jaw => ("jaw", ""),
                    _ => continue,
                };
                println!(
                    "{label},{:.6},{},{kind},{other},{:.7},{},{},{},{}",
                    h.time_secs() * 1000.,
                    h.ball,
                    h.impulse_ns,
                    h.incoming.x,
                    h.incoming.z,
                    h.outgoing.x,
                    h.outgoing.z
                );
            }
        } else if !trace && !bench {
            let sim = world.resource::<SimState>();
            let obj = &sim.balls["1"];
            println!(
                "{label} end(x,z)=({:.6},{:.6}) min_rail_gap={:.4}mm vx={:?} contacts={:?}",
                obj.position.x,
                obj.position.z,
                min_gap * 1000.,
                ["cue", "1", "10"]
                    .iter()
                    .filter_map(|id| sim.balls.get(*id).map(|b| b.velocity.x))
                    .collect::<Vec<_>>(),
                hits.iter()
                    .map(|h| format!(
                        "{}-{:?}@{:.4}ms {:.6}Ns",
                        h.ball,
                        h.kind,
                        h.time_secs() * 1000.,
                        h.impulse_ns
                    ))
                    .collect::<Vec<_>>()
            );
        }
    };
    for z in [0., 0.6] {
        run(
            &format!("chain-{z}"),
            &[(0.4 - d - 0.001, z), (0.4, z), (0.4 + d + 0.001, z)],
            2.,
            24,
            false,
        );
    }
    for mm in [0., 0.001, 0.1, 1., 3., 6., 10.] {
        let x = rail - mm * 0.001;
        run(
            &format!("kiss-{mm}"),
            &[(x - d - 0.001, 0.), (x, 0.)],
            2.,
            24,
            false,
        );
    }
    let c = 30_f32.to_radians().cos();
    let cut = [(-c * d - 0.0005, -d * 0.5), (0., 0.), (-0.032, 0.064 * c)];
    for n in [2, 3] {
        run(&format!("cut-{n}"), &cut[..n], 2., 120, false);
    }
    for speed in [0.2, 0.5, 1., 2., 3., 4.5, 6.5, 8.5, 11., 12.] {
        run(
            &format!("power-{speed}"),
            &[(-d - 0.0005, 0.), (0., 0.)],
            speed,
            18,
            false,
        );
    }
    if trace || events {
        return;
    }
    for _ in 0..10 {
        for speed in [0.5, 1., 2., 3., 4.5, 6.5] {
            run("ordinary", &[(-0.15, 0.), (0., 0.5 * d)], speed, 360, true);
        }
    }
    times.sort_unstable();
    let percentile = |p: usize| times[(times.len() * p).div_ceil(100) - 1] as f64 * 1e-6;
    println!(
        "ordinary steps={} mean={:.4}ms p95={:.4}ms p99={:.4}ms max={:.4}ms",
        times.len(),
        times.iter().sum::<u64>() as f64 / times.len() as f64 * 1e-6,
        percentile(95),
        percentile(99),
        percentile(100)
    );
}

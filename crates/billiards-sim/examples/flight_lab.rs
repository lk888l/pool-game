//! Runs the same fixed schedule as the game, without rendering or player overrides.
//! Pass a directory to also save every cue-ball sample and contact.
use bevy::prelude::*;
use billiards_domain::{
    BallFriction, BallRole, Catalog, DEFAULT_ELEVATION_RAD, Point, Setup, ShotCommand,
};
use billiards_sim::{HZ, ImpactKind, SimControl, SimState, SimulationPlugin, launch_velocity};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

const EAST: Point = Point::new(1., 0.);
const NORTH: Point = Point::new(0., 1.);

struct Trial {
    name: String,
    setup: Setup,
    shot: ShotCommand,
}

impl Trial {
    fn new(base: &Setup, name: &str, speed: f32, angle: f32) -> Self {
        let shot = ShotCommand {
            elevation_rad: angle.to_radians(),
            ..ShotCommand::centered(EAST, speed)
        };
        Self {
            name: name.into(),
            setup: base.clone(),
            shot,
        }
    }

    fn solo(mut self, at: Point, direction: Point) -> Self {
        self.shot.direction = direction;
        self.setup
            .practice
            .balls
            .retain(|b| b.role == BallRole::Cue);
        self.setup.practice.balls[0].position = at;
        self
    }

    fn obstacle(mut self, distance: f32) -> Self {
        self.setup.practice.balls.truncate(2);
        self.setup.practice.balls[1].position =
            self.setup.practice.cue_ball().position + EAST * distance;
        self
    }

    fn run(self, app: &mut App, traces: Option<&Path>) {
        let Self { name, setup, shot } = self;
        let cue = &setup.practice.cue_ball().id;
        let r = setup.table.ball_radius_m;
        let start = setup.practice.cue_ball().position;
        let launch = launch_velocity(shot, r, &setup.cloth).unwrap();
        let mut trace = traces.map(|dir| {
            let mut f = BufWriter::new(File::create(dir.join(format!("{name}.csv"))).unwrap());
            writeln!(
                f,
                "tick,time_s,x_m,z_m,height_mm,vx,vz,vy,wx,wy,wz,support,energy_j,potted,out"
            )
            .unwrap();
            f
        });
        let mut events = traces.map(|dir| {
            let path = dir.join(format!("{name}-impacts.csv"));
            let mut f = BufWriter::new(File::create(path).unwrap());
            writeln!(f, "tick,time_s,ball,kind,other,x_m,z_m,height_mm,vx_in,vz_in,vy_in,vx_out,vz_out,vy_out,impulse_ns").unwrap();
            f
        });
        let world = app.world_mut();
        world.resource_mut::<SimControl>().reset(setup.clone());
        world.run_schedule(FixedUpdate);
        world.resource_mut::<SimControl>().strike(shot);
        let mut first_landing = None;
        let mut first_hit = None;
        let mut peak = 0_f32;
        let mut after = 0_f32;
        let mut rail_top = false;
        let mut previous_energy = 0.;
        let mut max_gain = 0_f64;
        for tick in 1..=9000 {
            world.run_schedule(FixedUpdate);
            let sim = world.resource::<SimState>();
            let b = &sim.balls[cue];
            let energy = sim.mechanical_energy_j(&setup.table);
            if tick > 1 {
                max_gain = max_gain.max(energy - previous_energy);
            }
            previous_energy = energy;
            if let Some(f) = &mut trace {
                let [wx, wy, wz] = b.angular_velocity;
                writeln!(f, "{tick},{:.7},{:.7},{:.7},{:.5},{:.6},{:.6},{:.6},{wx:.4},{wy:.4},{wz:.4},{:?},{energy:.8},{},{}",
                    tick as f64/HZ,b.position.x,b.position.z,b.height*1000.,b.velocity.x,b.velocity.z,b.vertical_speed,b.support,b.pocketed,b.out_of_bounds).unwrap();
            }
            for e in &sim.impacts {
                let time = e.time_secs();
                let (kind, other) = match &e.kind {
                    ImpactKind::Ball(id) => ("ball", id.as_str()),
                    ImpactKind::Jaw => ("jaw", ""),
                    ImpactKind::PocketLip => ("lip", ""),
                    ImpactKind::PocketLining => ("lining", ""),
                    ImpactKind::ReturnRail => ("return", ""),
                    ImpactKind::Cushion => ("rail", ""),
                    ImpactKind::Bed => ("bed", ""),
                    ImpactKind::RailTop => ("deck", ""),
                    ImpactKind::Lift => ("lift", ""),
                };
                let height = (e.position.y - r) * 1000.;
                if let Some(f) = &mut events {
                    writeln!(f, "{tick},{time:.7},{},{kind},{other},{:.7},{:.7},{height:.5},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.7}",
                        e.ball,e.position.x,e.position.z,e.incoming.x,e.incoming.z,e.incoming.y,e.outgoing.x,e.outgoing.z,e.outgoing.y,e.impulse_ns).unwrap();
                }
                if e.ball != *cue {
                    continue;
                }
                match e.kind {
                    ImpactKind::Bed if first_hit.is_none() => {
                        let distance = (Point::new(e.position.x, e.position.z) - start).length();
                        first_landing.get_or_insert((time, distance));
                    }
                    ImpactKind::Ball(_)
                    | ImpactKind::Jaw
                    | ImpactKind::PocketLip
                    | ImpactKind::Cushion => {
                        first_hit.get_or_insert((kind, time, height, e.outgoing.y));
                    }
                    ImpactKind::RailTop => rail_top = true,
                    _ => {}
                }
            }
            if let Some((_, time, ..)) = first_hit {
                if tick as f64 / HZ < time + 0.5 {
                    after = after.max(b.height * 1000.);
                }
            } else {
                peak = peak.max(b.height * 1000.);
            }
            if !sim.moving {
                let (t, x) = first_landing.unwrap_or_default();
                let (kind, hit, h, up) = first_hit.unwrap_or(("none", 0., 0., 0.));
                let result = if b.pocketed {
                    "pocket"
                } else if b.out_of_bounds {
                    "out"
                } else {
                    "table"
                };
                println!(
                    "{name},{:.2},{:.4},{:.5},{:.5},{peak:.4},{:.3},{x:.5},{kind},{:.3},{h:.4},{up:.5},{after:.4},{rail_top},{result},{:.3},{max_gain:.8}",
                    shot.speed_mps,
                    shot.elevation_rad.to_degrees(),
                    launch.linear.xz().length(),
                    launch.linear.y,
                    t * 1000.,
                    hit * 1000.,
                    tick as f64 / HZ
                );
                return;
            }
        }
        panic!("{name} did not settle");
    }
}

fn main() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron");
    let base = Catalog::load(&path).unwrap().setup(0).unwrap();
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    let traces = std::env::args_os().nth(1).map(PathBuf::from);
    if let Some(dir) = &traces {
        std::fs::create_dir_all(dir).unwrap();
    }
    let regular = DEFAULT_ELEVATION_RAD.to_degrees();
    let w = base.table.width_m * 0.5;
    let at = base.practice.cue_ball().position;
    let mut trials = vec![];
    for speed in [0.5, 1.2, 2., 4.5, 6.5, 8.5, 11., 12.] {
        trials.push(Trial::new(
            &base,
            &format!("center-{speed}"),
            speed,
            regular,
        ));
    }
    trials.push(Trial::new(&base, "level-break", 11., 0.));
    let mut symmetric = Trial::new(&base, "level-smooth", 11., 0.);
    symmetric.setup.cloth.ball_friction = BallFriction::Frictionless;
    trials.push(symmetric);
    for angle in [15., 30., 45., 55., 65.] {
        trials.push(Trial::new(&base, &format!("jump-{angle}"), 4.5, angle).solo(at, EAST));
    }
    for dist in [0.15, 0.20, 0.50, 0.80] {
        trials.push(Trial::new(&base, &format!("obstacle-{dist}"), 4.5, 30.).obstacle(dist));
    }
    for (label, offset, distance, angle, speed) in [
        ("rail-low", 0.4, 0.38, regular, 2.),
        ("rail-hard", 0.4, 0.55, regular, 11.),
        ("rail-shoulder", 0.4, 0.32, 13., 4.5),
        ("rail-over", 0.4, 0.30, 30., 4.5),
        ("rail-deck", 0.4, 0.72, 30., 4.5),
        ("jaw", 0.040, 0.25, regular, 6.5),
        ("jaw-high", 0.046, 0.25, 14., 4.5),
        ("side-pocket", 0., 0.26, regular, 2.),
        ("side-over", 0., 0.25, 30., 4.5),
        ("side-drop", 0., 0.85, 30., 4.5),
    ] {
        trials.push(
            Trial::new(&base, label, speed, angle).solo(Point::new(offset, w - distance), NORTH),
        );
    }
    println!(
        "trial,shaft_mps,angle_deg,launch_horizontal,launch_up,pre_contact_peak_mm,first_bed_ms,first_bed_m,contact,contact_ms,contact_height_mm,contact_out_vy,peak_next_500ms_mm,landed_on_deck,cue_result,settled_s,max_tick_gain_j"
    );
    for trial in trials {
        trial.run(&mut app, traces.as_deref());
    }
}

//! Reproducible contact-scale experiments. Use the production force loop,
//! with the start placed at first touch to remove the free approach.
use super::*;
use bevy::math::DVec3;
use billiards_domain::{BallFriction, Catalog};
use contacts::{Body, Events, Frame, Link, Other};
use std::path::Path;

const SPEEDS: [f64; 10] = [0.2, 0.5, 1., 2., 3., 4.5, 6.5, 8.5, 11., 12.];

struct Lab {
    table: ActiveTable,
    geometry: TableGeometry,
}

fn lab() -> Lab {
    let mut setup =
        Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
            .unwrap()
            .setup(0)
            .unwrap();
    let geometry = setup.table.geometry();
    setup.cloth.slide_friction = 0.;
    setup.cloth.roll_friction = 0.;
    setup.cloth.spin_decel_rad_s2 = 0.;
    Lab {
        table: ActiveTable::new(setup, &geometry),
        geometry,
    }
}

struct Run {
    bodies: [Body; 3],
    duration: f64,
    peak: f64,
    impulse: f64,
    energy: [f64; 2],
    normal: DVec3,
}

impl Run {
    fn angle(&self) -> f64 {
        let v = self.bodies[1].v;
        v.z.atan2(v.x).to_degrees()
    }
}

fn sphere(p: DVec3, v: DVec3, w: DVec3) -> Body {
    Body {
        p,
        v,
        w,
        rotation: Quat::IDENTITY,
        support: Support::Cloth,
        after_rail: false,
        lifting: false,
        landing: None,
        departure: None,
    }
}

impl Lab {
    fn frame(&self, max_step: f64) -> Frame<'_> {
        Frame {
            table: &self.table,
            geometry: &self.geometry,
            materials: material::Materials::new(&self.table.setup),
            tick: 1,
            max_step,
        }
    }

    fn collide(
        &self,
        speed: f64,
        degrees: f64,
        side: f64,
        roll: f64,
        frozen: bool,
        step: f64,
    ) -> Run {
        let f = self.frame(step);
        let r = f.materials.radius;
        let n = DVec3::new(degrees.to_radians().cos(), 0., degrees.to_radians().sin());
        let p = DVec3::Y * r;
        let mut balls = [
            sphere(
                p - 2. * r * n,
                DVec3::X * speed,
                DVec3::new(0., side, -roll) * (speed / r),
            ),
            sphere(p, DVec3::ZERO, DVec3::ZERO),
            sphere(p + 2. * r * n, DVec3::ZERO, DVec3::ZERO),
        ];
        let mut links = [
            Link {
                a: 0,
                other: Other::Ball(1),
                active: None,
            },
            Link {
                a: 1,
                other: Other::Ball(2),
                active: None,
            },
        ];
        let len = if frozen { 3 } else { 2 };
        let ids = &[0, 1, 2][..len];
        let links = &mut links[..len - 1];
        let mut work = cluster::Workspace::default();
        work.prepare(balls.len(), links.len());
        let mut events = Events::default();
        let mut time = 0.;
        let mut duration = 0.;
        let mut force = DVec3::ZERO;
        let mut last_impulse = 0.;
        let mut last_axis = n;
        for _ in 0..5000 {
            let h = work.step(&f, ids, &mut balls, links, &mut events, time..0.01);
            if let Some(c) = links[0].active {
                let axis = (balls[1].p - balls[0].p).normalize();
                force += (c.impulse - last_impulse) * 0.5 * (axis + last_axis);
                last_axis = axis;
                last_impulse = c.impulse;
                duration = time + h;
            }
            if !events.released.is_empty() && links.iter().all(|l| l.active.is_none()) {
                let c = &events.released.iter().find(|e| e.0 == 0).unwrap().2;
                let m = f.materials.mass;
                let mut energy = [0., 0.];
                for b in &balls {
                    energy[0] += 0.5 * m * b.v.length_squared();
                    energy[1] += 0.2 * m * r * r * b.w.length_squared();
                }
                return Run {
                    bodies: balls,
                    duration,
                    peak: c.peak,
                    impulse: c.impulse * m,
                    energy,
                    normal: force.normalize(),
                };
            }
            time += h;
        }
        panic!("contact failed to unload at speed {speed} angle {degrees}");
    }
}

#[test]
fn normal_speed_curve_and_elastic_three_ball_limit() {
    let mut l = lab();
    l.table.setup.cloth.ball_friction = BallFriction::Frictionless;
    let m = l.table.setup.table.ball_mass_kg as f64;
    println!("speed,e,remaining,transfer,us,peak_mm,impulse_Ns,translation_J,rotation_J,third");
    for u in SPEEDS {
        let pair = l.collide(u, 0., 0., 0., false, 5e-6);
        let chain = l.collide(u, 0., 0., 0., true, 5e-6);
        let [a, b, _] = pair.bodies.map(|b| b.v.x);
        let cor = (b - a) / u;
        let c = &l.table.setup.cloth;
        let target =
            (c.ball_restitution - c.ball_restitution_drop * c.ball_loss_fraction(u as f32)) as f64;
        println!(
            "normal {u:.1},{cor:.6},{a:.6},{b:.6},{:.1},{:.6},{:.6},{:.8},{:.8},{:.6}",
            pair.duration * 1e6,
            pair.peak * 1000.,
            pair.impulse,
            pair.energy[0],
            pair.energy[1],
            chain.bodies[2].v.x
        );
        assert!((cor - target).abs() < 0.005);
        assert!((a + b - u).abs() < 1e-10 && (b * m - pair.impulse).abs() < 1e-10);
        assert!((pair.energy[0] / (0.5 * m * u * u) - 0.5 * (1. + target * target)).abs() < 0.005);
        assert!(chain.bodies[2].v.x > 0.80 * u && chain.energy[0] < 0.5 * m * u * u);
    }
    let c = &mut l.table.setup.cloth;
    c.ball_restitution = 1.;
    c.ball_restitution_drop = 0.;
    let chain = l.collide(1., 0., 0., 0., true, 5e-6);
    let v = chain.bodies.map(|b| b.v.x);
    println!("frozen speed ratios {v:?}");
    for (observed, reference) in v.into_iter().zip([-0.071, 0.076, 0.995]) {
        assert!((observed - reference).abs() < 0.002);
    }
}

#[test]
fn stiffness_duration_and_compression() {
    let mut l = lab();
    let mut previous = f64::INFINITY;
    for modulus in [3.8, 5.4, 6., 7., 12., 12.4] {
        l.table.setup.cloth.material.ball_modulus_gpa = modulus;
        let soft = l.collide(1., 0., 0., 0., false, 1.25e-6);
        let hard = l.collide(11., 0., 0., 0., false, 1.25e-6);
        let frozen = l.collide(11., 0., 0., 0., true, 2.5e-6);
        println!(
            "modulus {modulus:.1} GPa: {:.2} us, {:.2} us, {:.4} mm, three {:?}",
            soft.duration * 1e6,
            hard.duration * 1e6,
            hard.peak * 1000.,
            frozen.bodies.map(|b| b.v.x)
        );
        assert!(soft.duration < previous && hard.duration < soft.duration);
        previous = soft.duration;
    }
}

#[test]
fn angular_convergence_and_ideal_separation() {
    use std::io::Write;
    let mut file = std::env::var_os("BILLIARDS_ANGLES_CSV").map(|path| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        writeln!(
            out,
            "speed_mps,cut_deg,side,roll,target_deg,throw_deg,target_spin_rad_s,\
             cue_mps,target_mps,us,peak_mm,normal_Ns,initial_J,translation_J,rotation_J,\
             total_J,step_error_deg"
        )
        .unwrap();
        out
    });
    let mut l = lab();
    let mut worst = 0_f64;
    for u in SPEEDS {
        for theta in (0..=85).step_by(5) {
            for (side, roll) in [(0., 0.), (0.8, 0.), (-0.8, 0.), (0., 1.), (0., -1.)] {
                let run = |step| l.collide(u, theta as f64, side, roll, false, step);
                let shot = run(5e-6);
                let accurate = run(2.5e-6);
                let error = (shot.angle() - accurate.angle()).abs();
                worst = worst.max(error);
                let initial = 0.5
                    * l.table.setup.table.ball_mass_kg as f64
                    * u
                    * u
                    * (1. + 0.4 * (side * side + roll * roll));
                let setup = &l.table.setup;
                let elevation = shot
                    .bodies
                    .iter()
                    .map(|b| (b.p.y - setup.table.ball_radius_m as f64).max(0.))
                    .sum::<f64>();
                let total = shot.energy.iter().sum::<f64>()
                    + setup.table.ball_mass_kg as f64 * GRAVITY as f64 * elevation;
                assert!(total <= initial * 1.0001);
                if let Some(out) = &mut file {
                    let [a, b, _] = shot.bodies;
                    let tangent = shot.normal.cross(DVec3::Y);
                    let throw = b.v.dot(tangent).atan2(b.v.dot(shot.normal)).to_degrees();
                    writeln!(
                        out,
                        "{u},{theta},{side},{roll},{:.5},{throw:.5},{:.5},{:.6},{:.6},\
                         {:.2},{:.6},{:.7},{initial:.8},{:.8},{:.8},{total:.8},{error:.6}",
                        shot.angle(),
                        b.w.y,
                        a.v.length(),
                        b.v.length(),
                        shot.duration * 1e6,
                        shot.peak * 1000.,
                        shot.impulse,
                        shot.energy[0],
                        shot.energy[1]
                    )
                    .unwrap();
                }
                assert!(
                    error < 0.08,
                    "speed={u} cut={theta} side={side} roll={roll} error={error}"
                );
            }
        }
    }
    println!("worst half-step angle change {worst:.6} deg");
    let c = &mut l.table.setup.cloth;
    c.ball_friction = BallFriction::Frictionless;
    c.ball_restitution = 1.;
    c.ball_restitution_drop = 0.;
    for theta in 1..=85 {
        let shot = l.collide(2., theta as f64, 0., 0., false, 5e-6);
        let [a, b, _] = shot.bodies;
        let angle = a.v.angle_between(b.v).to_degrees();
        assert!((angle - 90.).abs() < 0.08, "{theta}: {angle}");
    }
}

/// TP A.14 uses a fixed contact normal. Subtract the geometric rotation
/// of the line of centres before comparing the tangential velocity and
/// the transferred spin. Side is expressed in surface-speed units / u.
#[test]
fn throw_spin_and_gearing() {
    let mut l = lab();
    let r = l.table.setup.table.ball_radius_m as f64;
    let mut scores = Vec::new();
    for (scale, floor) in [(0.92, 0.), (1., 0.), (1., 0.02)] {
        l.table.setup.cloth.ball_friction_scale = scale;
        l.table.setup.cloth.material.ball_friction_floor = floor;
        let mut error = [0_f64; 2];
        let mut count = 0;
        for u in [1.34112, 2.0, 3.12928, 4.5] {
            for theta in (0..=85).step_by(5) {
                let degrees = theta as f64;
                let sine = degrees.to_radians().sin();
                for (side, roll) in [(0., 0.), (-0.6, 0.), (0.6, 0.), (0., 1.), (0., -1.)] {
                    let shot = l.collide(u, degrees, side, roll, false, 5e-6);
                    let b = shot.bodies[1];
                    let t = shot.normal.cross(DVec3::Y);
                    let horizontal = -u * (sine + side);
                    let slip = horizontal.hypot(roll * u * degrees.to_radians().cos());
                    let mu = 0.009951 + 0.108 * (-1.088 * slip).exp();
                    let speed = b.v.dot(shot.normal);
                    let expected = (mu * speed).min(slip / 7.) * horizontal / slip.max(1e-10);
                    let angle = |v: f64| v.atan2(speed).to_degrees();
                    let observed = angle(b.v.dot(t));
                    let spin = angle(b.w.y * r / 2.5);
                    error[0] += (observed - angle(expected)).abs();
                    error[1] += (spin - angle(expected)).abs();
                    count += 1;
                    if scale == 1. && floor == 0. && u == 2. && theta == 30 {
                        println!(
                            "throw speed={u} cut={degrees} side={side} roll={roll} reference={:.4} observed={observed:.4} spin={:.2} rad/s",
                            angle(expected),
                            b.w.y
                        );
                    }
                }
            }
        }
        let mae = error.map(|e| e / count as f64);
        println!("grip {scale} floor {floor}: {count} shots, mean absolute error deg {mae:?}");
        scores.push(mae[0] + mae[1]);
    }
    assert!(
        scores[1] <= scores[0] && scores[1] <= scores[2],
        "{scores:?}"
    );
    let l = lab();
    for theta in (5..=85).step_by(5) {
        let side = -(theta as f64).to_radians().sin();
        let [under, gear, over] = [0.8, 1., 1.2].map(|factor| {
            let hit = l.collide(2., theta as f64, side * factor, 0., false, 5e-6);
            hit.bodies[1].v.dot(hit.normal.cross(DVec3::Y))
        });
        assert!(
            under < 0. && over > 0. && gear.abs() < 0.001,
            "{theta}: {under} {gear} {over}"
        );
    }
}

/// On an unbounded reference cloth the no-slip velocity follows directly
/// from impulse balance. For a half-ball cut, the textbook 33.7° limit
/// assumes perfectly elastic smooth balls.
#[test]
fn rolling_half_ball_deflection_and_runout() {
    let mut l = lab();
    let r = l.table.setup.table.ball_radius_m as f64;
    let rolling = |b: Body| {
        let slip = (b.v + b.w.cross(-DVec3::Y * r)).with_y(0.);
        b.v.with_y(0.) - slip * (2. / 7.)
    };
    let deflection = |shot: Run| {
        let v = rolling(shot.bodies[0]);
        (-v.z).atan2(v.x).to_degrees()
    };
    for u in SPEEDS {
        let shot = l.collide(u, 0., 0., 0., false, 5e-6);
        let b = shot.bodies[1];
        let speed = rolling(b).length();
        let slide = (b.v.length() - speed) / (0.2 * GRAVITY as f64);
        let distance =
            0.5 * (b.v.length() + speed) * slide + speed.powi(2) / (2. * 0.009 * GRAVITY as f64);
        let angle = deflection(l.collide(u, 30., 0., 1., false, 5e-6));
        println!("runout {u} m/s: {distance:.4} m, half-ball turn {angle:.4} deg");
        assert!((27.0..38.0).contains(&angle), "{u} {angle}");
        if u == 1. {
            assert!((32.0..35.0).contains(&angle), "{angle}");
        }
    }
    l.table.setup.cloth.ball_friction = BallFriction::Frictionless;
    l.table.setup.cloth.ball_restitution = 1.;
    l.table.setup.cloth.ball_restitution_drop = 0.;
    let ideal = deflection(l.collide(1., 30., 0., 1., false, 5e-6));
    println!("ideal half-ball {ideal:.4} deg");
    assert!((33.0..=34.).contains(&ideal));
}

pub(super) struct Sample {
    pub time: f64,
    pub force: [f64; 2],
    pub x: Vec<f64>,
}

/// Record real microsteps only in the test build. The optional CSV can be
/// joined with contact_lab's 240 Hz output to inspect a kiss between frames.
#[test]
fn contact_force_trace() {
    use std::io::Write;
    let mut file = std::env::var_os("BILLIARDS_CONTACT_CSV").map(|path| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        writeln!(out, "case,time_ms,ball_N,rail_N,cue_x,first_x,last_x").unwrap();
        out
    });
    let base =
        Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
            .unwrap()
            .setup(0)
            .unwrap();
    let d = 2. * base.table.ball_radius_m;
    let rail = 0.5 * (base.table.length_m - d);
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    let world = app.world_mut();
    for (name, speed, points) in [
        (
            "kiss-6",
            2.,
            vec![(rail - 0.006 - d - 0.001, 0.), (rail - 0.006, 0.)],
        ),
        (
            "kiss-1",
            2.,
            vec![(rail - 0.001 - d - 0.001, 0.), (rail - 0.001, 0.)],
        ),
        ("kiss-0", 2., vec![(rail - d - 0.001, 0.), (rail, 0.)]),
        (
            "chain-0.6",
            2.,
            vec![(0.4 - d - 0.001, 0.6), (0.4, 0.6), (0.4 + d + 0.001, 0.6)],
        ),
        ("power-11", 11., vec![(-d - 0.0005, 0.), (0., 0.)]),
    ] {
        let mut setup = base.clone();
        setup.practice.balls.truncate(points.len());
        for (b, (x, z)) in setup.practice.balls.iter_mut().zip(points) {
            b.position = Point::new(x, z);
        }
        world.resource_mut::<SimControl>().reset(setup);
        world.run_schedule(FixedUpdate);
        world.resource_mut::<contacts::Solver>().work.trace = Some(Vec::new());
        world.resource_mut::<SimControl>().strike(ShotCommand {
            elevation_rad: 0.,
            ..ShotCommand::centered(Point::new(1., 0.), speed)
        });
        for _ in 0..6 {
            world.run_schedule(FixedUpdate);
        }
        let samples = world
            .resource_mut::<contacts::Solver>()
            .work
            .trace
            .take()
            .unwrap();
        assert!(samples.windows(2).all(|s| s[1].time > s[0].time));
        let mut peak = [0_f64; 2];
        for s in &samples {
            for (max, f) in peak.iter_mut().zip(s.force) {
                assert!(f >= 0.);
                *max = max.max(f);
            }
            if let Some(out) = &mut file {
                writeln!(
                    out,
                    "{name},{:.7},{:.4},{:.4},{:.10},{:.10},{:.10}",
                    s.time * 1000.,
                    s.force[0],
                    s.force[1],
                    s.x[0],
                    s.x[1],
                    s.x.get(2).copied().unwrap_or_default()
                )
                .unwrap();
            }
        }
        assert!(peak[0] > 1000.);
        assert_eq!(peak[1] > 0., name.starts_with("kiss"));
        println!("force {name}: {} steps, peak N {peak:.3?}", samples.len());
    }
}

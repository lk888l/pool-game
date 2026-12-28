//! Render the same real simulator contacts through the previous and current mixer.
//! Compiled only by run.py, in a private workspace, without an audio device.
use std::{fs, path::PathBuf, time::Instant};

use bevy::prelude::*;
use billiards_domain::{Catalog, Point, ShotCommand};
use billiards_sim::{HZ, Impact, SimControl, SimState, SimulationPlugin};

use crate::{
    impact::CueImpact,
    previous::{StrikeBank, TableBank},
    settings::CueKind,
    strike_audio::{Bank, Listener, Mixer},
};

const RATE: usize = 48_000;

pub fn run() {
    let output = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let base = Catalog::load(crate::bundled_file("catalog.ron"))
        .unwrap()
        .setup(0)
        .unwrap();
    let old = (StrikeBank::default(), TableBank::default());
    let bank = Bank::default();
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, SimulationPlugin));
    app.finish();
    app.cleanup();
    app.update();
    let world = app.world_mut();
    let diameter = base.table.ball_radius_m * 2.;
    let mut events = String::from("case,first_s,release_tick,ball,kind,other,impulse_ns,x,z\n");

    let mut shoot = |name: &str,
                     kind: CueKind,
                     speed: f32,
                     points: &[(f32, f32)],
                     angle: f32,
                     duration_ms: usize| {
        let mut setup = base.clone();
        if !points.is_empty() {
            setup.practice.balls.truncate(points.len());
            for (b, &(x, z)) in setup.practice.balls.iter_mut().zip(points) {
                b.position = Point::new(x, z);
            }
        }
        let pos = setup.practice.cue_ball().position;
        let height = setup.table.height_m;
        let anchor = Vec3::new(pos.x, height + setup.table.ball_radius_m, pos.z);
        let direction = Vec3::new(angle.cos(), 0., angle.sin());
        let mut shot = ShotCommand::centered(Point::new(direction.x, direction.z), speed);
        if name == "kiss" {
            shot.elevation_rad = 0.;
        }
        if name == "jaw" {
            shot.elevation_rad = 14_f32.to_radians();
        }
        let impact = CueImpact::new(
            shot,
            kind,
            kind.default_profile(),
            setup.table.ball_mass_kg,
            1.,
        );
        let eye = if name == "three" {
            Vec3::new(-0.85, height + 0.56, 0.)
        } else {
            anchor - direction * 0.84 + Vec3::Y * 0.34
        };
        let ear = Listener {
            height,
            camera: Some(Transform::from_translation(eye).looking_at(anchor, Vec3::Y)),
        };
        setup.practice.validate(&setup.table).unwrap();
        world.resource_mut::<SimControl>().reset(setup);
        world.run_schedule(FixedUpdate);
        world.resource_mut::<SimControl>().strike(shot);
        let n = duration_ms * RATE / 1000;
        let mut before = vec![0_f32; n];
        let mut log = Vec::new();
        let mut add = |at: usize, sound: crate::previous::StrikeSound| {
            for (dst, src) in before[at..].iter_mut().zip(sound.decoder()) {
                *dst += src;
            }
        };
        add(0, old.0.sound(impact));
        // The previous game mixed one table voice per display frame. Use
        // 60 fps with four 240 Hz solver steps, including crossing contacts.
        for start in (0..n).step_by(RATE / 60) {
            let mut batch = Vec::new();
            for _ in 0..HZ as usize / 60 {
                world.run_schedule(FixedUpdate);
                let sim = world.resource::<SimState>();
                for h in &sim.impacts {
                    let (kind, other) = match &h.kind {
                        Ball(other) => ("Ball".to_owned(), other.as_str()),
                        other => (format!("{other:?}"), ""),
                    };
                    events.push_str(&format!(
                        "{name},{:.9},{},{},{kind},{other},{:.6},{:.5},{:.5}\n",
                        h.time_secs(),
                        sim.tick(),
                        h.ball,
                        h.impulse_ns,
                        h.position.x,
                        h.position.z
                    ));
                }
                batch.extend_from_slice(&sim.impacts);
            }
            Impact::append_ordered(&mut log, &batch);
            if let Some(sound) = old.1.sound(&batch) {
                add(start, sound);
            }
        }
        let render = |rate: f64, take: u32| {
            let mut mix = Mixer::default();
            mix.schedule(0, bank.cue(impact, take, ear, anchor));
            for hit in &log {
                if let Some(voice) = bank.contact(hit, take, ear) {
                    mix.schedule((hit.time_secs() * RATE as f64 / rate).round() as u64, voice);
                }
            }
            (0..n).map(|_| mix.next(&bank)).collect::<Vec<Vec2>>()
        };
        use billiards_sim::ImpactKind::{Ball, Cushion, Jaw, PocketLining, ReturnRail};
        let balls = log.iter().filter(|h| matches!(h.kind, Ball(_))).count();
        let cushions = log.iter().filter(|h| h.kind == Cushion).count();
        match name {
            "three" => assert_eq!(cushions, 3, "three-cushion path"),
            "one" | "graze" => assert_eq!(cushions, 1),
            "jaw" => assert!(log.iter().any(|h| h.kind == Jaw)),
            "kiss" => assert_eq!((balls, cushions), (2, 1)),
            "break" => assert!(balls >= 15),
            "pot" | "drop" | "punch" => {
                assert_eq!(balls, 1);
                assert_eq!(log.iter().filter(|h| h.kind == ReturnRail).count(), 1);
                assert_eq!(
                    log.iter().filter(|h| h.kind == PocketLining).count(),
                    usize::from(name != "drop"),
                    "{name}: {log:?}"
                );
            }
            _ => assert_eq!(balls, 1),
        }
        let save = |suffix: &str, samples: &[Vec2]| {
            let bytes: Vec<_> = samples
                .iter()
                .flat_map(|v| v.to_array())
                .flat_map(f32::to_le_bytes)
                .collect();
            fs::write(output.join(format!("{name}-{suffix}.f32le")), bytes).unwrap();
        };
        save(
            "a",
            &before.into_iter().map(Vec2::splat).collect::<Vec<_>>(),
        );
        let mixed = render(1., 0);
        save("b", &mixed);
        for take in 1..4 {
            let alt = render(1., take);
            assert!(
                alt.iter()
                    .all(|v| v.is_finite() && v.abs().max_element() < 0.961)
            );
            save(&format!("b{take}"), &alt);
        }
        if name == "kiss" {
            save("slow", &render(0.125, 0));
        }
        let peak = mixed
            .iter()
            .map(|v| v.abs().max_element())
            .fold(0_f32, f32::max);
        assert!(mixed.iter().all(|v| v.is_finite()) && peak < 0.961);
        println!("{name}: {} impacts, peak {peak:.4}", log.len());
        if name == "break" && !cfg!(debug_assertions) {
            let start = Instant::now();
            for _ in 0..100 {
                std::hint::black_box(render(1., 0));
            }
            let seconds = start.elapsed().as_secs_f64();
            println!(
                "100 break renders: {seconds:.3}s, {:.3} ms per second of audio",
                seconds * 1000. * RATE as f64 / (100. * n as f64)
            );
        }
    };
    use CueKind::*;
    let z = std::f32::consts::FRAC_PI_2;
    shoot("soft", Chinese, 0.72, &[(-0.27, 0.), (0., 0.)], 0., 850);
    shoot("normal", Chinese, 2., &[(-0.43, 0.), (0., 0.)], 0., 650);
    shoot("power", Chinese, 4.5, &[(-0.65, 0.), (0., 0.)], 0., 400);
    shoot(
        "cut",
        Chinese,
        2.,
        &[(-0.43, diameter * 0.966), (0., 0.)],
        0.,
        650,
    );
    shoot("one", Chinese, 2.65, &[(0.72, -0.21)], 0., 700);
    shoot("three", Chinese, 6.5, &[(0.35, -0.15)], z, 1800);
    let x = 0.5 * (base.table.length_m - diameter) - 0.001;
    shoot(
        "kiss",
        Chinese,
        2.,
        &[(x - diameter - 0.065, 0.), (x, 0.)],
        0.,
        850,
    );
    shoot("break", Break, 11., &[], 0., 2300);
    shoot("graze", Chinese, 3.8, &[(-0.95, 0.54)], 0.175, 500);
    shoot("jaw", Chinese, 4.5, &[(0.046, 0.385)], z, 550);
    shoot("snooker", Snooker, 2., &[(-0.43, 0.), (0., 0.)], 0., 650);
    shoot(
        "pot",
        Chinese,
        2.,
        &[(0.535, -0.10), (0.815, 0.18)],
        std::f32::consts::FRAC_PI_4,
        1500,
    );
    shoot("drop", Chinese, 0.85, &[(0., 0.14), (0., 0.33)], z, 1900);
    shoot("punch", Snooker, 4.5, &[(0., -0.43), (0., 0.11)], z, 1100);
    fs::write(output.join("contacts.csv"), events).unwrap();
}

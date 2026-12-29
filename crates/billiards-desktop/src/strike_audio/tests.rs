use super::*;
use crate::{
    flex::SnookerFlex,
    settings::{CueKind, CueProfile, TipHardness},
};
use billiards_domain::{Catalog, Point, ShotCommand};
use billiards_sim::{Impact, ImpactKind};

fn cue(speed: f32, side: f32, kind: CueKind) -> CueImpact {
    let mut shot = ShotCommand::centered(Point::new(1., 0.), speed);
    shot.tip.side = side;
    CueImpact::new(shot, kind, kind.default_profile(), 0.165, 1.)
}

fn hit(kind: ImpactKind, j: f32) -> Impact {
    Impact {
        tick: 1,
        time_in_tick: 0.,
        ball: "cue".into(),
        kind,
        position: Vec3::ZERO,
        incoming: Vec3::X * 2.,
        outgoing: Vec3::NEG_X * 1.4,
        impulse_ns: j,
    }
}

fn render(bank: &Bank, voice: Voice) -> Vec<f32> {
    let mut mixer = Mixer::default();
    mixer.schedule(0, voice);
    let samples: Vec<_> = (0..RATE / 2).map(|_| mixer.next(bank).x).collect();
    assert_eq!(samples[0], 0.);
    assert!(samples.last().unwrap().abs() < 0.001);
    assert!(samples.iter().all(|v| v.is_finite() && v.abs() < 0.961));
    samples
}

fn energy(samples: &[f32]) -> f32 {
    samples.iter().map(|v| v * v).sum()
}

fn brightness(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|v| (v[1] - v[0]).powi(2))
        .sum::<f32>()
        / energy(samples)
}

#[test]
fn a_normal_full_hit_has_a_quieter_wooden_attack_then_a_short_bright_click() {
    let bank = Bank::default();
    // 2 m/s, object ball 43 cm down table. Measure the same 15 ms window
    // around the first peak as the matched broadcast shots in audio_qa.
    fn attack(x: &[f32]) -> &[f32] {
        let peak = (0..480).max_by_key(|&i| x[i].abs().to_bits()).unwrap();
        &x[peak.saturating_sub(144)..peak + 576]
    }
    for take in 0..bank::VARIANTS as u32 {
        let tip = render(
            &bank,
            bank.cue(cue(2., 0., CueKind::Chinese), take, default(), Vec3::ZERO),
        );
        let ball = render(
            &bank,
            bank.contact(&hit(ImpactKind::Ball("1".into()), 0.26), take, default())
                .unwrap(),
        );
        let difference_db = 10. * (energy(attack(&ball)) / energy(attack(&tip))).log10();
        assert!(
            (6.0..11.0).contains(&difference_db),
            "take {take}: {difference_db} dB"
        );
        assert!(brightness(attack(&ball)) > 1.5 * brightness(attack(&tip)));
        assert!(energy(attack(&ball)) / energy(&ball) > energy(attack(&tip)) / energy(&tip));
        // The resin click must lead the reflections, even on alternate takes.
        // Include the limiter's short, fixed latency in this 2 ms window.
        let click = energy(&ball[..96]) / energy(&ball[..720]);
        let wood = energy(&tip[..96]) / energy(&tip[..720]);
        assert!(click > 0.65 && wood < 0.55, "take {take}: {click}, {wood}");
        let thin = render(
            &bank,
            bank.contact(&hit(ImpactKind::Ball("1".into()), 0.052), take, default())
                .unwrap(),
        );
        assert!(energy(attack(&thin)) < energy(attack(&tip)));
    }
}

#[test]
fn the_shared_room_decays_to_silence_and_resets_between_shots() {
    let bank = Bank::default();
    let voice = bank
        .contact(&hit(ImpactKind::Ball("1".into()), 0.26), 0, default())
        .unwrap();
    let mut mixer = Mixer::default();
    mixer.schedule(0, voice);
    let frames: Vec<_> = (0..RATE).map(|_| mixer.next(&bank)).collect();
    assert!(frames[..480].iter().all(|frame| frame.x == frame.y));
    let tail = &frames[LENGTH..2 * LENGTH];
    assert!(tail.iter().any(|frame| (frame.x - frame.y).abs() > 0.0001));
    let power = |chunk: &[Vec2]| chunk.iter().map(|lr| lr.length_squared()).sum::<f32>();
    // 35–65 ms relative to the first 15 ms, in mono as in audio_qa.
    let mono = |chunk: &[Vec2]| chunk.iter().map(|lr| (lr.x + lr.y).powi(2)).sum::<f32>();
    let late_db = 10. * (mono(&frames[1680..3120]) / (2. * mono(&frames[..720]))).log10();
    assert!((-24.0..-17.0).contains(&late_db), "{late_db} dB");
    assert!(power(tail) < 0.05 * power(&frames[..LENGTH]));
    assert!(power(&frames[2 * LENGTH..3 * LENGTH]) < 0.2 * power(tail));
    assert_eq!(power(&frames[LENGTH + RATE as usize / 2..]), 0.);
    mixer.schedule(mixer.cursor, voice);
    for expected in &frames[..2 * LENGTH] {
        assert_eq!(mixer.next(&bank), *expected);
    }
    mixer.clear();
    assert!((0..LENGTH).all(|_| mixer.next(&bank) == Vec2::ZERO));
}

#[test]
fn five_cues_have_dynamic_range_and_repeatable_alternate_takes() {
    let bank = Bank::default();
    let strike = |v, side, kind, take| {
        render(
            &bank,
            bank.cue(cue(v, side, kind), take, default(), Vec3::ZERO),
        )
    };
    let mut timbres = Vec::new();
    for kind in CueKind::ALL {
        let reference = strike(2., 0., kind, 0);
        assert!(!timbres.contains(&reference));
        assert_eq!(reference, strike(2., 0., kind, bank::VARIANTS as u32));
        for take in 1..bank::VARIANTS as u32 {
            assert_ne!(reference, strike(2., 0., kind, take));
        }
        assert_ne!(reference, strike(2., 0.5, kind, 0));
        timbres.push(reference);
        for take in 0..bank::VARIANTS as u32 {
            let light = brightness(&strike(0.5, 0., kind, take));
            let normal = brightness(&strike(2., 0., kind, take));
            let hard = brightness(&strike(5.5, 0., kind, take));
            assert!(
                light < normal && normal < hard,
                "{kind:?} take {take}: {light}, {normal}, {hard}"
            );
            for side in [0., 0.25, 0.5] {
                let mut last = 0.;
                for v in [0.05, 0.22, 0.5, 1.2, 2.4, 4.5, 6.5, 11., 12., 100.] {
                    let e = energy(&strike(v, side, kind, take));
                    assert!(e > last, "{kind:?} take {take}, {v} m/s: {e} <= {last}");
                    last = e;
                }
            }
        }
    }
}

#[test]
fn harder_tips_and_stiffer_shafts_brighten_the_same_shot() {
    let bank = Bank::default();
    for (kind, take) in CueKind::ALL
        .into_iter()
        .flat_map(|kind| (0..bank::VARIANTS as u32).map(move |take| (kind, take)))
    {
        let mut previous = [0.; 3];
        for hardness in CueProfile::MIN..=CueProfile::MAX {
            let mut softer_tip = 0.;
            for (i, tip) in TipHardness::ALL.into_iter().enumerate() {
                let profile = CueProfile::new(hardness, tip);
                let mut strike = cue(2., 0., kind);
                strike.profile = profile;
                let pcm = render(&bank, bank.cue(strike, take, default(), Vec3::ZERO));
                let high = brightness(&pcm);
                assert!(
                    high > previous[i] && high > softer_tip,
                    "{kind:?} {profile:?} {high}"
                );
                previous[i] = high;
                softer_tip = high;
            }
        }
    }
}

#[test]
fn snooker_wood_shares_the_attack_and_softens_and_lengthens_the_strike() {
    let bank = Bank::default();
    for take in 0..bank::VARIANTS as u32 {
        // Each of the three sampled velocity layers has its own lead-in.
        for speed in [0.45, 2., 8.] {
            let hit = cue(speed, 0., CueKind::Snooker);
            let onset = |flex| {
                let voice = bank.cue(CueImpact { flex, ..hit }, take, default(), Vec3::ZERO);
                (0..LENGTH)
                    .find(|&i| bank.sample(voice, i) != Vec2::ZERO)
                    .unwrap()
            };
            assert_eq!(
                onset(SnookerFlex::at_contact(0.006, [2.; 3], 0.060)),
                onset(SnookerFlex::default()),
                "take {take} at {speed} m/s"
            );
        }
        let mut previous = None;
        for hardness in 5..=7 {
            let profile = CueProfile::new(hardness, TipHardness::Medium);
            let hit = CueImpact {
                profile,
                ..cue(4.5, 0., CueKind::Snooker)
            };
            let play = |mm: f32| {
                let flex = SnookerFlex::at_contact(mm * 0.001, [2.; 3], 0.060);
                render(
                    &bank,
                    bank.cue(CueImpact { flex, ..hit }, take, default(), Vec3::ZERO),
                )
            };
            let plain = play(0.);
            let pressed = play(profile.snooker_bend_mm());
            let onset = |pcm: &[f32]| pcm.iter().position(|&s| s != 0.).unwrap();
            let tail = |pcm: &[f32]| energy(&pcm[RATE as usize / 50..]) / energy(pcm);
            assert_eq!(onset(&pressed), onset(&plain));
            assert!(brightness(&pressed) < brightness(&plain));
            assert!(
                tail(&pressed) > tail(&plain),
                "take {take} h={hardness} tail {} vs {}",
                tail(&pressed),
                tail(&plain)
            );
            let level = energy(&pressed) / energy(&plain);
            assert!(
                (0.8..1.25).contains(&level),
                "take {take} h={hardness} energy {level}"
            );
            if let Some((last_tail, last_brightness)) = previous {
                assert!(
                    tail(&pressed) < last_tail && brightness(&pressed) > last_brightness,
                    "take {take} h={hardness} tail {} brightness {}",
                    tail(&pressed),
                    brightness(&pressed)
                );
            }
            previous = Some((tail(&pressed), brightness(&pressed)));
        }
    }
    for profile in CueProfile::all() {
        for speed in [0.05, 2., 4.5, 12., 1000.] {
            for side in [0., 0.5] {
                let hit = CueImpact {
                    profile,
                    flex: SnookerFlex::at_contact(0.006, [2.; 3], 0.060),
                    ..cue(speed, side, CueKind::Snooker)
                };
                render(&bank, bank.cue(hit, 0, default(), Vec3::ZERO));
            }
        }
    }
}

#[test]
fn material_incidence_and_restitution_change_the_attack_and_small_hops_are_silent() {
    let bank = Bank::default();
    let sound = |h: &Impact| bank.contact(h, 0, default()).map(|v| render(&bank, v));
    assert!(sound(&hit(ImpactKind::Lift, 0.1)).is_none());
    assert!(sound(&hit(ImpactKind::Cushion, 0.001)).is_none());
    for kind in [ImpactKind::Bed, ImpactKind::RailTop] {
        let mut landing = hit(kind, 0.12);
        landing.incoming = Vec3::NEG_Y * 0.08;
        assert!(sound(&landing).is_none());
        landing.incoming = Vec3::NEG_Y * 1.35;
        assert!(sound(&landing).is_some());
    }
    let mut rail = hit(ImpactKind::Cushion, 0.52);
    let square = sound(&rail).unwrap();
    let jaw = sound(&hit(ImpactKind::Jaw, 0.52)).unwrap();
    let lip = sound(&hit(ImpactKind::PocketLip, 0.52)).unwrap();
    let ball = sound(&hit(ImpactKind::Ball("1".into()), 0.52)).unwrap();
    let thin = sound(&hit(ImpactKind::Ball("1".into()), 0.03)).unwrap();
    assert_ne!(lip, jaw);
    assert!(brightness(&ball) > brightness(&jaw) && brightness(&jaw) > brightness(&square));
    assert!(energy(&thin) < energy(&ball) * 0.1);
    rail.outgoing *= 0.4;
    assert!(energy(&sound(&rail).unwrap()) < energy(&square));
    rail.incoming.z = 8.;
    rail.outgoing.z = 7.3;
    assert!(energy(&sound(&rail).unwrap()) < energy(&square) * 0.5);
}

#[test]
fn camera_turns_reverse_the_pan_and_far_rails_are_softer() {
    let bank = Bank::default();
    let gain = |yaw, x| {
        let ear = Listener {
            camera: Some(
                Transform::from_xyz(0., 0.81, 0.).with_rotation(Quat::from_rotation_y(yaw)),
            ),
            height: 0.81,
        };
        let mut rail = hit(ImpactKind::Cushion, 0.3);
        rail.position = Vec3::X * x;
        bank.contact(&rail, 0, ear).unwrap().gain
    };
    let right = gain(0., 1.);
    assert!(right.y > right.x && right.y < 2. * right.x);
    assert!(right.abs_diff_eq(gain(std::f32::consts::PI, 1.).yx(), 1e-6));
    assert!(gain(0., 3.).length() < right.length());
}

#[test]
fn dense_impacts_are_bounded_and_mute_flushes_buffered_audio() {
    let bank = Bank::default();
    let output = Output::default();
    let mut decoder = StrikeSound {
        bank: bank.clone(),
        output: output.clone(),
    }
    .decoder();
    assert_eq!(decoder.channels().get(), 2);
    assert_eq!(decoder.sample_rate().get(), 48_000);
    let bus = &output.0;
    bus.queue.force_push(Command::Volume(1.));
    let v = bank
        .contact(&hit(ImpactKind::Ball("1".into()), 1.8), 0, default())
        .unwrap();
    for _ in 0..90 {
        bus.queue.force_push(Command::Trigger(32, v));
    }
    let pcm: Vec<_> = decoder.by_ref().take(512).collect();
    assert_eq!(energy(&pcm[..64]), 0.);
    assert!(energy(&pcm) > 1.);
    assert!(pcm.iter().all(|x| x.is_finite() && x.abs() < 0.961));
    bus.queue.force_push(Command::Trigger(390, v));
    bus.queue.force_push(Command::Clear);
    assert!(decoder.take(LENGTH * 2).all(|x| x == 0.));
}

fn game() -> App {
    let catalog = Catalog::load(crate::bundled_file("catalog.ron")).unwrap();
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        billiards_game::GamePlugin::new(catalog).with_rack_seed(42),
        crate::replay::ReplayPlugin,
    ))
    .init_resource::<crate::chalk::Chalk>()
    .insert_resource(Settings::load(
        &std::env::temp_dir().join(format!("pool-audio-{}.ron", std::process::id())),
    ))
    .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(20),
    ))
    .init_resource::<Output>()
    .init_resource::<Bank>()
    .add_systems(Update, play);
    app
}

#[test]
fn no_device_retires_the_player_and_muted_playback_does_not_queue_contacts() {
    let mut app = game();
    app.init_resource::<Assets<StrikeSound>>()
        .add_systems(Startup, connect)
        .add_systems(Last, remove_unplayed);
    app.update();
    app.update();
    let mut players = app.world_mut().query::<&AudioPlayer<StrikeSound>>();
    assert_eq!(players.iter(app.world()).count(), 0);
    assert!(!app.world().contains_resource::<Output>());
    let path = std::env::temp_dir().join(format!("pool-muted-{}.ron", std::process::id()));
    let file = path.with_extension("player.ron");
    std::fs::write(&file, "(aim: (strike_volume: 0.0))").unwrap();
    app.insert_resource(Settings::load(&path))
        .init_resource::<Output>();
    std::fs::remove_file(file).unwrap();
    assert!(
        app.world_mut()
            .resource_mut::<Session>()
            .shoot(cue(11., 0., CueKind::Break).shot)
    );
    for _ in 0..10 {
        app.update();
    }
    let bus = &app.world().resource::<Output>().0;
    while let Some(cmd) = bus.queue.pop() {
        assert!(!matches!(cmd, Command::Trigger(..)));
    }
}

fn live(fps: u32, rack: billiards_game::Rack) -> Vec<f32> {
    let mut app = game();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f64(1. / fps as f64),
    ));
    app.update();
    app.update();
    if rack.is_practice() {
        assert!(app.world_mut().resource_mut::<Session>().rerack(rack));
        app.update();
        app.update();
    }
    let mut strike = cue(11., 0., CueKind::Break);
    if rack.is_practice() {
        strike = cue(2., 0., CueKind::Chinese);
        strike.shot.direction = app.world().resource::<Session>().setup().practice.aim;
    }
    record_live(&mut app, strike, fps)
}

fn record_live(app: &mut App, strike: CueImpact, fps: u32) -> Vec<f32> {
    let world = app.world_mut();
    let mut output = StrikeSound {
        bank: world.resource::<Bank>().clone(),
        output: world.resource::<Output>().clone(),
    }
    .decoder();
    assert!(world.resource_mut::<Session>().shoot(strike.shot));
    world.resource_mut::<Replay>().prepare(
        strike,
        None,
        crate::camera::OrbitCamera::address(Vec3::ZERO, 0.),
    );
    let mut pcm = Vec::new();
    for i in 1..=fps {
        app.update();
        let n = ((i * RATE / fps) * 2) as usize - pcm.len();
        pcm.extend(output.by_ref().take(n));
    }
    let replay = app.world().resource::<Replay>();
    let clip = replay.clip.as_ref().unwrap();
    assert!(
        clip.contacts
            .iter()
            .any(|e| matches!(e.kind, ImpactKind::Ball(_)))
    );
    // Align once at cue contact. Do not re-align each subsequent hit.
    let onset = pcm.iter().position(|&x| x != 0.).unwrap();
    let rendered = &pcm[onset..onset + (RATE as usize * 9 / 10) * 2];
    if fps == 60 {
        // The live solver delivered complete impulses on release. An
        // offline reconstruction knows them all up front in onset order.
        let bank = app.world().resource::<Bank>();
        let mut offline = Mixer::default();
        offline.schedule(
            0,
            bank.cue(clip.impact, clip.audio_take, default(), clip.anchor),
        );
        for h in &clip.contacts {
            if let Some(voice) = bank.contact(h, clip.audio_take, default()) {
                offline.schedule((h.time_secs() * RATE as f64).round() as u64, voice);
            }
        }
        let expected = (0..RATE)
            .flat_map(|_| (offline.next(bank) * 0.65).to_array())
            .skip_while(|&x| x == 0.);
        let error = rendered.iter().zip(expected).position(|(&a, b)| a != b);
        assert_eq!(error, None, "{strike:?}, live vs offline");
    }
    rendered.to_vec()
}

#[test]
fn a_pot_reaches_the_live_mixer_and_replay_at_the_two_simulated_contacts() {
    let mut app = game();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f64(1. / 60.),
    ));
    app.update();
    app.update();
    app.world_mut()
        .resource_scope(|world, mut session: Mut<Session>| {
            let mut sim = world.resource_mut::<billiards_sim::SimState>();
            assert!(session.place_ball(&mut sim, "cue", Point::new(0., -0.43)));
            assert!(session.place_ball(&mut sim, "1", Point::new(0., 0.11)));
        });
    let mut strike = cue(4.5, 0., CueKind::Snooker);
    strike.shot.direction = Point::new(0., 1.);
    strike.flex = SnookerFlex::at_contact(0.0045, [2.; 3], 0.060);
    let pcm = record_live(&mut app, strike, 60);
    let bank = app.world().resource::<Bank>();
    let clip = app.world().resource::<Replay>().clip.as_ref().unwrap();
    assert_eq!(clip.impact.flex, strike.flex);
    let power = |kind| {
        let hit = clip.contacts.iter().find(|h| h.kind == kind).unwrap();
        assert_eq!(hit.ball, "1");
        assert!(bank.contact(hit, clip.audio_take, default()).is_some());
        let i = (hit.time_secs() * RATE as f64).round() as usize * 2;
        let burst = energy(&pcm[i..i + 1920]);
        assert!(burst > 0., "{kind:?}");
        burst
    };
    assert!(power(ImpactKind::PocketLining) > 10. * power(ImpactKind::ReturnRail));
}

#[test]
fn live_break_is_sample_identical_across_frame_rates_and_snake_layouts_play() {
    use billiards_game::Rack;
    let reference = live(60, Rack::ChineseEight);
    for fps in [30, 90, 144, 240] {
        let test = live(fps, Rack::ChineseEight);
        let difference = test.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(
            difference, None,
            "{fps} fps, first differing interleaved sample"
        );
    }
    for rack in [Rack::SnakeHorizontal, Rack::SnakeVertical] {
        assert!(energy(&live(60, rack)) > 0.);
    }
}

#[test]
fn clock_pivots_on_speed_changes_and_orders_late_completions_by_first_touch() {
    let id = Shot {
        generation: 0,
        take: 12,
        replaying: true,
    };
    let mut timeline = Timeline::default();
    timeline.sync(id, 0., 1., 0.02, 0);
    for speed in [0.125, 0.25, 0.50, 1., 2.] {
        let last = timeline.frame(timeline.time);
        timeline.sync(id, timeline.time + speed * 0.02, speed, 0.02, last as u64);
        assert_eq!(timeline.frame(timeline.time), last + 960);
        assert_eq!(
            timeline.frame(timeline.time + 0.002) - last,
            960 + (96. / speed) as i64
        );
    }
    let bank = Bank::default();
    let v = bank
        .contact(&hit(ImpactKind::Cushion, 0.4), 0, default())
        .unwrap();
    let w = bank
        .contact(&hit(ImpactKind::Ball("1".into()), 0.5), 0, default())
        .unwrap();
    let mut mixer = Mixer::default();
    mixer.schedule(430, w);
    for _ in 0..200 {
        assert_eq!(mixer.next(&bank), Vec2::ZERO);
    }
    mixer.schedule(395, v);
    let mut ordered = Mixer::default();
    ordered.schedule(395, v);
    ordered.schedule(430, w);
    for _ in 0..200 {
        ordered.next(&bank);
    }
    for _ in 0..LENGTH {
        assert_eq!(mixer.next(&bank), ordered.next(&bank));
    }
}

#[test]
fn a_stalled_frame_preserves_the_interval_of_a_true_double_kiss() {
    let bank = Bank::default();
    let ball = bank
        .contact(&hit(ImpactKind::Ball("1".into()), 0.35), 0, default())
        .unwrap();
    let rail = bank
        .contact(&hit(ImpactKind::Cushion, 0.52), 0, default())
        .unwrap();
    let output = Output::default();
    let bus = &output.0;
    bus.clock.store(5400, Ordering::Relaxed);
    let mut timeline = Timeline {
        speed: 1.,
        ..default()
    };
    timeline.batch.extend([
        (0.032966467, ball),
        (0.033613711, rail),
        (0.040091041, ball),
    ]);
    timeline.submit(bus);
    let onset = || match bus.queue.pop().unwrap() {
        Command::Trigger(at, _) => at,
        _ => unreachable!(),
    };
    let first = onset();
    assert!(first > 5400);
    assert_eq!(onset() - first, 31);
    assert_eq!(onset() - first, 342);
}

fn advance_replay(app: &mut App, decoder: &mut Samples, key: Option<KeyCode>) -> Vec<f32> {
    let mut keys = ButtonInput::default();
    if let Some(key) = key {
        keys.press(key);
    }
    app.world_mut()
        .resource_scope(|world, mut replay: Mut<Replay>| {
            let table = &world.resource::<Session>().setup().table;
            let (clip, player) = replay.active_mut().unwrap();
            if player.controls(clip, table, &keys, 0.02) {
                world.write_message(clip.impact);
            }
            for h in player.contacts(clip) {
                world.write_message(TableImpact(h.clone()));
            }
        });
    app.update();
    decoder.take(1920).collect()
}

#[test]
fn replay_speeds_move_the_onsets_without_pitch_shift_and_seeking_is_silent() {
    verify_replay_audio(cue(11., 0., CueKind::Break));
    verify_replay_audio(CueImpact {
        flex: SnookerFlex::at_contact(0.0045, [2.; 3], 0.060),
        ..cue(4.59, 0., CueKind::Snooker)
    });
}

fn verify_replay_audio(strike: CueImpact) {
    let mut app = game();
    app.update();
    app.update();
    let world = app.world_mut();
    let bank = world.resource::<Bank>().clone();
    let mut decoder = StrikeSound {
        bank: bank.clone(),
        output: world.resource::<Output>().clone(),
    }
    .decoder();
    assert!(world.resource_mut::<Session>().shoot(strike.shot));
    world.resource_mut::<Replay>().prepare(
        strike,
        None,
        crate::camera::OrbitCamera::address(Vec3::ZERO, 0.),
    );
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(200),
    ));
    for _ in 0..150 {
        app.update();
        if app.world().resource::<Session>().last_report().is_some() {
            break;
        }
    }
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(20),
    ));
    for rate in [0.125, 1., 2.] {
        let mut reference = Mixer::default();
        app.world_mut()
            .resource_scope(|world, mut replay: Mut<Replay>| {
                replay.request(world.resource::<Session>());
                let (clip, player) = replay.active_mut().unwrap();
                assert_eq!(clip.impact.flex, strike.flex);
                player.speed = rate;
                player.time = clip.strike_time() - 0.05 * rate;
                reference.schedule(
                    0,
                    bank.cue(clip.impact, clip.audio_take, default(), clip.anchor),
                );
                for hit in &clip.contacts {
                    if let Some(voice) = bank.contact(hit, clip.audio_take, default()) {
                        reference
                            .schedule((hit.time_secs() * RATE as f64 / rate).round() as u64, voice);
                    }
                }
            });
        let pcm: Vec<_> = (0..60)
            .flat_map(|_| advance_replay(&mut app, &mut decoder, None))
            .collect();
        let expected: Vec<_> = (0..RATE)
            .flat_map(|_| (reference.next(&bank) * 0.65).to_array())
            .collect();
        let first = |pcm: &[f32]| pcm.iter().position(|&x| x != 0.).unwrap();
        let delta = pcm[first(&pcm)..]
            .iter()
            .zip(&expected[first(&expected)..])
            .position(|(a, b)| a != b);
        assert_eq!(delta, None, "{rate}x playback");
        for key in [
            KeyCode::Space,
            KeyCode::ArrowLeft,
            KeyCode::ArrowRight,
            KeyCode::Home,
        ] {
            let skipped = advance_replay(&mut app, &mut decoder, Some(key));
            assert_eq!(energy(&skipped), 0., "{key:?}");
        }
    }
}

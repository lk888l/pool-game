// Five matched sequences for the existing hidden-window review driver.
// 20 ms frames, four ordered reports per frame, impact on frame 33.
const TAKE_FRAMES: usize = 100;

fn delivery_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut events: MessageWriter<bevy::window::WindowEvent>,
    mut session: ResMut<Session>,
    controls: Res<controls::Controls>,
    sim: Res<SimState>,
    cue: Single<(&Transform, &Visibility), With<scene::Cue>>,
    mut held: Local<Option<Transform>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    use KeyCode::*;
    let closeup = review.mode == "contact";
    if !(closeup || review.mode == "delivery") || !review.full_size || review.elapsed < 8. {
        return;
    }
    let take = review.snapshots / TAKE_FRAMES;
    let i = review.snapshots % TAKE_FRAMES;
    if take == 5 {
        let last = if closeup {
            "contact-4-054.rgba"
        } else {
            "delivery-4-099.rgba"
        };
        if review.output.join(last).exists() {
            exit.write(AppExit::Success);
        }
        return;
    }
    let step = [10., 20., 40., 30., 40.][take];
    let (pose, visible) = cue.into_inner();
    let mut report = |dy: f32| {
        for _ in 0..4 {
            let delta = Vec2::Y * (0.25 * dy);
            motion.delta += delta;
            events.write(bevy::window::WindowEvent::MouseMotion(
                bevy::input::mouse::MouseMotion { delta },
            ));
        }
    };
    match i {
        0 => {
            keys.reset_all();
            session.reset();
            *held = None;
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(20),
            ));
        }
        3 if take == 3 => {
            keys.press(KeyE);
            motion.delta.y = 160.;
        }
        4 if take == 3 => keys.release(KeyE),
        4 if take == 4 => keys.press(KeyB),
        5 if take == 4 => keys.release(KeyB),
        7..=18 => {
            keys.press(KeyS);
            let weight = [1., 2., 3., 4., 5., 5., 5., 5., 4., 3., 2., 1.][i - 7];
            report(step * (7.5 / 40.) * weight);
        }
        24..=28 => report(-step * [0.1, 0.3, 0.5, 0.7, 0.9][i - 24]),
        29..=33 => report(-step),
        34..=37 => {
            let shot = controls.last_shot.unwrap();
            assert_eq!(shot.tip.height, if take == 3 { -0.5 } else { 0. });
            if i == 34 {
                println!(
                    "QA delivery take={take} speed={} ticks={}",
                    shot.speed_mps,
                    sim.tick()
                );
                if cfg!(feature = "review-delivery") {
                    assert_eq!(sim.tick(), 1);
                    let break_speed = if cfg!(feature = "review-profiles") {
                        11.18325
                    } else {
                        10.991667
                    };
                    let speeds = if cfg!(feature = "review-playable-cues") {
                        [0.5, 1.2062222, 4.59, 2.4355556, break_speed]
                    } else {
                        [0.5, 1.2, 4.5, 2.4, break_speed]
                    };
                    let expected =
                        speeds[take] * shot.tip.speed_factor(session.setup().table.ball_mass_kg);
                    assert!((shot.speed_mps - expected).abs() < 0.001);
                }
            }
            report(-step * [0.8, 0.55, 0.3, 0.1][i - 34]);
        }
        47..=55 => {
            assert_eq!(*visible, Visibility::Visible);
            assert_eq!(*pose, *held.get_or_insert(*pose));
            if i == 55 {
                keys.release(KeyS);
            }
        }
        56 => assert_eq!(*visible, Visibility::Hidden),
        _ => {}
    }
    if !closeup || (24..=54).contains(&i) {
        frame(
            &mut commands,
            &review,
            format!("{}-{take}-{i:03}", review.mode),
        );
    }
    review.snapshots += 1;
}

fn delivery_measurements(
    review: Res<Review>,
    controls: Res<controls::Controls>,
    sim: Res<SimState>,
    cue: Single<(&Transform, &Visibility), With<scene::Cue>>,
    balls: Query<(&scene::BallVisual, &Transform)>,
    mut rows: Local<String>,
    mut recorded: Local<usize>,
) {
    use std::fmt::Write;
    if review.mode != "delivery" || review.snapshots <= *recorded {
        return;
    }
    if rows.is_empty() {
        rows.push_str("take,frame,tick,speed_mps,ball_x,cue_x,cue_y,visible\n");
    }
    let (pose, visible) = cue.into_inner();
    let ball = balls.iter().find(|(ball, _)| ball.number == 0).unwrap().1;
    let idx = review.snapshots - 1;
    writeln!(
        &mut rows,
        "{},{},{},{},{},{},{},{}",
        idx / TAKE_FRAMES,
        idx % TAKE_FRAMES,
        sim.tick(),
        controls.last_shot.map_or(0., |shot| shot.speed_mps),
        ball.translation.x,
        pose.translation.x,
        pose.translation.y,
        u8::from(*visible == Visibility::Visible)
    )
    .unwrap();
    *recorded = review.snapshots;
    if *recorded == 5 * TAKE_FRAMES {
        fs::write(review.output.join("delivery.csv"), rows.as_bytes()).unwrap();
    }
}

#[cfg(all(feature = "review-flight", not(feature = "review-sampled")))]
type VoiceFilter = (
    Added<AudioPlayer<crate::strike_audio::StrikeSound>>,
    With<crate::strike_audio::CueVoice>,
);
#[cfg(all(
    feature = "review-delivery",
    not(feature = "review-flight"),
    not(feature = "review-sampled")
))]
type VoiceFilter = Added<AudioPlayer<crate::strike_audio::StrikeSound>>;

// Capture the same PCM passed to Bevy. The review process itself is muted.
#[cfg(feature = "review-delivery")]
fn capture_impact(
    review: Res<Review>,
    #[cfg(feature = "review-sampled")] mut strikes: MessageReader<crate::impact::CueImpact>,
    #[cfg(feature = "review-sampled")] bank: Res<crate::strike_audio::Bank>,
    #[cfg(feature = "review-sampled")] replay: Res<crate::replay::Replay>,
    #[cfg(feature = "review-sampled")] settings: Res<crate::settings::Settings>,
    #[cfg(not(feature = "review-sampled"))] sounds: Res<Assets<crate::strike_audio::StrikeSound>>,
    #[cfg(not(feature = "review-sampled"))] players: Query<
        (
            &AudioPlayer<crate::strike_audio::StrikeSound>,
            &PlaybackSettings,
        ),
        VoiceFilter,
    >,
) {
    let save = |pcm: Vec<u8>| {
        assert_ne!(review.mode, "dry-run");
        if matches!(review.mode.as_str(), "delivery" | "profiles") {
            let idx = review.snapshots - 1;
            let (prefix, frames) = if review.mode == "profiles" {
                ("profiles", PROFILE_FRAMES)
            } else {
                ("impact", TAKE_FRAMES)
            };
            assert_eq!(idx % frames, 33);
            let path = review
                .output
                .join(format!("{prefix}-{}.f32le", idx / frames));
            assert!(!path.exists(), "duplicate impact");
            fs::write(path, pcm).unwrap();
        }
    };
    #[cfg(not(feature = "review-sampled"))]
    for (source, settings) in &players {
        save(
            sounds
                .get(&source.0)
                .unwrap()
                .decoder()
                .flat_map(|sample| (sample * settings.volume.to_linear()).to_le_bytes())
                .collect(),
        );
    }
    #[cfg(feature = "review-sampled")]
    for &strike in strikes.read() {
        let volume = settings.aim().strike_volume;
        if volume > 0. {
            let take = replay
                .active()
                .map(|(clip, _)| clip)
                .or(replay.clip.as_ref())
                .unwrap()
                .audio_take;
            let mut mix = crate::strike_audio::Mixer::default();
            mix.schedule(0, bank.cue(strike, take, default(), Vec3::ZERO));
            save(
                (0..5280)
                    .flat_map(|i| {
                        let lr = mix.next(&bank);
                        // Only the 110 ms review excerpt ends here. Fade
                        // the last 12 ms of room tail into the video edit.
                        let fade = ((5279 - i) as f32 / 576.).min(1.);
                        ((lr.x + lr.y) * 0.5 * volume * fade).to_le_bytes()
                    })
                    .collect(),
            );
        }
    }
}

// Drive the real F2 editor, then repeat a 499 ct/s stroke from the same mark.
// Capture the rendered contact, the mixed audio and the physical stopping point.
#[cfg(feature = "review-profiles")]
fn profile_review(
    mut review: ResMut<Review>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    actions: Query<(&crate::panel::Action, &UiGlobalTransform, &ComputedNode)>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut session: ResMut<Session>,
    mut settings: ResMut<crate::settings::Settings>,
    replay: Res<crate::replay::Replay>,
    sim: Res<SimState>,
    cue: Single<&Transform, With<scene::Cue>>,
    mut rows: Local<String>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    use crate::{
        panel::Action,
        settings::{CueKind, TipHardness},
    };
    use KeyCode::*;
    if review.mode != "profiles" || !review.full_size || review.elapsed < 8. {
        return;
    }
    let take = review.snapshots / PROFILE_FRAMES;
    let i = review.snapshots % PROFILE_FRAMES;
    if take == 9 {
        if review.output.join("profiles-stop-8.rgba").exists() {
            fs::write(review.output.join("profiles.csv"), rows.as_bytes()).unwrap();
            exit.write(AppExit::Success);
        }
        return;
    }
    let mut profile = CueKind::default().default_profile();
    profile.hardness = 5 + (take / 3) as u8;
    profile.tip = TipHardness::ALL[take % 3];
    if !(21..=43).contains(&i) {
        keys.reset_all();
    }
    buttons.reset_all();
    let mut click = |action: Action, offset: f32| {
        let (_, at, node) = actions.iter().find(|(a, _, _)| **a == action).unwrap();
        assert!(node.size().x > 0.);
        window.set_cursor_position(Some(at.translation + Vec2::X * offset * node.size().x));
        buttons.press(MouseButton::Left);
    };
    let step =
        |ms| bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(ms));
    match i {
        0 => {
            commands.insert_resource(step(20));
            session.reset();
            keys.press(F2);
        }
        1 if take % 2 == 0 => click(Action::Page(4), 0.),
        1..=4 if take % 2 == 1 => keys.press(Tab),
        5..=7 if take == 0 => {
            if i != 5 || settings.cue() != CueKind::Snooker {
                keys.press(KeyC);
            }
            if i != 6 {
                let name = if i == 5 { "snooker" } else { "break" };
                frame(&mut commands, &review, format!("profiles-{name}"));
            }
        }
        9 => keys.press(Home),
        10 if take % 2 == 0 => click(Action::Slide(0), (profile.hardness as f32 - 6.) / 6.),
        10 if profile.hardness != 6 => keys.press(if profile.hardness < 6 {
            ArrowLeft
        } else {
            ArrowRight
        }),
        11 if take % 2 == 1 => keys.press(ArrowUp), // Tip is last, even with the bend slider.
        12 if take % 2 == 0 => click(Action::Tip(profile.tip), 0.),
        12 if profile.tip != TipHardness::Medium => {
            keys.press(if profile.tip == TipHardness::Soft {
                ArrowLeft
            } else {
                ArrowRight
            })
        }
        14 => {
            // Home reset the draft. The profile comparison uses a fixed 1000 ct/s reference.
            settings.draft.as_mut().unwrap().aim.natural_cps = 1000.;
            assert_eq!(settings.profile(), profile);
            frame(&mut commands, &review, format!("profiles-panel-{take}"));
        }
        15 if take % 2 == 0 => click(Action::Apply, 0.),
        15 => keys.press(F2),
        18 => {
            assert_eq!(settings.cue(), CueKind::default());
            assert_eq!(settings.profile(), profile);
            if take == 4 {
                frame(&mut commands, &review, "profiles-hud".into());
            }
        }
        20..=24 => {
            keys.press(KeyS);
            motion.delta.y = 9.98;
        }
        29..=33 => motion.delta.y = -9.98,
        34 => assert_eq!(sim.tick(), 1),
        43 => {
            let impact = replay.clip.as_ref().unwrap().impact;
            assert_eq!(impact.profile, profile);
            let setup = session.setup();
            let start = setup.practice.cue_ball().position.x;
            let r = setup.table.ball_radius_m;
            let cos = 1. / billiards_domain::CUE_SLOPE.hypot(1.);
            let follow_mm = ((cue.translation.x - start) / cos + r) * 1000.;
            let speeds = controls::preview_speeds(
                impact.cue,
                profile,
                settings.speed_limit(setup.cloth.max_speed_mps),
            );
            if rows.is_empty() {
                rows.push_str("hardness,flex,tip,light_500_mps,natural_1000_mps,firm_2000_mps,actual_499_mps,follow_mm,stop_cm\n");
            }
            rows.push_str(&format!(
                "{},{},{:?},{:.6},{:.6},{:.6},{:.6},{follow_mm:.3},",
                profile.hardness,
                10 - profile.hardness,
                profile.tip,
                speeds[0],
                speeds[1],
                speeds[2],
                impact.shot.speed_mps
            ));
            keys.release(KeyS);
        }
        // Run to rest without capturing hundreds of frames of slow roll.
        46 => commands.insert_resource(step(160)),
        79 => {
            let report = session.last_report().expect("profile stroke settled");
            let distance =
                sim.balls["cue"].position.x - session.setup().practice.cue_ball().position.x;
            assert!((report.cue_path_m - distance).abs() < 1e-5);
            rows.push_str(&format!("{:.3}\n", distance * 100.));
            frame(&mut commands, &review, format!("profiles-stop-{take}"));
        }
        _ => {}
    }
    if (24..=44).contains(&i) {
        frame(&mut commands, &review, format!("profiles-{take}-{i:02}"));
    }
    review.snapshots += 1;
}

#[cfg(feature = "review-delivery")]
fn dry_run_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    controls: Res<controls::Controls>,
    settings: Res<crate::settings::Settings>,
    sim: Res<SimState>,
    replay: Res<crate::replay::Replay>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    use KeyCode::*;
    if review.mode != "dry-run" || !review.full_size || review.elapsed < 8. {
        return;
    }
    let i = review.snapshots;
    assert!(!sim.moving && replay.clip.is_none() && controls.last_shot.is_none());
    match i {
        0 => {
            keys.reset_all();
            keys.press(F2);
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(20),
            ));
        }
        2 | 4 | 6 => {
            keys.reset(Tab);
            keys.press(Tab);
        }
        10 => frame(&mut commands, &review, "dry-run-panel".into()),
        12 => keys.press(KeyK),
        15..=44 => {
            let step = [24., 19., 30.][(i - 15) / 10];
            match (i - 15) % 10 {
                0 => {
                    keys.press(KeyS);
                    motion.delta.y = step * 5.;
                }
                1 if i == 16 => frame(&mut commands, &review, "dry-run-pull".into()),
                2..=6 => motion.delta.y = -step,
                7 if i == 22 => frame(&mut commands, &review, "dry-run-hit".into()),
                8 => keys.release(KeyS),
                _ => {}
            }
        }
        49 => {
            assert!((settings.draft.as_ref().unwrap().aim.natural_cps - 1200.).abs() < 0.01);
            frame(&mut commands, &review, "dry-run-result".into());
        }
        54 => keys.press(Enter),
        56.. => {
            assert!((settings.aim().natural_cps - 1200.).abs() < 0.01);
            if review.output.join("dry-run-result.rgba").exists() {
                exit.write(AppExit::Success);
            }
            return;
        }
        _ => {}
    }
    review.snapshots += 1;
}

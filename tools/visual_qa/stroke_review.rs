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
                    let expected = [0.5, 1.2, 4.5, 2.4, 10.991667][take]
                        * shot.tip.speed_factor(session.setup().table.ball_mass_kg);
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

// Capture the same PCM passed to Bevy. The review process itself is muted.
#[cfg(feature = "review-delivery")]
fn capture_impact(
    review: Res<Review>,
    sounds: Res<Assets<crate::strike_audio::StrikeSound>>,
    players: Query<
        (
            &AudioPlayer<crate::strike_audio::StrikeSound>,
            &PlaybackSettings,
        ),
        Added<AudioPlayer<crate::strike_audio::StrikeSound>>,
    >,
) {
    for (source, settings) in &players {
        assert_ne!(review.mode, "dry-run");
        if review.mode == "delivery" {
            let idx = review.snapshots - 1;
            assert_eq!(idx % TAKE_FRAMES, 33);
            let path = review
                .output
                .join(format!("impact-{}.f32le", idx / TAKE_FRAMES));
            assert!(!path.exists(), "duplicate impact");
            let pcm: Vec<u8> = sounds
                .get(&source.0)
                .unwrap()
                .decoder()
                .flat_map(|sample| (sample * settings.volume.to_linear()).to_le_bytes())
                .collect();
            fs::write(path, pcm).unwrap();
        }
    }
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

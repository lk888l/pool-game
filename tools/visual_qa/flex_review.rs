// Three snooker profiles, each using the same S reports at four contacts.
// Capture the live rear view and seek the game's clip for the other cameras.
const FLEX_NAMES: [&str; 4] = ["centre", "draw", "follow", "right"];
const FLEX_HIT: usize = 46;

// The 50 fps review uses 960 stereo sample frames per video frame. Keep
// absolute contact times through the mix, then fold down for the mono edit.
#[cfg(feature = "review-sampled")]
fn flex_pcm(
    mix: &mut crate::strike_audio::Mixer,
    bank: &crate::strike_audio::Bank,
    volume: f32,
    frames: usize,
) -> Vec<f32> {
    (0..frames * 960)
        .map(|_| {
            let lr = mix.next(bank);
            (lr.x + lr.y) * 0.5 * volume
        })
        .collect()
}

fn flex_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    actions: Query<(&crate::panel::Action, &UiGlobalTransform, &ComputedNode)>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut events: MessageWriter<bevy::window::WindowEvent>,
    mut settings: ResMut<crate::settings::Settings>,
    mut session: ResMut<Session>,
    mut sim: ResMut<SimState>,
    mut replay: ResMut<crate::replay::Replay>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
    #[cfg(feature = "review-sampled")] bank: Res<crate::strike_audio::Bank>,
    #[cfg(not(feature = "review-sampled"))] banks: (
        Res<crate::strike_audio::StrikeBank>,
        Res<crate::strike_audio::TableBank>,
    ),
    mut summary: Local<String>,
) {
    use crate::settings::{CueKind, SideSpinMode};
    use KeyCode::*;
    if review.mode != "flex" || !review.full_size || review.elapsed < 8. {
        return;
    }
    let take = review.layout;
    let i = review.snapshots;
    let hard = 7 - (take / 4) as u8;
    let kind = take % 4;
    let test_mm = [0., 2., 6.][take / 4];
    let name = FLEX_NAMES[kind];
    let frames = if kind == 0 { 144 } else { 100 };
    let hit_frame = if kind == 0 { 100 } else { 16 };
    let rate = if kind == 0 { 200. } else { 100. };
    let clock =
        |ms| bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(ms));
    let shot_time = |i: usize| (i as f64 - hit_frame as f64) / rate;
    if !matches!(review.stage, Stage::Aim) || !(21..=60).contains(&i) {
        keys.reset_all();
    }
    buttons.reset_all();
    match review.stage {
        Stage::Load => {
            if session.reset_pending() || session.phase() != SessionPhase::Ready {
                return;
            }
            assert_eq!(session.setup().practice.id, "straight");
            settings.open(&session);
            let draft = settings.draft.as_mut().unwrap();
            draft.cue = CueKind::Snooker;
            draft.cue_profiles.edit(draft.cue).hardness = hard;
            draft.aim.natural_cps = 1000.;
            draft.aim.stroke_scale = 0.55;
            draft.aim.side_spin_mode = SideSpinMode::Parallel;
            settings.accept(&mut session);
            let at = if matches!(kind, 1 | 2) {
                Point::new(-0.07, 0.)
            } else {
                Point::new(0.50, 0.40)
            };
            assert!(session.place_ball(&mut sim, "cue", Point::new(-0.25, 0.)));
            assert!(session.place_ball(&mut sim, "object", at));
            commands.insert_resource(clock(20));
            review.stage = Stage::Aim;
        }
        Stage::Aim => {
            let step = if matches!(kind, 1 | 2) { 30. } else { 40. };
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
                0 if kind == 0 => keys.press(F2),
                1..=4 if kind == 0 => keys.press(Tab),
                5 if kind == 0 => {
                    assert_eq!(settings.draft.as_ref().unwrap().page, 4);
                    assert_eq!(settings.profile().bend_mm, None);
                    frame(&mut commands, &review, format!("flex-panel-{hard}"));
                }
                6 | 8 if kind == 0 => {
                    let (_, at, node) = actions
                        .iter()
                        .find(|(a, _, _)| **a == crate::panel::Action::Slide(1))
                        .unwrap();
                    let width = node.size().x;
                    assert!(width > 180.);
                    let x = (width * test_mm / 6.).clamp(1., width - 1.);
                    window.set_cursor_position(Some(at.translation + Vec2::X * (x - width * 0.5)));
                    buttons.press(if i == 6 {
                        MouseButton::Left
                    } else {
                        MouseButton::Right
                    });
                }
                7 if kind == 0 => {
                    assert_eq!(settings.profile().bend_mm, Some(test_mm));
                    frame(&mut commands, &review, format!("flex-adjusted-{hard}"));
                }
                9 if kind == 0 => {
                    assert_eq!(settings.profile().bend_mm, None);
                    assert_eq!(settings.profile().hardness, hard);
                    keys.press(Escape);
                }
                8 => keys.press(KeyG),
                10 if kind == 0 => keys.press(KeyG),
                10 if kind != 0 => {
                    keys.press(KeyE);
                    motion.delta = [
                        Vec2::ZERO,
                        Vec2::Y * 128.,
                        Vec2::NEG_Y * 128.,
                        Vec2::X * 160.,
                    ][kind];
                }
                20..=31 => {
                    keys.press(KeyS);
                    let w = [1., 2., 3., 4., 5., 5., 5., 5., 4., 3., 2., 1.][i - 20];
                    report(step * (7.5 / 40.) * w);
                }
                37..=41 => report(-step * [0.1, 0.3, 0.5, 0.7, 0.9][i - 37]),
                42..=FLEX_HIT => report(-step),
                47..=50 => {
                    if i == 47 {
                        assert_eq!(sim.tick(), 1);
                    }
                    report(-step * [0.8, 0.55, 0.3, 0.1][i - 47]);
                }
                61 => keys.release(KeyS),
                87 => {
                    commands.insert_resource(clock(200));
                    review.stage = Stage::Observe;
                }
                _ => {}
            }
            if kind == 0 && (12..87).contains(&i) {
                frame(
                    &mut commands,
                    &review,
                    format!("flex-live-{hard}-{:03}", i - 12),
                );
            }
            review.snapshots += 1;
        }
        Stage::Observe if session.phase() == SessionPhase::Ready => {
            use billiards_sim::{HZ, ImpactKind, launch_velocity};
            use std::fmt::Write;
            let clip = replay.clip.as_ref().unwrap();
            let impact = clip.impact;
            let report = session.last_report().unwrap();
            assert_eq!(report.command, impact.shot);
            assert_eq!(report.impacts, clip.contacts);
            assert_eq!(impact.profile.hardness, hard);
            assert_eq!(impact.shot.tip_grip, 1.);
            assert!((impact.flex.peak_m * 1000. - (10.5 - f32::from(hard))).abs() < 1e-5);
            let tip = impact.shot.tip;
            assert_eq!(
                (tip.side, tip.height),
                [(0., 0.), (0., -0.4), (0., 0.4), (0.5, 0.)][kind]
            );
            let setup = session.setup();
            let v = launch_velocity(impact.shot, setup.table.ball_radius_m, &setup.cloth).unwrap();
            let pose = |dt| clip.pose("cue", clip.strike_time() + dt).unwrap().position;
            let mut track = String::from("shot_s,gap_before_contact_mm,bend_mm,x_m,z_m\n");
            for j in 0..frames {
                let t = shot_time(j);
                let play = clip.strike_time() + t;
                let gap = if t >= 0. {
                    0.
                } else {
                    clip.cue_gap(play) * 1000.
                };
                let b = pose(t);
                writeln!(
                    track,
                    "{t:.5},{gap:.4},{:.5},{:.7},{:.7}",
                    clip.bend_m(play) * 1000.,
                    b.x,
                    b.z
                )
                .unwrap();
            }
            // A paused seek is silent. Recreate forward playback at each rate
            // from the recorded contacts, retaining the original sample pitch.
            let write_audio = |key: &str, repeat: usize| {
                #[cfg(feature = "review-sampled")]
                let data = {
                    let mut mix = crate::strike_audio::Mixer::default();
                    let onset = (hit_frame * repeat * 960) as u64;
                    mix.schedule(
                        onset,
                        bank.cue(impact, clip.audio_take, default(), clip.anchor),
                    );
                    for hit in &clip.contacts {
                        if let Some(voice) = bank.contact(hit, clip.audio_take, default()) {
                            let offset = (hit.time_secs() * rate * (repeat * 960) as f64).round();
                            mix.schedule(onset + offset as u64, voice);
                        }
                    }
                    flex_pcm(
                        &mut mix,
                        &bank,
                        settings.aim().strike_volume,
                        frames * repeat,
                    )
                };
                #[cfg(not(feature = "review-sampled"))]
                let data = {
                    let mut data = vec![0_f32; frames * repeat * 960];
                    let time = |j: usize| (j as f64 / repeat as f64 - hit_frame as f64) / rate;
                    for j in 0..frames * repeat {
                        let mut add = |sound: crate::strike_audio::StrikeSound| {
                            for (a, b) in data[j * 960..].iter_mut().zip(sound.decoder()) {
                                *a += b * settings.aim().strike_volume;
                            }
                        };
                        if j == hit_frame * repeat {
                            add(banks.0.sound(impact));
                        }
                        if let Some(sound) = banks.1.sound(clip.contacts.iter().filter(|e| {
                            j > 0 && time(j - 1) < e.time_secs() && e.time_secs() <= time(j)
                        })) {
                            add(sound);
                        }
                    }
                    data
                };
                assert!(data.iter().all(|x| x.is_finite() && x.abs() < 1.));
                fs::write(
                    review.output.join(format!("flex-{key}-{hard}.f32le")),
                    data.into_iter()
                        .flat_map(f32::to_le_bytes)
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            };
            write_audio(name, 1);
            if kind == 0 && hard == 6 {
                write_audio("detail", 2);
            }
            fs::write(review.output.join(format!("flex-{name}-{hard}.csv")), track).unwrap();
            let mut travel = [String::new(), String::new()];
            let mut lateral = String::new();
            let mut turn = String::new();
            let mut bank = String::new();
            if matches!(kind, 1 | 2) {
                let hit = clip
                    .contacts
                    .iter()
                    .find(|e| e.ball == "cue" && matches!(e.kind, ImpactKind::Ball(_)))
                    .unwrap();
                travel = [0.2, 0.55].map(|dt| {
                    let mm = 1000. * (pose(hit.time_secs() + dt).x - hit.position.x);
                    assert!(mm * tip.height > 0.);
                    format!("{mm:.4}")
                });
            } else if kind == 3 {
                let rail = clip
                    .contacts
                    .iter()
                    .find(|e| e.ball == "cue" && e.kind == ImpactKind::Cushion)
                    .unwrap();
                bank = format!(
                    "{:.5}",
                    rail.outgoing.z.atan2(-rail.outgoing.x).to_degrees()
                );
                for k in 1..=240 {
                    let b = pose(k as f64 / HZ);
                    if b.x >= 0.25 {
                        let a = pose((k - 1) as f64 / HZ);
                        lateral =
                            format!("{:.5}", 1000. * a.z.lerp(b.z, (0.25 - a.x) / (b.x - a.x)));
                        let tangent = (b.z - a.z).atan2(b.x - a.x);
                        let change = (tangent - v.linear.z.atan2(v.linear.x)).to_degrees();
                        assert!(change > 0.);
                        turn = format!("{change:.5}");
                        break;
                    }
                }
                assert!(!lateral.is_empty());
            }
            if summary.is_empty() {
                summary.push_str("hardness,flex,shot,hand_ratio,bend_mm,release,input_mps,launch_mps,impulse_ns,roll_rad_s,side_rad_s,travel_200ms_mm,travel_550ms_mm,lateral_50cm_mm,turn_50cm_deg,bank_deg\n");
            }
            writeln!(summary, "{hard},{},{name},{:.1},{:.3},{:.6},{:.6},{:.6},{:.6},{:.4},{:.4},{},{},{lateral},{turn},{bank}",
                10-hard, if matches!(kind, 1 | 2) { 1.5 } else { 2. },
                impact.flex.peak_m * 1000., impact.flex.release, impact.shot.speed_mps,
                clip.launch_speed_mps, impact.impulse_ns, -v.angular.z, v.angular.y, travel[0], travel[1]).unwrap();
            let start = clip.strike_time() + shot_time(0);
            replay.request(&session);
            let player = replay.player.as_mut().unwrap();
            player.time = start;
            player.paused = true;
            review.snapshots = 0;
            review.timer = 0.;
            review.stage = Stage::Finish;
            commands.insert_resource(clock(20));
        }
        Stage::Finish if review.timer > 0.25 && i < frames => {
            let t = replay.clip.as_ref().unwrap().strike_time() + shot_time(i);
            replay.player.as_mut().unwrap().time = t;
            frame(&mut commands, &review, format!("flex-{name}-{hard}-{i:03}"));
            review.snapshots += 1;
        }
        Stage::Finish if i == frames => {
            if !review
                .output
                .join(format!("flex-{name}-{hard}-{:03}.rgba", frames - 1))
                .exists()
            {
                return;
            }
            if take == 11 {
                fs::write(review.output.join("flex.csv"), summary.as_bytes()).unwrap();
                exit.write(AppExit::Success);
            } else {
                replay.player = None;
                session.reset();
                review.layout += 1;
                review.snapshots = 0;
                review.stage = Stage::Load;
            }
        }
        _ => {}
    }
}

// Collect the events delivered during the live take, independently of the
// replay export. Mix after the last frame so late-reported contacts retain
// their original onset even when the hidden window runs faster than audio.
#[cfg(feature = "review-sampled")]
fn flex_audio(
    review: Res<Review>,
    mut strikes: MessageReader<crate::impact::CueImpact>,
    mut contacts: MessageReader<crate::replay::TableImpact>,
    replay: Res<crate::replay::Replay>,
    bank: Res<crate::strike_audio::Bank>,
    settings: Res<crate::settings::Settings>,
    mut mix: Local<crate::strike_audio::Mixer>,
    mut count: Local<usize>,
) {
    if !matches!(review.stage, Stage::Aim) || !(13..=87).contains(&review.snapshots) {
        strikes.clear();
        contacts.clear();
        return;
    }
    let i = review.snapshots - 13;
    if i == 0 {
        *count = 0;
        *mix = default();
    }
    let onset = ((FLEX_HIT - 12) * 960) as u64;
    for &strike in strikes.read() {
        assert_eq!(i, FLEX_HIT - 12);
        let clip = replay.clip.as_ref().unwrap();
        assert_eq!(strike, clip.impact);
        mix.schedule(
            onset,
            bank.cue(strike, clip.audio_take, default(), clip.anchor),
        );
        *count += 1;
    }
    for crate::replay::TableImpact(hit) in contacts.read() {
        let take = replay.clip.as_ref().unwrap().audio_take;
        if let Some(voice) = bank.contact(hit, take, default()) {
            mix.schedule(onset + (hit.time_secs() * 48_000.).round() as u64, voice);
        }
    }
    if i == 74 {
        assert_eq!(*count, 1);
        if review.layout.is_multiple_of(4) {
            let hard = 7 - review.layout / 4;
            let pcm = flex_pcm(&mut mix, &bank, settings.aim().strike_volume, 75);
            assert!(pcm.iter().all(|x| x.is_finite() && x.abs() < 1.));
            fs::write(
                review.output.join(format!("flex-live-{hard}.f32le")),
                pcm.into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
    }
}

// Older workspaces used an individual Bevy player per contact.
#[cfg(not(feature = "review-sampled"))]
fn flex_audio(
    review: Res<Review>,
    sounds: Res<Assets<crate::strike_audio::StrikeSound>>,
    players: Query<
        (
            &AudioPlayer<crate::strike_audio::StrikeSound>,
            &PlaybackSettings,
            Has<crate::strike_audio::CueVoice>,
        ),
        Added<AudioPlayer<crate::strike_audio::StrikeSound>>,
    >,
    mut pcm: Local<Vec<f32>>,
    mut count: Local<usize>,
) {
    if !matches!(review.stage, Stage::Aim) || !(13..=87).contains(&review.snapshots) {
        return;
    }
    let i = review.snapshots - 13;
    if i == 0 {
        *count = 0;
        pcm.clear();
        pcm.resize(75 * 960, 0.);
    }
    for (source, settings, cue) in &players {
        if cue {
            assert_eq!(i, FLEX_HIT - 12);
            *count += 1;
        }
        let sound = sounds.get(&source.0).unwrap();
        for (sample, value) in pcm[960 * i..].iter_mut().zip(sound.decoder()) {
            *sample += value * settings.volume.to_linear();
        }
    }
    if i == 74 {
        assert_eq!(*count, 1);
        if review.layout % 4 == 0 {
            let hard = 7 - review.layout / 4;
            assert!(pcm.iter().all(|x| x.is_finite() && x.abs() < 1.));
            fs::write(
                review.output.join(format!("flex-live-{hard}.f32le")),
                pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>(),
            )
            .unwrap();
        }
    }
}

fn flex_camera(
    review: Res<Review>,
    session: Res<Session>,
    mut camera: Single<(&mut Transform, &mut Projection), With<Camera3d>>,
    mut roots: Query<&mut Visibility, (With<Node>, Without<ChildOf>)>,
) {
    let finish = matches!(review.stage, Stage::Finish);
    let hide = finish || (matches!(review.stage, Stage::Aim) && review.snapshots >= 12);
    for mut visibility in &mut roots {
        if hide {
            *visibility = Visibility::Hidden;
        } else if review.snapshots == 0 && matches!(review.stage, Stage::Aim | Stage::Load) {
            *visibility = Visibility::Inherited;
        }
    }
    if !finish {
        return;
    }
    let y = session.setup().table.height_m;
    let (at, offset, fov) = match review.layout % 4 {
        0 => (
            Vec3::new(-0.77, y + 0.055, 0.),
            Vec3::new(0., 0.096, 1.72),
            25.,
        ),
        1 => (Vec3::new(-0.205, y, 0.), Vec3::new(0., 1.2, 0.001), 20.),
        2 => (Vec3::new(-0.035, y, 0.), Vec3::new(0., 1.2, 0.001), 20.),
        _ => (Vec3::new(0.46, y, 0.), Vec3::new(0., 2.4, 0.001), 25.),
    };
    *camera.0 = Transform::from_translation(at + offset).looking_at(at, Vec3::Y);
    if let Projection::Custom(lens) = &mut *camera.1 {
        let p = lens.get_mut::<PerspectiveProjection>().unwrap();
        p.fov = f32::to_radians(fov);
        p.near = 0.008;
    }
}

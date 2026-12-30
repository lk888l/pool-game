// Drive real settings, angle input and test strokes in a private copy.
// The camera is the only scene override. Replay poses and cue travel come
// from the same 240 Hz clip used by the in-game R key.
const FLIGHT_FRAMES: usize = 120;
const FLIGHT_TAKES: usize = 5;

fn flight_sample(take: usize, i: usize) -> f64 {
    let (start, rate) = match take {
        0 | 1 => (-0.095, 240.),
        2 => (0.008, 240.),
        3 => (-0.054, 480.),
        _ => (0.086, 240.),
    };
    start + i as f64 / rate
}

fn flight_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut controls: ResMut<controls::Controls>,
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
) {
    use crate::settings::CueKind;
    use KeyCode::*;
    if review.mode != "flight" || !review.full_size || review.elapsed < 8. {
        return;
    }
    let take = review.layout;
    let i = review.snapshots;
    let clock =
        |ms| bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(ms));
    let angle = match take {
        2 => billiards_domain::DEFAULT_ELEVATION_RAD,
        3 => 14_f32.to_radians(),
        _ => 30_f32.to_radians(),
    };
    keys.reset_all();
    match review.stage {
        Stage::Load => {
            if session.reset_pending() || session.phase() != SessionPhase::Ready {
                return;
            }
            let cue = match take {
                2 => CueKind::Break,
                3 => CueKind::default(),
                _ => CueKind::Jump,
            };
            for _ in CueKind::ALL {
                if settings.cue() == cue {
                    break;
                }
                settings.cycle_cue();
            }
            assert_eq!(settings.cue(), cue);
            if take < 2 {
                // Same clear / rising contact pair as the simulator's flight tests.
                let separation = if take == 0 { 0.28 } else { 0.15 };
                let at = sim.balls["cue"].position + Point::new(separation, 0.);
                assert!(session.place_ball(&mut sim, "1", at));
            } else if take >= 3 {
                let at = if take == 3 {
                    Point::new(0.046, 0.385)
                } else {
                    Point::new(0., -0.215)
                };
                assert!(session.place_ball(&mut sim, "cue", at));
                controls.yaw = std::f32::consts::FRAC_PI_2;
            }
            commands.insert_resource(clock(16));
            review.stage = Stage::Aim;
            review.timer = 0.;
        }
        Stage::Aim if take == 0 && i < 9 => {
            match i {
                0 => {
                    keys.press(KeyH);
                    frame(&mut commands, &review, "flight-help".into());
                }
                1 => keys.press(F2),
                2 => frame(&mut commands, &review, "flight-options".into()),
                3 => keys.press(Escape),
                4 => {}
                5 | 6 => {
                    keys.press(KeyB);
                    let (deg, name) = if i == 5 {
                        (11.7, "aligned")
                    } else {
                        (65., "steep")
                    };
                    motion.delta.y = -(deg - controls.cue_angle().to_degrees()) / 0.2;
                    frame(&mut commands, &review, format!("flight-{name}"));
                }
                7 => keys.press(Escape),
                _ => {}
            }
            review.snapshots += 1;
        }
        Stage::Aim if review.timer > 0.2 => {
            review.snapshots = 0;
            if take != 2 {
                keys.press(KeyB);
                motion.delta.y =
                    -(angle - billiards_domain::DEFAULT_ELEVATION_RAD) / 0.2_f32.to_radians();
            }
            if take == 0 {
                frame(&mut commands, &review, "flight-angle".into());
            }
            review.stage = Stage::Backswing;
        }
        Stage::Backswing => {
            assert!(
                (controls.cue_angle() - angle).abs() < 1e-5,
                "take {take}, angle {}",
                controls.cue_angle()
            );
            review.stage = Stage::Strike;
        }
        Stage::Strike => {
            keys.press(ShiftLeft);
            keys.press(KeyT);
            commands.insert_resource(clock(160));
            review.stage = Stage::Observe;
        }
        Stage::Observe
            if session.phase() == SessionPhase::Ready && session.last_report().is_some() =>
        {
            let clip = replay.clip.as_ref().unwrap();
            assert!((clip.impact.shot.elevation_rad - angle).abs() < 1e-5);
            use billiards_sim::ImpactKind;
            let report = session.last_report().unwrap();
            assert_eq!(clip.contacts, report.impacts);
            assert_eq!(clip.launch_speed_mps, report.launch_speed_mps);
            // Unlike the two manually placed jump targets, the rack apex
            // has a shuffled number on the Chinese table.
            let target = if take == 2 {
                session.setup().practice.balls[1].id.as_str()
            } else {
                "1"
            };
            let front = clip.contacts.iter().find(|hit| {
                hit.ball == "cue"
                    && hit.time_secs() < 0.20
                    && matches!(&hit.kind, ImpactKind::Ball(id) if id == target)
            });
            match take {
                0 => {
                    let setup = session.setup();
                    let v = billiards_sim::launch_velocity(
                        clip.impact.shot,
                        setup.table.ball_radius_m,
                        &setup.cloth,
                    )
                    .unwrap();
                    let peak = v.linear.y.powi(2) / (2. * billiards_sim::GRAVITY);
                    assert!(front.is_none() && peak > 2. * setup.table.ball_radius_m);
                    assert!((report.cue_peak_m - peak).abs() < 0.0001);
                }
                1 => assert!(front.is_some_and(|hit| hit.incoming.y > 0.)),
                2 => assert!(
                    front.is_some_and(|hit| {
                        // A backward rebound with at least 3 mm of lift.
                        hit.outgoing.x < 0.
                            && hit.outgoing.y > (2. * billiards_sim::GRAVITY * 0.003).sqrt()
                    }),
                    "apex {target}, first hit {front:?}"
                ),
                3 => {
                    assert!(clip.contacts.iter().any(|hit| {
                        hit.ball == "cue" && hit.kind == ImpactKind::Jaw && hit.outgoing.y > 1.
                    }));
                    assert!(report.facts.iter().any(
                        |f| matches!(&f.kind, FactKind::OutOfBounds { ball } if ball == "cue")
                    ));
                }
                4 => {
                    assert!(report.facts.iter().any(
                        |f| matches!(&f.kind, FactKind::Pocketed { ball, .. } if ball == "cue")
                    ))
                }
                _ => unreachable!(),
            }
            #[cfg(not(feature = "review-sampled"))]
            let mut pcm = vec![0_f32; FLIGHT_FRAMES * 1600];
            let mut samples = String::from("frame,shot_s,x,z,height_mm\n");
            let start = flight_sample(take, 0);
            #[cfg(feature = "review-sampled")]
            let pcm: Vec<f32> = {
                let mut mix = crate::strike_audio::Mixer::default();
                let step = flight_sample(take, 1) - start;
                let sample = |time: f64| ((time - start) / step * 1600.).round() as u64;
                if start <= 0. {
                    mix.schedule(
                        sample(0.),
                        bank.cue(clip.impact, clip.audio_take, default(), clip.anchor),
                    );
                }
                for hit in &clip.contacts {
                    let t = hit.time_secs();
                    if t >= start
                        && t < flight_sample(take, FLIGHT_FRAMES)
                        && let Some(voice) = bank.contact(hit, clip.audio_take, default())
                    {
                        mix.schedule(sample(t), voice);
                    }
                }
                (0..FLIGHT_FRAMES * 1600)
                    .map(|_| {
                        let lr = mix.next(&bank);
                        (lr.x + lr.y) * 0.5 * 0.7
                    })
                    .collect()
            };
            let r = session.setup().table.ball_radius_m;
            for f in 0..FLIGHT_FRAMES {
                let t = flight_sample(take, f);
                if let Some(b) = clip.pose("cue", clip.strike_time() + t) {
                    samples.push_str(&format!(
                        "{f},{t:.7},{:.6},{:.6},{:.4}\n",
                        b.position.x,
                        b.position.z,
                        (b.position.y - r) * 1000.
                    ));
                }
                #[cfg(not(feature = "review-sampled"))]
                {
                    let next = flight_sample(take, f + 1);
                    let mut add = |sound: crate::strike_audio::StrikeSound| {
                        for (a, b) in pcm[1600 * f..].iter_mut().zip(sound.decoder()) {
                            *a += b * 0.7;
                        }
                    };
                    if start <= 0. && t <= 0. && next > 0. {
                        add(banks.0.sound(clip.impact));
                    }
                    if let Some(sound) = banks.1.sound(
                        clip.contacts
                            .iter()
                            .filter(|e| t <= e.time_secs() && e.time_secs() < next),
                    ) {
                        add(sound);
                    }
                }
            }
            assert!(pcm.iter().all(|x| x.is_finite() && x.abs() <= 1.));
            fs::write(
                review.output.join(format!("flight-{take}.f32le")),
                pcm.into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            fs::write(review.output.join(format!("flight-{take}.csv")), samples).unwrap();
            info!(
                "Flight {take}, angle {:.2}, contacts {}",
                angle.to_degrees(),
                clip.contacts.len()
            );
            replay.request(&session);
            let start = replay.clip.as_ref().unwrap().strike_time() + start;
            let player = replay.player.as_mut().unwrap();
            player.paused = true;
            player.time = start;
            review.stage = Stage::Finish;
            review.timer = 0.;
            commands.insert_resource(clock(16));
        }
        Stage::Finish if review.timer > 0.25 && i < FLIGHT_FRAMES => {
            let t = replay.clip.as_ref().unwrap().strike_time() + flight_sample(take, i);
            let player = replay.player.as_mut().unwrap();
            player.time = t;
            player.paused = true;
            frame(&mut commands, &review, format!("flight-{take}-{i:03}"));
            review.snapshots += 1;
        }
        Stage::Finish if i == FLIGHT_FRAMES => {
            let last = review
                .output
                .join(format!("flight-{take}-{:03}.rgba", i - 1));
            if !last.exists() {
                return;
            }
            if take + 1 == FLIGHT_TAKES {
                exit.write(AppExit::Success);
                return;
            }
            replay.player = None;
            session.reset();
            review.layout += 1;
            review.snapshots = 0;
            review.stage = Stage::Load;
        }
        _ => {}
    }
}

fn flight_camera(
    review: Res<Review>,
    mut camera: Single<(&mut Transform, &mut Projection), With<Camera3d>>,
    mut roots: Query<&mut Visibility, (With<Node>, Without<ChildOf>)>,
) {
    if !matches!(review.stage, Stage::Finish) {
        return;
    }
    for mut vis in &mut roots {
        *vis = Visibility::Hidden;
    }
    let (eye, at, fov) = match review.layout {
        0 => (
            Vec3::new(-0.12, 1.075, 1.33),
            Vec3::new(-0.22, 0.864, 0.),
            29.,
        ),
        1 => (
            Vec3::new(-0.33, 1.075, 1.24),
            Vec3::new(-0.39, 0.935, 0.),
            29.,
        ),
        2 => (Vec3::new(0.165, 1.19, 1.12), Vec3::new(0.52, 0.84, 0.), 32.),
        3 => (
            Vec3::new(-0.42, 1.18, 0.225),
            Vec3::new(-0.033, 0.905, 0.622),
            36.,
        ),
        4 if review.snapshots > 52 => (
            Vec3::new(0.05, 0.735, 1.34),
            Vec3::new(-0.06, 0.68, 0.73),
            35.,
        ),
        _ => (
            Vec3::new(-0.53, 1.19, 0.17),
            Vec3::new(0., 0.835, 0.49),
            36.,
        ),
    };
    *camera.0 = Transform::from_translation(eye).looking_at(at, Vec3::Y);
    if let Projection::Custom(lens) = &mut *camera.1 {
        let p = lens.get_mut::<PerspectiveProjection>().unwrap();
        p.fov = f32::to_radians(fov);
        p.near = 0.008;
    }
}

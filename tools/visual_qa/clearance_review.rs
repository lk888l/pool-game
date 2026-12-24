// Side-on inspection through the normal desktop input, simulation and replay.
// A real S stroke supplies the pose at impact and the post-impact delivery.
const CLEARANCE_CASES: [&str; 4] = ["lift", "rail", "ball", "mouth"];

fn clearance_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut controls: ResMut<controls::Controls>,
    mut session: ResMut<Session>,
    mut sim: ResMut<SimState>,
    mut replay: ResMut<crate::replay::Replay>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    if review.mode != "clearance" || !review.full_size || review.elapsed < 8. {
        return;
    }
    use KeyCode::*;
    let take = review.layout;
    let case = CLEARANCE_CASES[take];
    let t = &session.setup().table;
    let r = t.ball_radius_m;
    let clock =
        |ms| bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(ms));
    keys.reset_all();
    match review.stage {
        Stage::Load if !session.reset_pending() => {
            let start = match case {
                "lift" => Point::new(0.16 - t.length_m * 0.5, 0.),
                "rail" => Point::new(r - t.length_m * 0.5, 0.),
                "ball" => Point::new(-0.50, 0.),
                _ => Point::new(0., r - t.width_m * 0.5),
            };
            assert!(session.place_ball(&mut sim, "cue", start));
            if case == "ball" {
                assert!(session.place_ball(
                    &mut sim,
                    "1",
                    start - Point::new(2. * r + 0.00001, 0.)
                ));
            } else if case == "mouth" {
                controls.yaw = std::f32::consts::FRAC_PI_2;
            }
            commands.insert_resource(clock(20));
            review.timer = 0.;
            review.stage = Stage::Aim;
        }
        Stage::Aim if review.timer > 0.20 => {
            let angle = controls.cue_angle().to_degrees();
            let tip = controls.tip();
            println!(
                "QA {case}: angle={angle:.4} height={:.4} mm",
                tip.height * r * 1000.
            );
            assert!(controls.auto_adjusted());
            match case {
                "rail" => assert!((angle - 7.).abs() < 0.01 && (0.27..0.30).contains(&tip.height)),
                "ball" => assert!(angle > 15. && tip.height == 0.5),
                _ => assert!((3.72..7.).contains(&angle) && tip.height == 0.),
            }
            frame(&mut commands, &review, format!("clearance-{case}"));
            review.stage = Stage::Backswing;
        }
        Stage::Backswing if matches!(case, "rail" | "ball") => {
            keys.press(KeyS);
            motion.delta.y = 80.;
            review.stage = Stage::Strike;
        }
        Stage::Strike => {
            keys.press(KeyS);
            motion.delta.y = -100.;
            commands.insert_resource(clock(160));
            review.stage = Stage::Observe;
        }
        Stage::Observe if controls.holding_cue() => {
            keys.press(KeyS);
            motion.delta.y = -60.;
            if review.snapshots == 1 {
                keys.release(KeyS);
            }
            review.snapshots += 1;
        }
        Stage::Observe if session.phase() == SessionPhase::Ready => {
            let report = session.last_report().expect("shot recorded");
            let clip = replay.clip.as_ref().unwrap();
            assert_eq!(report.command, clip.impact.shot);
            assert_eq!(report.impacts, clip.contacts);
            let strike = clip.strike_time();
            replay.request(&session);
            let player = replay.player.as_mut().unwrap();
            player.paused = true;
            player.time = strike;
            review.snapshots = 0;
            review.stage = Stage::Finish;
            commands.insert_resource(clock(20));
        }
        Stage::Finish if review.snapshots < 2 => {
            let strike = replay.clip.as_ref().unwrap().strike_time();
            let player = replay.player.as_mut().unwrap();
            let (phase, offset) = if review.snapshots == 0 {
                ("contact", 0.)
            } else {
                ("follow", 0.055)
            };
            player.time = strike + offset;
            frame(&mut commands, &review, format!("clearance-{case}-{phase}"));
            review.snapshots += 1;
        }
        Stage::Backswing | Stage::Finish => {
            let suffix = if matches!(review.stage, Stage::Finish) {
                "-follow"
            } else {
                ""
            };
            if !review
                .output
                .join(format!("clearance-{case}{suffix}.rgba"))
                .exists()
            {
                return;
            }
            if take + 1 == CLEARANCE_CASES.len() {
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

fn clearance_camera(
    review: Res<Review>,
    session: Res<Session>,
    mut camera: Single<(&mut Transform, &mut Projection), With<Camera3d>>,
) {
    if matches!(review.stage, Stage::Load) {
        return;
    }
    let table = &session.setup().table;
    let y = table.height_m + 0.039;
    let (at, eye) = match CLEARANCE_CASES[review.layout] {
        "lift" => (Vec3::new(-1.20, y, 0.), Vec3::new(0., 0.030, 0.36)),
        "rail" => (Vec3::new(-1.26, y, 0.), Vec3::new(0., 0.009, 0.225)),
        "ball" => (Vec3::new(-0.530, y, 0.), Vec3::new(0., 0.007, 0.245)),
        _ => (Vec3::new(0., y, -0.647), Vec3::new(-0.24, 0.105, 0.12)),
    };
    *camera.0 = Transform::from_translation(at + eye).looking_at(at, Vec3::Y);
    if let Projection::Custom(lens) = &mut *camera.1 {
        let p = lens.get_mut::<PerspectiveProjection>().unwrap();
        p.fov = 29_f32.to_radians();
        p.near = 0.008;
    }
}

use crate::{controls, scene};
use bevy::{
    input::mouse::AccumulatedMouseMotion,
    prelude::*,
    render::{
        ExtractSchedule, MainWorld, RenderApp,
        render_resource::PipelineCache,
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
    winit::WinitSettings,
};
use billiards_domain::{BallRole, FactKind, Point};
use billiards_game::{Session, SessionPhase};
use billiards_sim::SimState;
use std::{fs, path::PathBuf};

pub struct VisualReview;
impl Plugin for VisualReview {
    fn build(&self, app: &mut App) {
        app.insert_resource(WinitSettings::continuous())
            .init_resource::<Review>()
            // Inject a single frame of input after the platform events, before
            // both the settings UI and the normal cue controls can consume it.
            .add_systems(
                PreUpdate,
                (
                    input,
                    free_play,
                    #[cfg(feature = "review-spin")]
                    spin_review,
                )
                    .chain()
                    .after(bevy::input::InputSystems)
                    .before(bevy::ui::UiSystems::Focus),
            )
            .add_systems(Update, review_view.after(scene::update_view))
            .add_systems(Last, release_pointer);
        if app.world().resource::<Review>().mode == "views" {
            app.sub_app_mut(RenderApp)
                .add_systems(ExtractSchedule, advance_view_clock);
        } else if matches!(
            app.world().resource::<Review>().mode.as_str(),
            "bench" | "bench16"
        ) {
            app.sub_app_mut(RenderApp)
                .add_systems(ExtractSchedule, check_measured_frame);
        } else if app.world().resource::<Review>().is_break() {
            app.add_systems(FixedPostUpdate, record_break_pose);
        }
    }
}

fn check_measured_frame(main: Res<MainWorld>, pipelines: Res<PipelineCache>) {
    // A partial scene during shader compilation is not a valid timing sample.
    if main.resource::<Review>().elapsed > 8. {
        assert!(
            pipelines.waiting_pipelines().next().is_none(),
            "pipeline still compiling during measurement"
        );
    }
}

fn advance_view_clock(mut main: ResMut<MainWorld>, pipelines: Res<PipelineCache>) {
    // The HUD can already render while the table and ball pipelines are still compiling.
    if main.resource::<Review>().full_size
        && pipelines.pipelines().next().is_some()
        && pipelines.waiting_pipelines().next().is_none()
    {
        let dt = main.resource::<Time<Real>>().delta_secs();
        let mut review = main.resource_mut::<Review>();
        review.elapsed += if review.quick { 0.1 } else { dt.min(1. / 30.) };
    }
}

#[derive(Copy, Clone)]
enum Stage {
    Load,
    Aim,
    Backswing,
    Strike,
    Observe,
    Finish,
}

#[derive(Resource)]
struct Review {
    full_size: bool,
    quick: bool,
    mode: String,
    output: PathBuf,
    elapsed: f32,
    stage: Stage,
    layout: usize,
    timer: f32,
    pan: f32,
    snapshots: usize,
    samples: Vec<f64>,
    trajectory: Vec<u8>,
}

impl Review {
    fn is_break(&self) -> bool {
        matches!(self.mode.as_str(), "break" | "opening" | "repeat")
    }
}

// Compare physics independently of GPU sampling. Ball IDs are in BTreeMap
// order. Each record has eleven little-endian f32 values and a pocket flag.
fn record_break_pose(mut review: ResMut<Review>, sim: Res<SimState>) {
    if !matches!(review.stage, Stage::Observe) || (!sim.moving && sim.facts.is_empty()) {
        return;
    }
    assert_eq!(sim.balls.len(), 16);
    for b in sim.balls.values() {
        for value in [b.position.x, b.position.z, b.velocity.x, b.velocity.z]
            .into_iter()
            .chain(b.angular_velocity)
            .chain(b.rotation)
        {
            assert!(value.is_finite());
            review.trajectory.extend_from_slice(&value.to_le_bytes());
        }
        review.trajectory.push(u8::from(b.pocketed));
    }
}

impl Default for Review {
    fn default() -> Self {
        Self {
            full_size: false,
            quick: std::env::var_os("BILLIARDS_QA_QUICK").is_some(),
            mode: std::env::var("BILLIARDS_QA_MODE").unwrap(),
            output: std::env::var_os("BILLIARDS_QA_OUT").unwrap().into(),
            elapsed: 0.,
            stage: Stage::Load,
            layout: 0,
            timer: 0.,
            pan: 0.,
            snapshots: 0,
            samples: Vec::new(),
            trajectory: Vec::new(),
        }
    }
}

fn frame(commands: &mut Commands, review: &Review, name: String) {
    let target = review.output.join(format!("{name}.rgba"));
    commands
        .spawn(Screenshot::primary_window())
        .observe(move |shot: On<ScreenshotCaptured>| {
            let img = shot.image.clone().try_into_dynamic().unwrap().into_rgba8();
            assert_eq!(
                img.dimensions(),
                (1920, 1080),
                "review requires physical 1080p"
            );
            fs::write(&target, img.as_raw()).unwrap();
        });
}

fn release_pointer(mut win: Single<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>) {
    win.0.focused = false;
    // Never forward a simulated cursor position to the desktop.
    win.0.set_cursor_position(None);
    win.1.grab_mode = CursorGrabMode::None;
    win.1.visible = true;
}

// Use the rendered camera and actual UI hit test, including the tray label's
// computed position. Do not directly edit the table or synthesize pocket facts.
fn free_play(
    mut review: ResMut<Review>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform, &Projection), With<Camera3d>>,
    captions: Query<(&Text, &UiGlobalTransform)>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut controls: ResMut<controls::Controls>,
    session: Res<Session>,
    sim: Res<SimState>,
    mut cue_before_shuffle: Local<Option<Point>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    if review.mode != "free" || !review.full_size || review.elapsed < 8. {
        return;
    }
    keys.reset_all();
    let mut drag = |p: Point, down| {
        let at = Vec3::new(p.x, 0.83, p.z);
        window.set_cursor_position(Some(camera.0.world_to_viewport(camera.1, at).unwrap()));
        if down {
            buttons.press(MouseButton::Left);
        } else {
            buttons.release(MouseButton::Left);
        }
    };
    let cue = sim.balls["cue"].position;
    let target = &sim.balls["9"];
    let start = Point::new(0., 0.28);
    let object = Point::new(0., 0.46);
    // Move well beyond the click tolerance from the previous shot's stop point.
    let scratch = Point::new(0., 0.55);
    match review.snapshots {
        0 => {
            assert_eq!(session.practice_count(), 1);
            assert_eq!(sim.balls.len(), 16);
            frame(&mut commands, &review, "free-opening".into());
        }
        1 => buttons.press(MouseButton::Left),
        2 => motion.delta = Vec2::new(80., -160.),
        3 => {
            assert_eq!(controls.yaw, 0.);
            let lens = match &*camera.2 {
                Projection::Perspective(lens) => Some(lens),
                Projection::Custom(lens) => lens.get::<PerspectiveProjection>(),
                _ => None,
            }
            .expect("lost cue view");
            assert!((22.0..23.0).contains(&lens.fov.to_degrees()));
            frame(&mut commands, &review, "free-zoom".into());
        }
        4 => buttons.release(MouseButton::Left),
        5 => keys.press(KeyCode::KeyM),
        6 => {
            motion.delta = Vec2::new(80., -120.);
            frame(&mut commands, &review, "free-move".into());
        }
        7 => keys.press(KeyCode::KeyM),
        8 => {
            assert!(!controls.overview && (cue - Point::new(-0.46, 0.12)).length() < 0.0001);
            keys.press(KeyCode::KeyO);
        }
        9 => drag(cue, true),
        10 => drag(start, false),
        11 => drag(target.position, true),
        12 => drag(object, false),
        13 => {
            assert!(
                (cue - start).length() < 0.0001 && (target.position - object).length() < 0.0001
            );
            controls.yaw = std::f32::consts::FRAC_PI_2;
            keys.press(KeyCode::KeyT);
        }
        14 | 21 if session.phase() == SessionPhase::InMotion => return,
        14 => {
            assert!(target.pocketed && session.phase() == SessionPhase::Ready);
            frame(&mut commands, &review, "free-pocket".into());
        }
        15 => {
            let (_, pose) = captions.iter().find(|(text, _)| text.0 == "9").unwrap();
            window.set_cursor_position(Some(pose.translation));
            buttons.press(MouseButton::Left);
        }
        16 => {
            drag(Point::default(), true);
            frame(&mut commands, &review, "free-drag".into());
        }
        17 => drag(Point::default(), false),
        18 => {
            assert!(!target.pocketed && target.position.length() < 0.0001);
            drag(cue, true);
        }
        19 => drag(scratch, false),
        20 => {
            assert!(
                (cue - scratch).length() < 0.0001,
                "unexpected cue position {cue:?}"
            );
            keys.press(KeyCode::KeyT);
        }
        21 => {
            assert!(
                session
                    .last_report()
                    .unwrap()
                    .facts
                    .iter()
                    .any(|f| matches!(&f.kind, FactKind::Pocketed {ball, ..} if ball == "cue"))
            );
            assert!(!sim.balls["cue"].pocketed && (0.057..0.08).contains(&cue.length()));
            frame(&mut commands, &review, "free-return".into());
        }
        22 => {
            *cue_before_shuffle = Some(cue);
            keys.press(KeyCode::F3);
        }
        23 => {
            assert!(controls.overview && session.phase() == SessionPhase::Ready);
            assert_eq!(Some(cue), *cue_before_shuffle);
            assert!(sim.balls.values().all(|ball| !ball.pocketed));
            assert!(
                session
                    .setup()
                    .practice
                    .balls
                    .iter()
                    .filter(|ball| ball.role == BallRole::Object)
                    .all(|ball| sim.balls[&ball.id].position != ball.position)
            );
            frame(&mut commands, &review, "free-shuffle".into());
            review.timer = 0.;
        }
        _ => {
            if review.timer > 1. && review.output.join("free-shuffle.rgba").exists() {
                exit.write(AppExit::Success);
            }
            return;
        }
    }
    review.snapshots += 1;
}

// Drive actual input in the isolated review window, including the E-to-S handoff.
#[cfg(feature = "review-spin")]
fn spin_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    (controls, session): (Res<controls::Controls>, Res<Session>),
    time: Res<Time<Real>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    if review.mode != "spin" || !review.full_size || review.elapsed < 8. {
        return;
    }
    // Trace two continuous figures of eight, without any screenshot readbacks
    // while timing. Use elapsed time, so the gesture is the same at every FPS.
    if review.snapshots == 24 {
        let path = |t: f32| {
            let a = t.clamp(0., 6.) * std::f32::consts::TAU / 3.;
            Vec2::new(110. * a.sin(), 87. * (2. * a).sin())
        };
        let t = review.timer;
        let dt = time.delta_secs();
        motion.delta = path(t) - path(t - dt);
        assert!(controls.adjusting_tip() && controls.tip().is_valid());
        assert!(controls.yaw.abs() < 1e-5);
        if (0.5..6.).contains(&t) {
            review.samples.push(time.delta_secs_f64() * 1000.);
        }
        if t > 6.3 {
            let tip = controls.tip();
            assert!(
                tip.side.hypot(tip.height) < 0.001,
                "drifting after a loop: {tip:?}"
            );
            review.samples.sort_by(f64::total_cmp);
            let n = review.samples.len();
            println!(
                "QA tip motion: {n} frames, {:.1} FPS, p95 {:.2} ms, p99 {:.2} ms",
                1000. * n as f64 / review.samples.iter().sum::<f64>(),
                review.samples[n * 95 / 100],
                review.samples[n * 99 / 100]
            );
            review.snapshots += 1;
        }
        return;
    }
    if review.timer < 0.40 && review.snapshots != 15 {
        return;
    }
    use KeyCode::*;
    let capture = |commands: &mut Commands, name: &str| {
        frame(commands, &review, format!("spin-{name}"));
    };
    if !matches!(review.snapshots, 13 | 14) {
        keys.reset_all();
    }
    buttons.reset_all();
    assert!(controls.yaw.abs() < 1e-5, "tip input changed aim");
    match review.snapshots {
        0 => keys.press(KeyE),
        1 => {
            keys.press(KeyE);
            capture(&mut commands, "center");
        }
        2 => {
            keys.press(KeyE);
            motion.delta = Vec2::new(96., -96.);
        }
        3 => {
            keys.press(KeyE);
            assert!(controls.adjusting_tip() && (controls.tip().side - 0.3).abs() < 1e-4);
            capture(&mut commands, "high-right");
        }
        4 => {}
        5 => {
            assert!(!controls.adjusting_tip() && (controls.tip().height - 0.3).abs() < 1e-4);
            capture(&mut commands, "locked");
        }
        6 => {
            keys.press(KeyC);
            keys.press(KeyE);
            buttons.press(MouseButton::Right);
        }
        7 => {
            assert_eq!(controls.tip(), Default::default());
            keys.press(KeyE);
            motion.delta = Vec2::new(-80., 104.);
        }
        8 => {
            keys.press(KeyE);
            assert!(controls.tip().side < 0. && controls.tip().height < 0.);
            capture(&mut commands, "low-left");
        }
        9 => {
            keys.press(KeyC);
            keys.press(KeyE);
            motion.delta = Vec2::new(-500., 500.);
        }
        10 => {
            keys.press(KeyE);
            let tip = controls.tip();
            assert!((tip.side.hypot(tip.height) - 0.5).abs() < 1e-4);
            capture(&mut commands, "limit");
        }
        11 => {}
        12 => {
            keys.press(KeyS);
            motion.delta.y = 32.;
        }
        13 => {
            // Hold the key, retaining the original backswing.
            keys.press(KeyS);
            capture(&mut commands, "backswing");
        }
        14 => {
            keys.press(KeyS);
            motion.delta.y = -96.;
        }
        15 => {
            assert_eq!(session.phase(), SessionPhase::InMotion);
            assert_eq!(controls.tip(), Default::default());
            let tip = controls.last_shot.unwrap().tip;
            assert!(tip.side < 0. && tip.height < 0.);
            capture(&mut commands, "strike");
        }
        16 => keys.press(KeyR),
        17 => keys.press(F2),
        18 => keys.press(Tab),
        19 => {
            keys.press(Tab);
            keys.press(ArrowUp);
        }
        20 => capture(&mut commands, "settings"),
        21 => keys.press(Escape),
        22 => {
            keys.press(KeyH);
            capture(&mut commands, "help");
        }
        23 => keys.press(KeyE),
        _ => {
            if review.output.join("spin-help.rgba").exists() {
                exit.write(AppExit::Success);
            }
            return;
        }
    }
    review.timer = 0.;
    review.snapshots += 1;
}

fn input(
    mut review: ResMut<Review>,
    time: Res<Time<Real>>,
    mut window: Single<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut controls: ResMut<controls::Controls>,
    mut session: ResMut<Session>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    let dt = time.delta_secs();
    review.full_size = window.0.resolution.physical_size() == UVec2::new(1920, 1080);
    if !review.full_size {
        // Never include minimized/small-window samples in the 1080p measurements.
        if review.mode == "bench" || review.mode == "bench16" {
            review.samples.clear();
            review.elapsed = 0.;
            review.stage = Stage::Load;
        }
        return;
    }
    window.0.focused = true;
    window.1.grab_mode = CursorGrabMode::Locked;
    controls.engaged = true;
    keys.clear();
    motion.delta = Vec2::ZERO;
    if review.mode == "views" {
        let elapsed = review.elapsed;
        controls.overview = (7.0..8.5).contains(&elapsed);
        // The live camera writes the default aim and overview poses.
        if let Some((name, at)) = [
            ("aim", 6.),
            ("overview", 8.),
            ("pocket", 9.5),
            ("corner", 11.),
            ("side", 12.5),
            ("nap-with", 14.5),
            ("nap-against", 16.5),
            ("resin-ball", 19.5),
            ("resin-cue", 21.0),
            ("snooker", 22.0),
            ("snooker-detail", 22.55),
            ("american", 23.5),
            ("settings", 25.0),
            ("mouse", 26.0),
            ("spread", 28.0),
            ("rack", 29.5),
            ("rack-detail", 31.0),
            ("inlay", 32.5),
            ("lip", 34.0),
            ("club", 35.5),
            ("shaft", 37.0),
            ("ferrule", 38.5),
            ("reflections", 40.0),
        ]
        .get(review.snapshots)
            && elapsed > *at
        {
            frame(&mut commands, &review, (*name).to_string());
            review.snapshots += 1;
        }
        for (time, key) in [
            (21.65, KeyCode::KeyC),
            (22.75, KeyCode::KeyC),
            (23.75, KeyCode::KeyC),
            (24.15, KeyCode::F2),
            (25.2, KeyCode::Tab),
            (25.6, KeyCode::Tab),
            (26.4, KeyCode::Escape),
        ] {
            if elapsed >= time && review.timer < time {
                keys.reset(key);
                keys.press(key);
            }
        }
        for (time, index) in [(26.8, 6), (28.4, 5), (38.8, 7)] {
            if elapsed >= time && review.timer < time {
                assert!(session.select(index));
            }
        }
        review.timer = elapsed;
        if elapsed > 40.5 && review.output.join("reflections.rgba").exists() {
            exit.write(AppExit::Success);
        }
        return;
    }
    review.elapsed += dt;
    review.timer += dt;
    // Count real, unfiltered wall-clock intervals; do not capture while benchmarking.
    if matches!(review.mode.as_str(), "bench" | "bench16") && review.elapsed > 8. {
        review.samples.push(time.delta_secs_f64() * 1000.);
        if review.elapsed > 38. {
            let csv = review
                .samples
                .iter()
                .map(|ms| format!("{ms:.5}"))
                .collect::<Vec<_>>()
                .join("\n");
            let name = if review.mode == "bench16" {
                "frame-ms-16.csv"
            } else {
                "frame-ms.csv"
            };
            fs::write(review.output.join(name), csv).unwrap();
            exit.write(AppExit::Success);
            return;
        }
    }
    if review.mode == "bench16" {
        // Warm up with a full rack. Four equal 7.5 s intervals alternate
        // between the break and open play, in both player and overhead views.
        let sample_time = (review.elapsed - 8.).max(0.);
        let pass = (sample_time / 7.5) as usize;
        let t = sample_time - 7.5 * pass as f32;
        if review.snapshots == 0 || review.layout != pass {
            assert!(session.select(5 + pass % 2));
            assert_eq!(session.setup().practice.balls.len(), 16);
            review.snapshots = 1;
            review.layout = pass;
            review.pan = 0.;
            review.stage = Stage::Aim;
        }
        // Exercise both projections during warmup, including on builds where
        // orthographic meshes get a separate set of pipelines.
        controls.overview = (3.0..6.5).contains(&review.elapsed) || pass >= 2;
        keys.reset_all();
        if t < 1.5 {
            let next = (std::f32::consts::PI * (t / 1.4).min(1.)).sin() * 30.;
            motion.delta.x = next - review.pan;
            review.pan = next;
        } else if matches!(review.stage, Stage::Aim) {
            keys.press(KeyCode::ShiftLeft);
            keys.press(KeyCode::KeyT);
            review.stage = Stage::Strike;
        } else if matches!(review.stage, Stage::Strike) {
            assert_eq!(session.phase(), SessionPhase::InMotion);
            review.stage = Stage::Observe;
        }
        return;
    }
    if review.elapsed < 8. || matches!(review.mode.as_str(), "free" | "spin") {
        return;
    }
    if review.mode == "switch" {
        // Capture consecutive frames, beginning before the first O keypress.
        // Checking only a settled overhead frame misses incomplete draws.
        let i = review.snapshots;
        assert_eq!(controls.overview, (5..=16).contains(&i));
        match i {
            4 | 16 => keys.press(KeyCode::KeyO),
            5 | 17 => keys.release(KeyCode::KeyO),
            24.. => {
                if review.output.join("switch-23.rgba").exists() {
                    exit.write(AppExit::Success);
                }
                return;
            }
            _ => {}
        }
        frame(&mut commands, &review, format!("switch-{i:02}"));
        review.snapshots += 1;
        return;
    }
    if (matches!(review.mode.as_str(), "motion" | "shots") || review.is_break())
        && matches!(review.stage, Stage::Load)
    {
        // Screenshot readback and PNG encoding must not affect which physical
        // instants the two workspaces capture or the mouse speed when striking.
        // Both 80 and 100 ms divide evenly. Benchmarks still use wall time.
        commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(20),
        ));
    }
    #[cfg(feature = "review-spin")]
    if review.mode == "spin-demo" {
        // Record the real free-play renderer at a fixed cadence, separately
        // from the uncapped spin timing run. Readback time must not change
        // the backswing speed, selected tip, or number of physics steps.
        let i = review.snapshots;
        if i == 0 {
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(40),
            ));
            assert_eq!(session.setup().practice.balls.len(), 16);
        }
        if i >= 125 {
            if review.output.join("tip-124.rgba").exists() {
                exit.write(AppExit::Success);
            }
            return;
        }
        let path = |frame: usize| {
            let ease = |start: f32, duration: f32| {
                let t = ((frame as f32 - start) / duration).clamp(0., 1.);
                t * t * (3. - 2. * t)
            };
            let turn = std::f32::consts::PI * ease(34., 30.);
            Vec2::from_angle(turn).rotate(Vec2::new(96., -96.)) * ease(10., 17.)
        };
        match i {
            5 => keys.press(KeyCode::KeyE),
            6..=73 => motion.delta = path(i) - path(i - 1),
            74 => keys.release(KeyCode::KeyE),
            85..=94 => {
                keys.press(KeyCode::KeyS);
                motion.delta.y = 10.;
            }
            95 => motion.delta.y = -130.,
            96 => {
                keys.release(KeyCode::KeyS);
                let shot = controls.last_shot.unwrap();
                assert_eq!(session.phase(), SessionPhase::InMotion);
                assert!((shot.tip.side + 0.3).abs() < 1e-5);
                assert!((shot.tip.height + 0.3).abs() < 1e-5);
                assert!((3.5..3.7).contains(&shot.speed_mps));
            }
            _ => {}
        }
        frame(&mut commands, &review, format!("tip-{i:03}"));
        review.snapshots += 1;
        return;
    }
    if review.mode == "calibrate" {
        // Use the same keys as a player. Compare the default and a softer
        // cushion without editing any data file or invoking the solver directly.
        controls.overview = true;
        keys.reset_all();
        match review.stage {
            Stage::Load => {
                assert!(session.select(2));
                review.stage = Stage::Aim;
                review.timer = 0.;
            }
            Stage::Aim if review.timer > 0.6 => {
                keys.press(KeyCode::KeyT);
                review.stage = Stage::Observe;
                review.timer = 0.;
            }
            Stage::Observe => {
                if let Some(report) = session.last_report() {
                    assert_eq!(report.command.speed_mps, 2.0);
                    let rebound = session.setup().cloth.rail_restitution;
                    let default = session.original_cloth().rail_restitution;
                    assert!((rebound - [default, default - 0.02][review.layout]).abs() < 1e-5);
                    println!("QA calibration {rebound:.3}: {report:?}");
                    if review.layout == 0 {
                        keys.press(KeyCode::F2);
                        review.stage = Stage::Backswing;
                    } else {
                        frame(&mut commands, &review, "bank-softer".to_owned());
                        review.stage = Stage::Finish;
                    }
                    review.timer = 0.;
                } else {
                    assert!(review.timer < 20., "bank did not settle");
                }
            }
            Stage::Backswing if review.timer > 0.75 => {
                match review.snapshots {
                    0 => frame(&mut commands, &review, "bank-default".to_owned()),
                    1..=4 => keys.press(KeyCode::ArrowLeft),
                    _ => {
                        keys.press(KeyCode::F2);
                        review.stage = Stage::Strike;
                    }
                }
                review.snapshots += 1;
                review.timer = 0.;
            }
            Stage::Strike => {
                keys.press(KeyCode::KeyR);
                review.layout += 1;
                review.stage = Stage::Aim;
                review.timer = 0.;
            }
            Stage::Finish if review.timer > 1. => {
                exit.write(AppExit::Success);
            }
            _ => {}
        }
        return;
    }
    if review.is_break() {
        controls.overview = true;
        match review.stage {
            Stage::Load => {
                keys.reset_all();
                if review.mode == "break" {
                    assert!(session.select(5));
                } else {
                    assert_eq!(session.practice_count(), 1);
                    if review.mode == "repeat" {
                        keys.press(KeyCode::KeyR);
                    }
                }
                assert_eq!(session.setup().practice.balls.len(), 16);
                review.stage = Stage::Aim;
                review.timer = 0.;
            }
            Stage::Aim if review.timer > 1.5 => {
                keys.release(KeyCode::KeyR);
                keys.press(KeyCode::ShiftLeft);
                keys.press(KeyCode::KeyT);
                review.stage = Stage::Observe;
                review.timer = 0.;
            }
            Stage::Observe => {
                keys.release(KeyCode::ShiftLeft);
                keys.release(KeyCode::KeyT);
                if review.mode == "break"
                    && review.snapshots < 30
                    && review.timer >= review.snapshots as f32 * 0.08
                {
                    frame(
                        &mut commands,
                        &review,
                        format!("break-{:02}", review.snapshots),
                    );
                    review.snapshots += 1;
                }
                if let Some(report) = session.last_report() {
                    assert_eq!(report.command.speed_mps, 4.5);
                    let hits = report
                        .facts
                        .iter()
                        .filter(|fact| matches!(fact.kind, FactKind::BallContact { .. }))
                        .count();
                    assert!(hits >= 12, "incomplete break: {report:?}");
                    let ticks = report.facts.last().unwrap().tick as usize;
                    assert_eq!(review.trajectory.len(), ticks * 16 * (11 * 4 + 1));
                    fs::write(
                        review.output.join(format!("{}.bin", review.mode)),
                        &review.trajectory,
                    )
                    .unwrap();
                    println!(
                        "QA break: {hits} ball contacts, last event {:?}",
                        report.facts.last()
                    );
                    review.stage = Stage::Finish;
                    review.timer = 0.;
                } else {
                    assert!(review.timer < 40., "break did not settle");
                }
            }
            Stage::Finish if review.timer > 1. => {
                exit.write(AppExit::Success);
            }
            _ => {}
        }
        return;
    }
    match review.stage {
        Stage::Load => {
            let layout = review.layout;
            assert!(session.select(layout));
            keys.reset_all();
            review.pan = 0.;
            review.timer = 0.;
            review.stage = Stage::Aim;
            review.snapshots = 0;
        }
        Stage::Aim => {
            // Pan smoothly out then back before the strike. Match the exact aim at the end.
            let phase = (review.timer / 1.6).min(1.);
            let next = (phase * std::f32::consts::PI).sin() * 22.;
            motion.delta.x = next - review.pan;
            review.pan = next;
            if review.mode == "motion"
                && review.snapshots < 16
                && review.timer >= review.snapshots as f32 * 0.10
            {
                frame(
                    &mut commands,
                    &review,
                    format!("pan-{:02}", review.snapshots),
                );
                review.snapshots += 1;
            }
            // Let the real-time aiming filter settle before locking the view.
            if review.timer >= 1.80 {
                review.timer = 0.;
                review.stage = Stage::Backswing;
            }
        }
        Stage::Backswing => {
            keys.press(KeyCode::KeyS);
            motion.delta.y = 240. * dt;
            if review.timer >= 0.25 {
                review.timer = 0.;
                review.stage = Stage::Strike;
            }
        }
        Stage::Strike => {
            let speed = [1.6, 1.6, 2.0, 1.7, 0.55][review.layout];
            motion.delta.y = -speed / 0.0015 * dt;
            if session.phase() == SessionPhase::InMotion || session.last_report().is_some() {
                keys.release(KeyCode::KeyS);
                review.snapshots = 0;
                review.stage = Stage::Observe;
                review.timer = 0.;
            } else {
                assert!(review.timer < 2., "stroke never launched");
            }
        }
        Stage::Observe => {
            if review.mode == "motion"
                && review.snapshots < 20
                && review.timer >= review.snapshots as f32 * 0.10
            {
                frame(
                    &mut commands,
                    &review,
                    format!("roll-{:02}", review.snapshots),
                );
                review.snapshots += 1;
            }
            let moments: &[f32] = if review.layout == 4 {
                &[0.02, 0.12, 0.40, 0.62, 0.68, 0.88]
            } else {
                &[0.02, 0.12, 0.40]
            };
            if review.mode == "shots"
                && review.snapshots < moments.len()
                && review.timer >= moments[review.snapshots]
            {
                frame(
                    &mut commands,
                    &review,
                    format!("shot-{}-{}", review.layout + 1, review.snapshots),
                );
                review.snapshots += 1;
            }
            let observing_descent =
                review.mode == "shots" && review.layout == 4 && review.snapshots < moments.len();
            if let Some(report) = session.last_report()
                && !observing_descent
            {
                let id = &session.setup().practice.id;
                let ball = report
                    .facts
                    .iter()
                    .any(|f| matches!(&f.kind, FactKind::BallContact { .. }));
                let rail = report
                    .facts
                    .iter()
                    .any(|f| matches!(&f.kind, FactKind::RailContact { .. }));
                let pocket = report.facts.iter().any(|f| matches!(&f.kind, FactKind::Pocketed{pocket,..} if pocket=="pocket-north-middle"));
                assert!(
                    match review.layout {
                        0 | 1 => ball,
                        2 | 3 => rail,
                        4 => pocket,
                        _ => false,
                    },
                    "unexpected shot {id}: {report:?}"
                );
                println!("QA shot {id}: {report:?}");
                review.layout += 1;
                if (review.mode == "shots" && review.layout == 5) || review.mode == "motion" {
                    review.stage = Stage::Finish;
                    review.timer = 0.;
                } else {
                    review.layout %= if review.mode == "bench" { 3 } else { 5 };
                    review.stage = Stage::Load;
                }
            } else if review.mode == "bench" && review.timer > 5. {
                review.layout = (review.layout + 1) % 3;
                review.stage = Stage::Load;
            } else {
                assert!(review.timer < 40., "shot did not settle");
            }
        }
        Stage::Finish => {
            if review.timer > 1. {
                exit.write(AppExit::Success);
            }
        }
    }
}

fn review_view(
    review: Res<Review>,
    session: Res<Session>,
    mut camera: Single<(&mut Transform, &mut Projection), With<Camera3d>>,
    mut saved_fov: Local<Option<f32>>,
) {
    let position = if review.mode == "views" {
        match review.elapsed {
            e if (8.5..10.).contains(&e) => {
                Some((Vec3::new(-0.32, 1.13, 0.19), Vec3::new(0., 0.798, 0.655)))
            }
            e if (10.0..11.5).contains(&e) => {
                Some((Vec3::new(0.84, 1.20, 0.27), Vec3::new(1.27, 0.798, 0.635)))
            }
            e if (22.25..22.75).contains(&e) => Some((
                Vec3::new(-0.894, 0.994, 0.090),
                Vec3::new(-0.777, 0.838, 0.0),
            )),
            e if e >= 39. => Some((
                Vec3::new(-0.592, 0.889, -0.102),
                Vec3::new(-0.636, 0.831, 0.),
            )),
            e if e >= 37.5 => Some((
                Vec3::new(-0.699, 0.853, 0.106),
                Vec3::new(-0.668, 0.829, 0.),
            )),
            e if e >= 36. => Some((
                Vec3::new(-0.885, 0.881, 0.099),
                Vec3::new(-0.739, 0.829, 0.),
            )),
            e if e >= 34.5 => Some((Vec3::new(-3.64, 1.61, 1.92), Vec3::new(0., 1.18, 0.))),
            e if e >= 33. => Some((Vec3::new(-0.126, 0.994, 0.48), Vec3::new(0., 0.831, 0.694))),
            e if e >= 31.5 => Some((
                Vec3::new(0.543, 0.924, 0.13),
                Vec3::new(0.683, 0.831, 0.005),
            )),
            e if e >= 30.0 => Some((Vec3::new(0.37, 1.03, 0.175), Vec3::new(0.735, 0.83, 0.))),
            e if (17.5..21.5).contains(&e) => {
                let (role, offset) = if e < 20.25 {
                    (BallRole::Object, Vec3::new(0.123, 0.047, 0.054))
                } else {
                    (BallRole::Cue, Vec3::new(0.122, 0.062, 0.042))
                };
                let setup = session.setup();
                let p = setup
                    .practice
                    .balls
                    .iter()
                    .find(|b| b.role == role)
                    .expect("straight fixture has both ball roles")
                    .position;
                let at = Vec3::new(p.x, setup.table.height_m + setup.table.ball_radius_m, p.z);
                Some((at + offset, at))
            }
            e if (13.5..17.5).contains(&e) => {
                // Inspect the same patch of cloth at matching grazing angles.
                let at = Vec3::new(0., 0.801, -0.045);
                let sign = if e < 15.5 { -1. } else { 1. };
                Some((at + Vec3::new(sign * 1.12, 0.18, sign * 0.16), at))
            }
            e if (11.5..13.5).contains(&e) => {
                Some((Vec3::new(-2.8, 1.26, 2.65), Vec3::new(0., 0.55, 0.)))
            }
            _ => None,
        }
    } else if review.mode == "shots" && review.layout >= 3 {
        Some((Vec3::new(-0.32, 1.13, 0.19), Vec3::new(0., 0.798, 0.655)))
    } else {
        None
    };
    if position.is_some() || saved_fov.is_some() {
        // Also support older builds using the specialized perspective path.
        let perspective = match &mut *camera.1 {
            Projection::Perspective(lens) => Some(lens),
            Projection::Custom(lens) => lens.get_mut::<PerspectiveProjection>(),
            _ => None,
        };
        let Some(perspective) = perspective else {
            return;
        };
        if position.is_some() {
            saved_fov.get_or_insert(perspective.fov);
            perspective.fov = 46.0_f32.to_radians();
        } else if let Some(fov) = saved_fov.take() {
            perspective.fov = fov;
        }
    }
    if let Some((eye, at)) = position {
        *camera.0 = Transform::from_translation(eye).looking_at(at, Vec3::Y);
    }
}

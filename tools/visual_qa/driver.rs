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

#[cfg(feature = "review-stroke")]
include!("stroke_review.rs");

#[cfg(feature = "review-flight")]
include!("flight_review.rs");

#[cfg(feature = "review-clearance")]
include!("clearance_review.rs");

#[cfg(feature = "review-flex")]
include!("flex_review.rs");

#[cfg(feature = "review-orbit")]
include!("cue_review.rs");

const PROFILE_FRAMES: usize = 84;

// The same driver also builds historical workspaces for visual comparisons.
#[cfg(feature = "review-replay")]
const RETURN_VIEW: KeyCode = if cfg!(feature = "review-orbit") {
    KeyCode::KeyX
} else {
    KeyCode::KeyV
};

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
                    #[cfg(feature = "review-clearance")]
                    clearance_review,
                    #[cfg(feature = "review-flex")]
                    flex_review,
                    #[cfg(feature = "review-flight")]
                    flight_review,
                    free_play,
                    #[cfg(feature = "review-racks")]
                    rack_review,
                    #[cfg(feature = "review-orbit")]
                    orbit_review,
                    #[cfg(feature = "review-orbit")]
                    cue_review,
                    #[cfg(feature = "review-stroke")]
                    stroke_review,
                    #[cfg(feature = "review-stroke")]
                    delivery_review,
                    #[cfg(feature = "review-delivery")]
                    dry_run_review,
                    #[cfg(feature = "review-profiles")]
                    profile_review,
                    #[cfg(feature = "review-spin")]
                    spin_review,
                    #[cfg(feature = "review-replay")]
                    replay_review,
                    #[cfg(feature = "review-replay")]
                    play_benchmark,
                )
                    .chain()
                    .after(bevy::input::InputSystems)
                    .before(bevy::ui::UiSystems::Focus),
            )
            .add_systems(Last, release_pointer);
        #[cfg(feature = "review-stroke")]
        app.add_systems(Last, delivery_measurements);
        // Keep recorded mouse inputs comparable across changes to the default calibration.
        #[cfg(feature = "review-delivery")]
        if matches!(
            app.world().resource::<Review>().mode.as_str(),
            "delivery" | "contact" | "spin-demo" | "stroke" | "motion" | "shots" | "bench"
        ) {
            app.add_systems(
                Startup,
                |mut settings: ResMut<crate::settings::Settings>, mut session: ResMut<Session>| {
                    settings.open(&session);
                    settings.draft.as_mut().unwrap().aim.natural_cps = 1000.;
                    settings.accept(&mut session);
                },
            );
        }
        #[cfg(feature = "review-delivery")]
        app.insert_resource(bevy::audio::GlobalVolume::new(bevy::audio::Volume::Linear(
            0.,
        )))
        .add_systems(Last, capture_impact);
        #[cfg(feature = "review-replay")]
        app.add_systems(
            FixedUpdate,
            verify_replay_poses
                .after(billiards_sim::SimSet::Snapshot)
                .before(billiards_sim::SimSet::Output),
        );
        let view = review_view.after(scene::update_view);
        #[cfg(feature = "review-replay")]
        let view = view.before(crate::surface::flex_nets);
        #[cfg(feature = "review-clearance")]
        let view = view.before(crate::cue::clip_near_eye);
        app.add_systems(Update, view);
        #[cfg(feature = "review-orbit")]
        if app.world().resource::<Review>().mode == "transport" {
            app.add_systems(
                Update,
                transport_view
                    .after(scene::update_balls)
                    .after(review_view)
                    .before(crate::cue::clip_near_eye),
            );
        }
        let review = app.world().resource::<Review>();
        if review.is_break()
            || matches!(
                review.mode.as_str(),
                "motion" | "shots" | "replay" | "flex" | "orbit" | "cue-finish"
            )
        {
            app.add_systems(
                bevy::app::RunFixedMainLoop,
                align_capture_clock.in_set(bevy::app::RunFixedMainLoopSystems::AfterFixedMainLoop),
            );
        }
        #[cfg(feature = "review-flight")]
        if app.world().resource::<Review>().mode == "flight" {
            app.add_systems(
                Update,
                flight_camera
                    .after(crate::hud::refresh)
                    .after(crate::studio::fixture_visibility),
            );
        }
        #[cfg(feature = "review-clearance")]
        if app.world().resource::<Review>().mode == "clearance" {
            app.add_systems(
                Update,
                clearance_camera
                    .after(review_view)
                    .before(crate::cue::clip_near_eye),
            );
        }
        #[cfg(feature = "review-flex")]
        if app.world().resource::<Review>().mode == "flex" {
            app.add_systems(Last, flex_audio);
            app.add_systems(
                Update,
                flex_camera
                    .after(review_view)
                    .before(crate::cue::clip_near_eye),
            );
        }
        if app.world().resource::<Review>().mode == "views" {
            app.sub_app_mut(RenderApp)
                .add_systems(ExtractSchedule, advance_view_clock);
        } else if matches!(
            app.world().resource::<Review>().mode.as_str(),
            "bench" | "bench16" | "benchplay" | "benchcue"
        ) {
            app.sub_app_mut(RenderApp)
                .add_systems(ExtractSchedule, check_measured_frame);
        } else if app.world().resource::<Review>().is_break() {
            app.add_systems(FixedPostUpdate, record_break_pose);
        }
    }
}

// The last real-time warmup frame leaves a different fraction of a physics
// step in each process. Start scripted captures on a tick boundary. No tick
// is skipped, and real-time frame measurements never install this system.
fn align_capture_clock(
    strategy: Res<bevy::time::TimeUpdateStrategy>,
    mut fixed: ResMut<Time<Fixed>>,
) {
    if strategy.is_changed()
        && matches!(*strategy, bevy::time::TimeUpdateStrategy::ManualDuration(_))
    {
        let remainder = fixed.overstep();
        fixed.discard_overstep(remainder);
        // Strike timestamps use the fixed clock, but the hand and side
        // rebound use virtual time. Keep both origins aligned across takes.
        fixed.advance_by(remainder);
        info!("QA capture aligned after warmup, remainder {remainder:?}");
    }
}

// Compare each shot against its own recorded clip, including the last fixed
// step before a scratch is re-spotted. A second break is a separate shot.
#[cfg(feature = "review-replay")]
fn verify_replay_poses(
    session: Res<Session>,
    sim: Res<SimState>,
    replay: Res<crate::replay::Replay>,
) {
    let Some(shot) = session.active_command() else {
        return;
    };
    let clip = replay
        .clip
        .as_ref()
        .expect("recording from the first physics step");
    #[cfg(feature = "review-profiles")]
    assert_eq!(shot, clip.impact.shot);
    #[cfg(not(feature = "review-profiles"))]
    assert_eq!(shot, clip.shot);
    let tick = sim.tick();
    let now = clip.strike_time() + tick as f64 / billiards_sim::HZ;
    for id in sim.balls.keys() {
        let actual = clip.pose(id, now);
        match (sim.poses(id), actual) {
            (Some([_, expected]), Some(played)) => {
                assert!(
                    expected.position.distance(played.position) < 1e-6,
                    "{id} position, tick {tick}"
                );
                assert!(
                    expected.rotation.dot(played.rotation).abs() > 0.99999,
                    "{id} rotation, tick {tick}"
                );
            }
            (None, None) => {}
            _ => panic!("{id} visibility, tick {tick}"),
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
    bench_seconds: f64,
    bench_cycles: u32,
    trajectory: Vec<u8>,
}

impl Review {
    fn slow_break(&self) -> bool {
        matches!(self.mode.as_str(), "power-slow" | "follow-slow")
    }

    fn is_break(&self) -> bool {
        self.slow_break()
            || matches!(
                self.mode.as_str(),
                "break" | "opening" | "repeat" | "power" | "follow"
            )
    }
}

// Compare physics independently of GPU sampling. Ball IDs are in BTreeMap
// order. Keep the legacy planar bytes first. The spatial build appends
// clearance, vertical velocity, support and an independent off-table flag.
fn record_break_pose(mut review: ResMut<Review>, sim: Res<SimState>) {
    if !matches!(review.stage, Stage::Observe) || (!sim.moving && sim.facts.is_empty()) {
        return;
    }
    assert_eq!(sim.balls.len(), 16);
    #[cfg(feature = "review-flight")]
    if review.trajectory.is_empty() {
        println!("QA spatial trajectory");
    }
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
        #[cfg(feature = "review-flight")]
        {
            for value in [b.height, b.vertical_speed] {
                assert!(value.is_finite());
                review.trajectory.extend_from_slice(&value.to_le_bytes());
            }
            review
                .trajectory
                .extend_from_slice(&[b.support as u8, u8::from(b.out_of_bounds)]);
        }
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
            bench_seconds: 0.,
            bench_cycles: std::env::var("BILLIARDS_QA_CYCLES")
                .map_or(1, |value| value.parse::<u32>().unwrap().max(1)),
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
            assert_eq!(controls.zoom, 0.6);
            frame(&mut commands, &review, "free-opening".into());
        }
        1 => {
            buttons.press(MouseButton::Left);
            motion.delta = Vec2::new(80., -320.);
            frame(&mut commands, &review, "free-half".into());
        }
        2 | 3 => {
            assert_eq!(controls.yaw, 0.);
            let lens = match &*camera.2 {
                Projection::Perspective(lens) => Some(lens),
                Projection::Custom(lens) => lens.get::<PerspectiveProjection>(),
                _ => None,
            }
            .expect("lost cue view");
            let table = &session.setup().table;
            let ball = Vec3::new(cue.x, table.height_m + table.ball_radius_m, cue.z);
            let distance = camera.1.translation().distance(ball);
            if review.snapshots == 2 {
                #[cfg(feature = "review-orbit")]
                let minimum = crate::camera::MIN_ZOOM;
                #[cfg(not(feature = "review-orbit"))]
                let minimum = 0.5_f32;
                assert_eq!(controls.zoom, minimum);
                assert!((lens.fov.to_degrees() - 20.).abs() < 0.01);
                assert!((distance - controls.distance / minimum).abs() < 1e-4);
                // Drag from the current minimum through 1x to sqrt(2)x.
                motion.delta = Vec2::new(80., 320. * (std::f32::consts::SQRT_2 / minimum).log2());
            } else {
                assert!((controls.zoom - std::f32::consts::SQRT_2).abs() < 1e-5);
                assert!((13.8..14.6).contains(&lens.fov.to_degrees()));
                assert!((distance - controls.distance).abs() < 1e-4);
                frame(&mut commands, &review, "free-zoom".into());
            }
        }
        4 => buttons.release(MouseButton::Left),
        5 => keys.press(KeyCode::KeyM),
        6 => {
            #[cfg(feature = "review-racks")]
            keys.press(KeyCode::KeyM);
            motion.delta = Vec2::new(80., -120.);
            frame(&mut commands, &review, "free-move".into());
        }
        #[cfg(feature = "review-racks")]
        7 => assert!(controls.placement.is_some()),
        #[cfg(not(feature = "review-racks"))]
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
// Click real UI rectangles, check the live bodies, then use a full hand stroke.
#[cfg(feature = "review-racks")]
fn rack_review(
    mut review: ResMut<Review>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    menu: Query<(&crate::hud::RackButton, &UiGlobalTransform)>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut controls: ResMut<controls::Controls>,
    settings: Res<crate::settings::Settings>,
    session: Res<Session>,
    sim: Res<SimState>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    use crate::settings::CueKind;
    use KeyCode::*;
    use billiards_game::Rack;
    if review.mode != "racks" || !review.full_size || review.elapsed < 8. {
        return;
    }
    let i = review.snapshots;
    let mut capture = |name: &str| frame(&mut commands, &review, format!("racks-{name}"));
    // Allow a rolling ball to move past the holes before the close-up.
    let obscured = |depth: f32, half_width: f32| {
        let start = session.setup().table.length_m * 0.25;
        sim.tick() < 1200
            && sim.balls.values().any(|b| {
                !b.pocketed
                    && (start - 0.05..start + depth + 0.05).contains(&b.position.x)
                    && b.position.z.abs() < half_width + 0.05
            })
    };
    if !(19..=23).contains(&i) {
        keys.reset_all();
    }
    buttons.reset_all();
    match i {
        0 => {
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(20),
            ));
            keys.press(KeyO);
        }
        1..=12 => {
            let (rack, count, name) = [
                (Rack::Nine, 10, "nine"),
                (Rack::Six, 7, "six"),
                (Rack::Four, 5, "four"),
                (Rack::ChineseEight, 16, "eight"),
            ][(i - 1) / 3];
            match (i - 1) % 3 {
                0 => {
                    let (_, rect) = menu.iter().find(|(b, _)| b.0 == rack).unwrap();
                    window.set_cursor_position(Some(rect.translation));
                    buttons.press(MouseButton::Left);
                }
                1 => {
                    assert_eq!(session.current_rack(), Some(rack));
                    assert!(controls.overview && controls.placement.is_none());
                }
                _ => {
                    assert_eq!(sim.balls.len(), count);
                    assert!(sim.returns.is_empty() && !sim.moving);
                    capture(name);
                }
            }
        }
        13 => {
            keys.press(KeyO);
            capture("detail");
        }
        14 => keys.press(F2),
        15 => capture("settings"),
        16 => keys.press(Escape),
        17 => {
            keys.press(KeyB);
            keys.release(KeyB);
            capture("cue");
        }
        18 => {
            assert_eq!(settings.cue(), CueKind::Break);
            keys.press(KeyS);
            motion.delta.y = 350.;
        }
        19 => {
            assert_eq!(controls.withdrawal(), Some(0.55));
            capture("draw");
        }
        20..=23 => motion.delta.y = -80.,
        24 => {
            assert_eq!(controls.last_shot.unwrap().speed_mps, 12.);
            keys.press(KeyV);
        }
        25..=46 => {
            if cfg!(feature = "review-orbit") {
                if i <= 36 {
                    keys.press(KeyV);
                    motion.delta.y = -43.;
                } else {
                    motion.delta = Vec2::new(19., 43.);
                }
            } else {
                keys.press(KeyV);
                keys.press(KeyD);
                motion.delta.x = -4.;
            }
            assert!(controls.observer.is_some() && session.phase() == SessionPhase::InMotion);
            #[cfg(feature = "review-playable-cues")]
            assert_eq!(settings.cue(), CueKind::Snooker);
            if i == 46 {
                capture("observe");
            }
        }
        47 => {
            if cfg!(feature = "review-orbit") {
                keys.press(KeyS);
            }
            motion.delta = Vec2::splat(150.);
        }
        48 => capture("scatter"),
        49 => {
            if obscured(0.20, 0.115) {
                return;
            }
            assert!(sim.moving);
            capture("template");
        }
        50 => {
            if session.phase() != SessionPhase::Ready {
                return;
            }
            capture("settled");
        }
        51 => {
            assert!(controls.observer.is_none() && controls.yaw == 0.);
            assert_eq!(settings.cue(), CueKind::default());
            // Keep the template close-up, then check the normal aiming view.
            #[cfg(feature = "review-playable-cues")]
            {
                let focus = controls.cue_origin(&session, &sim);
                if controls.live_camera(focus) != controls.camera(focus) {
                    return;
                }
            }
            capture("next-cue");
        }
        52 => {
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(80),
            ));
            keys.press(KeyO);
        }
        53..=67 => {
            let (key, name) = [
                (Digit9, "template-nine"),
                (Digit6, "template-six"),
                (Digit4, "no-template-four"),
            ][(i - 53) / 5];
            match (i - 53) % 5 {
                0 => keys.press(key),
                1 => keys.press(KeyO),
                2 => {
                    // A dead straight nine-ball break leaves the two parked
                    // on the far tip, hiding the last hole in this view.
                    if key == Digit9 {
                        controls.yaw = 0.15_f32.to_radians();
                    }
                    keys.press(KeyB);
                    keys.press(ShiftLeft);
                    keys.press(KeyT);
                }
                3 => {
                    let depth = if key == Digit9 { 0.20 } else { 0.10 };
                    if sim.tick() < 240 || obscured(depth, 0.058) {
                        return;
                    }
                    assert!(sim.moving);
                    capture(name);
                }
                _ => {
                    if session.phase() != SessionPhase::Ready {
                        return;
                    }
                    keys.press(KeyO);
                }
            }
        }
        #[cfg(feature = "review-snakes")]
        68 => keys.press(KeyP),
        #[cfg(feature = "review-snakes")]
        69..=74 => {
            let (rack, name) = if i < 72 {
                (Rack::SnakeHorizontal, "snake-horizontal")
            } else {
                (Rack::SnakeVertical, "snake-vertical")
            };
            assert!(controls.overhead() && controls.practice_racks);
            match (i - 69) % 3 {
                0 => {
                    let (_, rect) = menu.iter().find(|(b, _)| b.0 == rack).unwrap();
                    window.set_cursor_position(Some(rect.translation));
                    buttons.press(MouseButton::Left);
                }
                1 => {
                    assert_eq!(session.current_rack(), Some(rack));
                    assert_eq!(session.rack_template(), None);
                    assert_eq!(sim.balls.len(), 16);
                    assert_eq!(sim.balls["8"].position, Point::default());
                    assert!(controls.placement.is_none() && !sim.moving);
                }
                _ => capture(name),
            }
        }
        _ => {
            let last = if cfg!(feature = "review-snakes") {
                "racks-snake-vertical.rgba"
            } else {
                "racks-no-template-four.rgba"
            };
            if review.output.join(last).exists() {
                exit.write(AppExit::Success);
            }
            return;
        }
    }
    review.snapshots += 1;
}

#[cfg(feature = "review-spin")]
fn spin_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    (controls, mut session): (Res<controls::Controls>, ResMut<Session>),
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
        16 => session.reset(),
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

// Render a manual stroke in cue view. Pose checks read the previous frame,
// before sending this frame's events to the normal desktop controls.
#[cfg(feature = "review-stroke")]
fn stroke_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut events: MessageWriter<bevy::window::WindowEvent>,
    controls: Res<controls::Controls>,
    sim: Res<SimState>,
    replay: Res<crate::replay::Replay>,
    cue: Single<(&Transform, &Visibility), With<scene::Cue>>,
    mut held: Local<Option<Transform>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    use KeyCode::KeyS;
    if review.mode != "stroke" || !review.full_size || review.elapsed < 8. {
        return;
    }
    let i = review.snapshots;
    let (pose, visible) = cue.into_inner();
    match i {
        0 => {
            keys.reset_all();
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(20),
            ));
        }
        10..=24 => {
            keys.press(KeyS);
            motion.delta.y = 8.;
        }
        25 => assert!((controls.cue_gap() - 0.189).abs() < 1e-6),
        28..=31 => {
            // Four reports per frame, with increasing speed up to contact.
            for count in [
                [3., 3., 3., 3.],
                [5., 6., 6., 7.],
                [8., 9., 9., 10.],
                [10., 11., 13., 14.],
            ][i - 28]
            {
                let delta = Vec2::NEG_Y * count;
                motion.delta += delta;
                events.write(bevy::window::WindowEvent::MouseMotion(
                    bevy::input::mouse::MouseMotion { delta },
                ));
            }
        }
        32 => {
            let shot = controls.last_shot.unwrap();
            if cfg!(feature = "review-delivery") {
                assert_eq!(sim.tick(), 1);
            } else {
                assert!((4..=5).contains(&sim.tick()));
            }
            assert!(sim.balls["cue"].position.x > -0.64);
            assert!(controls.holding_cue() && shot.speed_mps > 3.6);
            println!(
                "QA stroke: {:.4} m/s, {} steps on the strike frame",
                shot.speed_mps,
                sim.tick()
            );
        }
        33..=44 => motion.delta.y = -20.,
        45..=186 => {
            assert_eq!(*visible, Visibility::Visible);
            assert_eq!(*pose, *held.get_or_insert(*pose));
            if i == 186 {
                keys.release(KeyS);
            } else {
                motion.delta = Vec2::new(10., -40.);
            }
        }
        187 => {
            assert_eq!(*visible, Visibility::Hidden);
            let at = replay.clip.as_ref().unwrap().cue_release().unwrap();
            assert!((3.099..3.12).contains(&at));
            println!("QA stroke: held pose was stable, release at {at:.4} s");
        }
        205.. => {
            if review.output.join("stroke-204.rgba").exists() {
                exit.write(AppExit::Success);
            }
            return;
        }
        _ => {}
    }
    frame(&mut commands, &review, format!("stroke-{i:03}"));
    review.snapshots += 1;
}

// Drive the real camera. Unlike the material close-ups, these views are never
// repositioned by review_view. Assertions sample the previous rendered frame.
#[cfg(feature = "review-orbit")]
fn orbit_review(
    mut review: ResMut<Review>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    camera: Single<&Transform, With<Camera3d>>,
    controls: Res<controls::Controls>,
    session: Res<Session>,
    replay: Res<crate::replay::Replay>,
    mut address: Local<Transform>,
    mut wide: Local<Transform>,
    mut manual: Local<Transform>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    use KeyCode::*;
    if review.mode != "orbit" || !review.full_size || review.elapsed < 8. {
        return;
    }
    // Keep the exit press physically held for another frame.
    if review.snapshots != 10 {
        keys.reset_all();
    }
    buttons.reset_all();
    let mut capture = |name: &str| frame(&mut commands, &review, format!("orbit-{name}"));
    match review.snapshots {
        0 => {
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(50),
            ));
            frame(&mut commands, &review, "orbit-address".into());
        }
        1 => {
            *address = **camera;
            keys.press(KeyV);
            capture("enter");
        }
        2 => {
            assert!(controls.observer.is_some() && **camera == *address);
            keys.press(KeyV);
            motion.delta.y = -900.;
            capture("pan");
        }
        3 => {
            assert_eq!(camera.rotation, address.rotation);
            assert!(camera.translation.distance(address.translation) > 1.);
            keys.press(KeyT);
            motion.delta = Vec2::new(720., 680.);
            capture("rotate");
        }
        4 => {
            assert_ne!(camera.rotation, address.rotation);
            assert!(controls.last_shot.is_none());
            keys.press(KeyH);
            capture("help");
        }
        5 => keys.press(F2),
        6 => keys.press(Escape),
        7 => window.focused = false,
        8 => {
            assert!(!controls.engaged && controls.observer.is_some());
            buttons.press(MouseButton::Left);
            motion.delta = Vec2::splat(180.);
        }
        9 => {
            assert!(controls.engaged && controls.observer.is_some() && !controls.overhead());
            keys.press(KeyS);
            capture("exit");
        }
        10 => {
            assert!(controls.observer.is_none() && **camera == *address);
            assert!(keys.pressed(KeyS) && controls.withdrawal().is_none());
            motion.delta.y = 200.;
            capture("exit-held");
        }
        11 => {
            assert!(controls.withdrawal().is_none() && controls.last_shot.is_none());
            assert_eq!(**camera, *address);
            keys.press(KeyT);
        }
        12 => {
            assert_eq!(session.phase(), SessionPhase::InMotion);
            keys.press(KeyV);
            capture("rolling");
        }
        13 => {
            assert!(controls.observer.is_some() && **camera == *address);
            keys.press(KeyS);
        }
        14 if session.phase() == SessionPhase::InMotion => return,
        14 => {
            keys.press(KeyR);
            capture("replay");
        }
        15 => {
            assert!(replay.active().is_some() && **camera != *address);
            *wide = **camera;
            keys.press(Space);
            keys.press(KeyH);
            capture("replay-help");
        }
        16 => {
            keys.press(KeyV);
            motion.delta.y = -830.;
        }
        17 => motion.delta = Vec2::new(-930., 680.),
        18 => {
            buttons.press(MouseButton::Left);
            motion.delta.y = 180.;
            capture("manual");
        }
        19 => {
            *manual = **camera;
            assert!(*manual != *wide && replay.active().unwrap().1.paused);
            keys.press(KeyO);
        }
        20 => {
            assert!(**camera != *manual);
            keys.press(KeyR);
        }
        21 => keys.press(KeyV),
        22 => keys.press(F1),
        23 => {
            assert!(controls.observer.is_some());
            keys.press(KeyR);
            capture("restored");
        }
        24 => {
            assert!(**camera == *wide && !replay.active().unwrap().1.paused);
            keys.press(Escape);
        }
        25 => {
            assert!(controls.observer.is_some());
            keys.press(KeyS);
        }
        26 => {
            // F1 restored the original address. W here must match every replay start.
            assert_eq!(**camera, *address);
            keys.press(KeyW);
            capture("wide");
        }
        27 => {
            assert_eq!(**camera, *wide);
            keys.press(KeyO);
        }
        28 => keys.press(Digit9),
        29 => {
            assert_eq!(session.current_rack(), Some(billiards_game::Rack::Nine));
            keys.press(KeyR);
            capture("rerack");
        }
        _ => {
            assert_eq!(**camera, *wide);
            if review.output.join("orbit-rerack.rgba").is_file() {
                exit.write(AppExit::Success);
            }
            return;
        }
    }
    review.snapshots += 1;
}

// Each layout starts without a previous shot. Press R after the first shot
// settles, then capture both camera presets and the return to live play.
#[cfg(feature = "review-replay")]
fn replay_review(
    mut review: ResMut<Review>,
    mut session: ResMut<Session>,
    replay: Res<crate::replay::Replay>,
    sim: Res<SimState>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    if review.mode != "replay" || !review.full_size || review.elapsed < 8. {
        return;
    }
    // Keep the end stop and the paused frame visible before the preview loops.
    const FRAMES: usize = 138;
    keys.reset_all();
    let (layout, take, id) = [(4, "side", "cue"), (8, "corner", "10")][review.layout];
    match review.stage {
        Stage::Load => {
            commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(40),
            ));
            assert!(session.select(layout));
            review.timer = 0.;
            review.snapshots = 0;
            review.stage = Stage::Aim;
        }
        Stage::Aim if review.timer > 0.6 => {
            keys.press(KeyCode::KeyT);
            review.stage = Stage::Strike;
        }
        Stage::Strike if session.phase() == SessionPhase::InMotion => {
            assert!(review.timer < 25., "shot never settled");
        }
        Stage::Strike => {
            assert!(session.last_report().is_some());
            keys.press(KeyCode::KeyR);
            review.stage = Stage::Observe;
        }
        Stage::Observe => {
            let Some((clip, player)) = replay.active() else {
                assert!(review.timer < 25., "replay never opened");
                return;
            };
            assert_eq!(clip.pots.len(), 1, "{:?}", session.last_report());
            assert!(!sim.moving && session.last_report().is_some());
            assert_eq!(sim.balls[id].pocketed, id != "cue");
            let i = review.snapshots;
            match i {
                10 => keys.press(KeyCode::KeyF),
                11 | 83 | 86 => keys.press(KeyCode::ArrowUp),
                23 => keys.press(KeyCode::ArrowDown),
                56 => keys.press(RETURN_VIEW),
                82 => {
                    let pose = clip.pose(id, player.time).unwrap();
                    assert!(pose.position.y < -0.04, "missing descent: {pose:?}");
                }
                FRAMES => {
                    assert!(player.paused && player.time == clip.duration());
                    assert!(clip.pose(id, player.time).unwrap().position.y < -0.1);
                    keys.press(KeyCode::KeyR);
                    review.stage = Stage::Finish;
                    return;
                }
                _ => {}
            }
            frame(&mut commands, &review, format!("replay-{take}-{i:03}"));
            review.snapshots += 1;
        }
        Stage::Finish => {
            assert!(replay.player.is_none() && session.last_report().is_some());
            assert_eq!(sim.balls[id].pocketed, id != "cue");
            if review
                .output
                .join(format!("replay-{take}-{:03}.rgba", FRAMES - 1))
                .exists()
            {
                if review.layout == 0 {
                    review.layout += 1;
                    review.stage = Stage::Load;
                } else {
                    exit.write(AppExit::Success);
                }
            }
        }
        _ => {}
    }
}

// Real input and wall time, without the readbacks or fixed frame durations
// used to compare images. Exercise the moving placement preview and replay UI.
#[cfg(feature = "review-replay")]
fn play_benchmark(
    mut review: ResMut<Review>,
    mut session: ResMut<Session>,
    mut controls: ResMut<controls::Controls>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<Camera3d>>,
    sim: Res<SimState>,
    replay: Res<crate::replay::Replay>,
) {
    if review.mode != "benchplay" || !review.full_size {
        return;
    }
    keys.reset_all();
    let t = (review.bench_seconds - 8.) as f32;
    if review.snapshots == 0 {
        assert!(session.select(5));
        review.snapshots = 1;
    }
    if t < 0. {
        controls.overview = (-5.0..-1.5).contains(&t);
    } else if t < 15. {
        let target = if t < 7.5 {
            4. * (t * 1.6).sin()
        } else {
            420. * ((t - 7.5) * 4.).sin()
        };
        motion.delta.x = target - review.pan;
        review.pan = target;
    } else if t < 22.5 {
        if !controls.overview {
            keys.press(KeyCode::KeyO);
            return;
        }
        let cue = sim.balls["cue"].position;
        let first = review.snapshots == 1;
        let p = if first {
            cue
        } else {
            Point::new(-0.45 + 0.35 * (t * 3.).sin(), 0.35 * (t * 2.).cos())
        };
        let pos = Vec3::new(p.x, session.setup().table.height_m, p.z);
        window.set_cursor_position(Some(camera.0.world_to_viewport(camera.1, pos).unwrap()));
        buttons.press(MouseButton::Left);
        review.snapshots += 1;
        if t > 16. {
            assert!(controls.placement.is_some(), "missing placement preview");
        }
    } else {
        match review.stage {
            Stage::Load => {
                buttons.release(MouseButton::Left);
                controls.overview = false;
                assert!(session.select(4));
                review.stage = Stage::Aim;
            }
            Stage::Aim if t > 23. => {
                keys.press(KeyCode::KeyT);
                review.stage = Stage::Strike;
            }
            Stage::Strike if session.phase() == SessionPhase::InMotion => {
                assert!(t < 26., "shot never settled");
            }
            Stage::Strike => {
                assert!(session.last_report().is_some());
                keys.press(KeyCode::KeyR);
                review.stage = Stage::Observe;
            }
            Stage::Observe if replay.active().is_some() => {
                println!("QA replay active at {t:.5}");
                review.stage = Stage::Finish;
            }
            Stage::Observe => assert!(t < 26., "replay never opened"),
            Stage::Finish => {
                let (_, player) = replay.active().unwrap();
                if player.paused {
                    keys.press(RETURN_VIEW);
                }
            }
            _ => {}
        }
    }
}

fn input(
    mut review: ResMut<Review>,
    time: Res<Time<Real>>,
    atlases: Res<bevy::text::FontAtlasSet>,
    mut window: Single<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut controls: ResMut<controls::Controls>,
    mut session: ResMut<Session>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    let dt = time.delta_secs();
    if review.mode == "resize" {
        use bevy::window::WindowMode;
        keys.clear();
        review.timer += dt;
        if review.timer < if review.snapshots == 0 { 8. } else { 1. } {
            return;
        }
        let size = window.0.resolution.physical_size();
        match review.snapshots {
            0 => window.0.resolution.set_physical_resolution(1280, 800),
            1 | 3 | 6 => {
                if review.snapshots == 1 {
                    assert_eq!(size, UVec2::new(1280, 800));
                } else if review.snapshots == 3 {
                    assert!(matches!(window.0.mode, WindowMode::BorderlessFullscreen(_)));
                } else {
                    assert_eq!(window.0.mode, WindowMode::Windowed);
                    assert_eq!(size, UVec2::new(1920, 1080));
                }
                let path = review
                    .output
                    .join(format!("resize-{}.png", review.snapshots));
                commands.spawn(Screenshot::primary_window()).observe(
                    move |shot: On<ScreenshotCaptured>| {
                        let image = shot.image.clone().try_into_dynamic().unwrap().into_rgb8();
                        assert_eq!(image.dimensions(), (size.x, size.y));
                        let [r, g, b] = image.get_pixel(size.x / 3, 2 * size.y / 3).0;
                        assert!(g > 70 && g.saturating_sub(r.max(b)) > 30, "missing cloth");
                        image.save(&path).unwrap();
                    },
                );
            }
            2 | 4 => {
                keys.reset(KeyCode::F11);
                keys.press(KeyCode::F11);
            }
            5 => window.0.resolution.set_physical_resolution(1920, 1080),
            _ => {
                if review.output.join("resize-6.png").is_file() {
                    exit.write(AppExit::Success);
                }
                return;
            }
        }
        review.timer = 0.;
        review.snapshots += 1;
        return;
    }
    review.full_size = window.0.resolution.physical_size() == UVec2::new(1920, 1080);
    if !review.full_size {
        // Never include minimized/small-window samples in the 1080p measurements.
        if matches!(
            review.mode.as_str(),
            "bench" | "bench16" | "benchplay" | "benchcue"
        ) {
            review.samples.clear();
            review.elapsed = 0.;
            review.bench_seconds = 0.;
            review.snapshots = 0;
            review.stage = Stage::Load;
        }
        return;
    }
    window.0.focused = true;
    window.1.grab_mode = CursorGrabMode::Locked;
    if review.mode != "orbit" || review.snapshots == 0 {
        controls.engaged = true;
    }
    keys.clear();
    motion.delta = Vec2::ZERO;
    if matches!(review.mode.as_str(), "transport" | "lighting") {
        review.elapsed += dt;
        if review.elapsed < 7. {
            return;
        }
        let count = if review.mode == "lighting" { 43 } else { 64 };
        if review.mode == "lighting" {
            let key = match review.snapshots {
                1 | 26 | 40 => Some(KeyCode::F2),
                3 | 5 | 7 | 9 | 11 | 28 | 30 | 32 | 34 | 36 => Some(KeyCode::Tab),
                14 | 38 => Some(KeyCode::ArrowLeft),
                17 | 20 => Some(KeyCode::ArrowRight),
                24 => Some(KeyCode::Escape),
                _ => None,
            };
            if let Some(key) = key {
                keys.reset(key);
                keys.press(key);
            }
        }
        if review.snapshots < count {
            frame(
                &mut commands,
                &review,
                format!("{}-{:02}", review.mode, review.snapshots),
            );
            review.snapshots += 1;
        } else if review
            .output
            .join(format!("{}-{:02}.rgba", review.mode, count - 1))
            .exists()
        {
            exit.write(AppExit::Success);
        }
        return;
    }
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
            ("side-vertical", 41.5),
            ("corner-vertical", 43.0),
            ("side-bed", 44.5),
            ("corner-bed", 46.),
            ("side-return", 47.5),
            ("corner-return", 49.),
            ("corner-flap", 50.5),
            ("side-flap", 52.),
            ("corner-end", 53.5),
        ]
        .get(review.snapshots)
            && elapsed > *at
        {
            frame(&mut commands, &review, (*name).to_string());
            review.snapshots += 1;
        }
        for (time, key) in [
            #[cfg(not(feature = "review-playable-cues"))]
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
        if elapsed > 54. && review.output.join("corner-end.rgba").exists() {
            exit.write(AppExit::Success);
        }
        return;
    }
    review.elapsed += dt;
    review.timer += dt;
    // Count real, unfiltered wall-clock intervals; do not capture while benchmarking.
    if matches!(
        review.mode.as_str(),
        "bench" | "bench16" | "benchplay" | "benchcue"
    ) {
        // Keep the four phases aligned with the CSV even after a 15-minute run.
        review.bench_seconds += time.delta_secs_f64();
        // The same HUD strings recur every cycle. A fresh atlas page for each
        // repeat can exhaust VRAM even when all mesh counts are stable.
        let pages = || atlases.values().map(Vec::len).sum::<usize>();
        if review.bench_seconds > 8. {
            if review.samples.is_empty() {
                info!("QA measurement start font_pages={}", pages());
            } else if review.bench_cycles > 1 {
                let elapsed = review.bench_seconds - 8.;
                let cycle = (elapsed / 30.) as u32;
                if cycle < review.bench_cycles
                    && elapsed - time.delta_secs_f64() < 30. * f64::from(cycle)
                {
                    info!("QA cycle {cycle} font_pages={}", pages());
                }
            }
            review.samples.push(time.delta_secs_f64() * 1000.);
        }
        if review.bench_seconds > 8. + 30. * f64::from(review.bench_cycles) {
            info!("QA measurement end font_pages={}", pages());
            let csv = review
                .samples
                .iter()
                .map(|ms| format!("{ms:.5}"))
                .collect::<Vec<_>>()
                .join("\n");
            let name = match review.mode.as_str() {
                "bench16" => "frame-ms-16.csv",
                "benchplay" => "frame-ms-play.csv",
                "benchcue" => "frame-ms-cue.csv",
                _ => "frame-ms.csv",
            };
            fs::write(review.output.join(name), csv).unwrap();
            exit.write(AppExit::Success);
            return;
        }
    }
    if matches!(
        review.mode.as_str(),
        "benchplay" | "benchcue" | "cue-finish"
    ) {
        return;
    }
    if review.mode == "bench16" {
        // Warm up with a full rack. Four equal 7.5 s intervals alternate
        // between the break and open play, in both player and overhead views.
        let sample_time = (review.bench_seconds - 8.).max(0.) as f32;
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
        controls.overview = (3.0..6.5).contains(&review.elapsed) || pass % 4 >= 2;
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
    if review.elapsed < 8.
        || matches!(
            review.mode.as_str(),
            "free"
                | "orbit"
                | "clearance"
                | "flex"
                | "racks"
                | "spin"
                | "stroke"
                | "replay"
                | "delivery"
                | "contact"
                | "dry-run"
                | "profiles"
                | "flight"
        )
    {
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
        let step = if review.slow_break() {
            std::time::Duration::from_secs_f64(1. / billiards_sim::HZ)
        } else {
            std::time::Duration::from_millis(20)
        };
        commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(step));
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
                // The first 100 of 130 counts in 40 ms reach the ball.
                // With the short-stroke correction this is 3.09x natural.
                let centered = if cfg!(feature = "review-delivery") {
                    6.5
                } else {
                    4.875 * (1. + 1. / 27.)
                };
                let expected = centered * shot.tip.speed_factor(session.setup().table.ball_mass_kg);
                assert!((shot.speed_mps - expected).abs() < 0.001, "{shot:?}");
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
                session.reset();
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
        let slow = review.slow_break();
        let follow = matches!(review.mode.as_str(), "follow" | "follow-slow");
        let power = follow || review.mode == "power" || slow;
        match review.stage {
            Stage::Load => {
                keys.reset_all();
                if review.mode == "break" {
                    assert!(session.select(5));
                } else {
                    assert_eq!(session.practice_count(), 1);
                    if review.mode == "repeat" {
                        session.reset();
                    }
                    if follow {
                        // Same 11 m/s reference, one change to the player's
                        // gesture: 128 counts up sets the tip at +0.40 R.
                        controls.overview = false;
                        keys.press(KeyCode::KeyE);
                        motion.delta.y = -128.;
                    }
                }
                assert_eq!(session.setup().practice.balls.len(), 16);
                review.stage = Stage::Aim;
                review.timer = 0.;
            }
            Stage::Aim if follow && keys.pressed(KeyCode::KeyE) => {
                controls.overview = false;
                keys.release(KeyCode::KeyE);
            }
            Stage::Aim if review.timer > 1.5 => {
                if power {
                    keys.press(KeyCode::KeyB);
                }
                keys.press(KeyCode::ShiftLeft);
                keys.press(KeyCode::KeyT);
                review.stage = Stage::Observe;
                review.timer = 0.;
            }
            Stage::Observe => {
                keys.release(KeyCode::KeyB);
                keys.release(KeyCode::ShiftLeft);
                keys.release(KeyCode::KeyT);
                let (count, interval) = if power { (125, 0.04) } else { (30, 0.08) };
                let stride = if cfg!(feature = "review-flight") {
                    55
                } else {
                    45
                };
                let capture = if slow {
                    // Exactly one real physics step per rendered frame. Check
                    // the recorded poses rather than relying on a float timer.
                    review.snapshots < 180 && !review.trajectory.is_empty()
                } else {
                    (power || review.mode == "break")
                        && review.snapshots < count
                        && review.timer >= review.snapshots as f32 * interval
                };
                if capture {
                    if slow {
                        assert_eq!(
                            review.trajectory.len(),
                            (review.snapshots + 1) * 16 * stride
                        );
                    }
                    let name = if power {
                        format!("{}-{:03}", review.mode, review.snapshots)
                    } else {
                        format!("break-{:02}", review.snapshots)
                    };
                    frame(&mut commands, &review, name);
                    review.snapshots += 1;
                    if slow && review.snapshots == 180 {
                        // Fast-forward the remaining free roll to check the
                        // complete shot against the normal capture.
                        commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                            std::time::Duration::from_millis(20),
                        ));
                    }
                }
                if let Some(report) = session.last_report() {
                    assert_eq!(report.command.speed_mps, if power { 11. } else { 4.5 });
                    #[cfg(feature = "review-spin")]
                    if power {
                        let tip = report.command.tip;
                        assert_eq!(tip.side, 0.);
                        let height = if follow { 0.4 } else { 0. };
                        assert!((tip.height - height).abs() < 1e-6);
                    }
                    let hits = report
                        .facts
                        .iter()
                        .filter(|fact| matches!(fact.kind, FactKind::BallContact { .. }))
                        .count();
                    assert!(hits >= 12, "incomplete break: {report:?}");
                    let ticks = report.facts.last().unwrap().tick as usize;
                    assert_eq!(review.trajectory.len(), ticks * 16 * stride);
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
                &[0.02, 0.30, 0.49, 0.55, 0.59, 0.68]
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

// Isolate the renderer from the simulator. Track a translating sphere with
// a fixed lens, spin a stripe in place, then hide all casters in one frame.
// The normal game, motion and replay tests never install these overrides.
#[cfg(feature = "review-orbit")]
fn transport_view(
    review: Res<Review>,
    session: Res<Session>,
    mut camera: Single<(&mut Transform, &mut Projection), With<Camera3d>>,
    mut cue: Single<&mut Visibility, With<scene::Cue>>,
    mut balls: Query<
        (&scene::BallVisual, &mut Transform, &mut Visibility),
        (Without<scene::Cue>, Without<Camera3d>),
    >,
) {
    // Render the actual opening during warmup. Hiding all the meshes here
    // would defer compilation of the resin pipelines until the first cut.
    let Some(frame) = review.snapshots.checked_sub(1) else {
        return;
    };
    let table = &session.setup().table;
    let offset = if (9..33).contains(&frame) {
        (frame - 8) as f32 * 0.00065
    } else {
        0.
    };
    let at = Vec3::new(-0.24 + offset, table.height_m + table.ball_radius_m, 0.12);
    **cue = Visibility::Hidden;
    for (ball, mut pose, mut visibility) in &mut balls {
        let show = match frame {
            1..=32 | 34..=37 => ball.number == 0,
            38..=61 => ball.number == 10,
            _ => false,
        };
        *visibility = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if show {
            let turn = (frame.saturating_sub(40).min(18) as f32) / 18.;
            *pose = Transform::from_translation(at)
                .with_rotation(Quat::from_rotation_x(turn * std::f32::consts::FRAC_PI_2));
        }
    }
    *camera.0 = Transform::from_translation(at + Vec3::new(0., 0.066, 0.188))
        .looking_at(at - Vec3::Y * 0.012, Vec3::Y);
    // Match scene::view_projection's shared mesh/depth specialization. A
    // Projection::Perspective here would start a new compile at frame 0.
    *camera.1 = Projection::custom(PerspectiveProjection {
        fov: 46_f32.to_radians(),
        near: 0.035,
        ..default()
    });
}

fn review_view(
    review: Res<Review>,
    session: Res<Session>,
    mut camera: Single<(&mut Transform, &mut Projection), With<Camera3d>>,
    mut saved_lens: Local<Option<(f32, f32)>>,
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
            e if e >= 52.5 => Some((Vec3::new(2.20, 0.95, 0.85), Vec3::new(1.19, 0.786, 0.565))),
            e if e >= 51. => Some((
                Vec3::new(-0.06, 0.862, -1.245),
                Vec3::new(0., 0.775, -0.727),
            )),
            e if e >= 49.5 => Some((Vec3::new(1.55, 0.91, 1.29), Vec3::new(1.255, 0.78, 0.716))),
            e if e >= 48. => Some((Vec3::new(1.82, 0.95, 1.12), Vec3::new(1.29, 0.702, 0.682))),
            e if e >= 46.5 => Some((Vec3::new(0.14, 0.96, 1.39), Vec3::new(0., 0.715, 0.71))),
            e if e >= 45. => Some((Vec3::new(1., 0.946, 0.365), Vec3::new(1.27, 0.826, 0.635))),
            e if e >= 43.5 => Some((Vec3::new(0., 0.946, 0.235), Vec3::new(0., 0.826, 0.685))),
            e if e >= 42. => Some((Vec3::new(1.269, 1.38, 0.634), Vec3::new(1.27, 0.80, 0.635))),
            e if e >= 40.5 => Some((Vec3::new(0., 1.38, 0.669), Vec3::new(0., 0.8, 0.67))),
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
    } else if review.mode == "cue-finish" && matches!(review.stage, Stage::Backswing) {
        // See the whole cue as the raised butt passes near the canopy.
        Some((Vec3::new(-0.32, 1.62, 2.4), Vec3::new(-0.32, 1.62, 0.)))
    } else if review.mode == "racks" {
        let table = &session.setup().table;
        let rows = if review.snapshots >= 59 { 1. } else { 2. };
        let center = Vec3::new(
            table.length_m * 0.25 + 3.0_f32.sqrt() * rows * table.ball_radius_m,
            table.height_m,
            0.,
        );
        // PreUpdate has just advanced the counter for the requested frame.
        match review.snapshots {
            14 => Some((
                center + Vec3::new(-0.34, 0.24, 0.09),
                center + Vec3::Y * 0.025,
            )),
            49..=51 | 53..=68 => Some((center + Vec3::new(-0.001, 0.38, 0.), center)),
            _ => None,
        }
    } else if review.mode == "contact"
        || (review.mode == "profiles" && (22..=46).contains(&(review.snapshots % PROFILE_FRAMES)))
    {
        let table = &session.setup().table;
        let at = Vec3::new(-0.59, table.height_m + table.ball_radius_m, 0.);
        Some((at + Vec3::new(0., 0.045, 0.26), at))
    } else if review.mode == "shots" && review.layout >= 3 {
        Some((Vec3::new(-0.32, 1.13, 0.19), Vec3::new(0., 0.798, 0.655)))
    } else {
        None
    };
    if position.is_some() || saved_lens.is_some() {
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
            let &mut (_, near) = saved_lens.get_or_insert((perspective.fov, perspective.near));
            perspective.fov = 46.0_f32.to_radians();
            // The reflections macro puts the front of the 10-ball only
            // 67 mm from the lens. Keep the entire ball in the review.
            perspective.near = near.min(0.035);
        } else if let Some((fov, near)) = saved_lens.take() {
            perspective.fov = fov;
            perspective.near = near;
        }
    }
    if let Some((eye, at)) = position {
        *camera.0 = Transform::from_translation(eye).looking_at(at, Vec3::Y);
    }
}

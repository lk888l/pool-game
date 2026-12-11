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
use billiards_domain::{BallRole, FactKind};
use billiards_game::{Session, SessionPhase};
use std::{fs, path::PathBuf};

pub struct VisualReview;
impl Plugin for VisualReview {
    fn build(&self, app: &mut App) {
        app.insert_resource(WinitSettings::continuous())
            .init_resource::<Review>()
            .add_systems(Update, input.before(controls::read_input))
            .add_systems(Update, review_view.after(scene::update_view))
            .add_systems(Last, release_pointer);
        if app.world().resource::<Review>().mode == "views" {
            app.sub_app_mut(RenderApp)
                .add_systems(ExtractSchedule, advance_view_clock);
        }
    }
}

fn advance_view_clock(mut main: ResMut<MainWorld>, pipelines: Res<PipelineCache>) {
    // The HUD can already render while the table and ball pipelines are still compiling.
    if pipelines.pipelines().next().is_some() && pipelines.waiting_pipelines().next().is_none() {
        let dt = main.resource::<Time<Real>>().delta_secs();
        main.resource_mut::<Review>().elapsed += dt.min(1. / 30.);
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
    mode: String,
    output: PathBuf,
    elapsed: f32,
    stage: Stage,
    layout: usize,
    timer: f32,
    pan: f32,
    snapshots: usize,
    samples: Vec<f64>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            mode: std::env::var("BILLIARDS_QA_MODE").unwrap(),
            output: std::env::var_os("BILLIARDS_QA_OUT").unwrap().into(),
            elapsed: 0.,
            stage: Stage::Load,
            layout: 0,
            timer: 0.,
            pan: 0.,
            snapshots: 0,
            samples: Vec::new(),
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
    win.1.grab_mode = CursorGrabMode::None;
    win.1.visible = true;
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
        ]
        .get(review.snapshots)
            && elapsed > *at
        {
            frame(&mut commands, &review, (*name).to_string());
            review.snapshots += 1;
        }
        if elapsed > 21.5 && review.output.join("resin-cue.rgba").exists() {
            exit.write(AppExit::Success);
        }
        return;
    }
    review.elapsed += dt;
    review.timer += dt;
    // Count real, unfiltered wall-clock intervals; do not capture while benchmarking.
    if review.mode == "bench" && review.elapsed > 8. {
        review.samples.push(time.delta_secs_f64() * 1000.);
        if review.elapsed > 38. {
            let csv = review
                .samples
                .iter()
                .map(|ms| format!("{ms:.5}"))
                .collect::<Vec<_>>()
                .join("\n");
            fs::write(review.output.join("frame-ms.csv"), csv).unwrap();
            exit.write(AppExit::Success);
            return;
        }
    }
    if review.elapsed < 8. {
        return;
    }
    assert_eq!(window.0.resolution.physical_size(), UVec2::new(1920, 1080));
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
            if phase >= 1. {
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
    mut camera: Single<&mut Transform, With<Camera3d>>,
) {
    let position = if review.mode == "views" {
        match review.elapsed {
            e if (8.5..10.).contains(&e) => {
                Some((Vec3::new(-0.32, 1.13, 0.19), Vec3::new(0., 0.798, 0.655)))
            }
            e if (10.0..11.5).contains(&e) => {
                Some((Vec3::new(0.84, 1.20, 0.27), Vec3::new(1.27, 0.798, 0.635)))
            }
            e if e >= 17.5 => {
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
            e if e >= 13.5 => {
                // Inspect the same patch of cloth at matching grazing angles.
                let at = Vec3::new(0., 0.801, -0.045);
                let sign = if e < 15.5 { -1. } else { 1. };
                Some((at + Vec3::new(sign * 1.12, 0.18, sign * 0.16), at))
            }
            e if e >= 11.5 => Some((Vec3::new(-2.8, 1.26, 2.65), Vec3::new(0., 0.55, 0.))),
            _ => None,
        }
    } else if review.mode == "shots" && review.layout >= 3 {
        Some((Vec3::new(-0.32, 1.13, 0.19), Vec3::new(0., 0.798, 0.655)))
    } else {
        None
    };
    if let Some((eye, at)) = position {
        **camera = Transform::from_translation(eye).looking_at(at, Vec3::Y);
    }
}

mod ball_set;
mod camera;
mod chalk;
mod controls;
mod cue;
mod delivery;
mod flex;
mod gt7;
mod hud;
mod impact;
mod mesh;
mod occlusion;
mod panel;
mod replay;
mod scene;
mod settings;
mod shaders;
mod strike_audio;
mod studio;
mod surface;
mod table_light;
mod transport;

use std::path::PathBuf;

use bevy::{
    prelude::*,
    window::{MonitorSelection, PrimaryWindow, WindowMode},
};
use billiards_domain::Catalog;
use billiards_game::GamePlugin;

/// A maximized window reserves space for the taskbar. Borderless mode uses
/// the monitor's native pixels without changing its display mode or refresh.
fn toggle_fullscreen(
    keys: Res<ButtonInput<KeyCode>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    if keys.just_pressed(KeyCode::F11) {
        window.mode = match window.mode {
            WindowMode::Windowed => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
            _ => WindowMode::Windowed,
        };
    }
}

fn bundled_file(name: &str) -> PathBuf {
    let relative = PathBuf::from("assets").join(name);
    if relative.is_file() {
        return relative;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let beside_exe = dir.join(&relative);
        if beside_exe.is_file() {
            return beside_exe;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

/// Physics is an ordered chain and there is just one 3D view. Dispatching
/// each short system to a worker costs more than running it inline here.
/// Update, the render thread and GPU still run concurrently.
fn configure_schedules(app: &mut App) {
    use bevy::{
        core_pipeline::schedule::Core3d,
        ecs::schedule::SingleThreadedExecutor,
        render::{ExtractSchedule, Render, RenderApp, renderer::RenderGraph},
    };
    let inline = |schedule: &mut Schedule| {
        schedule.set_executor(SingleThreadedExecutor::new());
    };
    app.edit_schedule(FixedUpdate, inline);
    app.sub_app_mut(RenderApp)
        .edit_schedule(ExtractSchedule, inline)
        .edit_schedule(Render, inline)
        .edit_schedule(RenderGraph, inline)
        .edit_schedule(Core3d, inline);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map_or_else(|| bundled_file("catalog.ron"), PathBuf::from);
    let catalog = Catalog::load(&path)?;
    let player = settings::Settings::load(&path);
    // Exercise catalogs can live anywhere. The renderer's models and textures
    // travel together with the installed desktop content.
    let visuals_file = bundled_file("table-visuals.ron");
    let skins = scene::TableSkins::load(&visuals_file)?;
    let art_root =
        std::fs::canonicalize(visuals_file.parent().expect("asset file has a directory"))?;
    let mut window = Window {
        title: "中式台球训练".into(),
        resolution: (1280, 800).into(),
        present_mode: bevy::window::PresentMode::AutoVsync,
        // Prefer a short presentation queue when aligning a fine cut.
        desired_maximum_frame_latency: std::num::NonZeroU32::new(1),
        ..default()
    };
    window.set_maximized(true);
    // A single table has many short tasks. More compute workers increased
    // frame-time spikes during aiming and panning without improving throughput.
    // Leave IO, async compute and the separate render thread at their defaults.
    let mut pools = bevy::app::TaskPoolPlugin::default();
    pools.task_pool_options.compute.max_threads = 2;
    App::new()
        .insert_resource(skins)
        .insert_resource(player)
        .add_plugins(
            DefaultPlugins
                .set(pools)
                .set(AssetPlugin {
                    file_path: art_root.to_string_lossy().into_owned(),
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: Some(window),
                    ..default()
                }),
        )
        .add_plugins((
            GamePlugin::new(catalog),
            replay::ReplayPlugin,
            controls::ControlsPlugin,
            strike_audio::StrikeAudioPlugin,
            shaders::BilliardsMaterialsPlugin,
            transport::TransportPlugin,
            gt7::Gt7Plugin,
            hud::warmup::WarmupPlugin,
            configure_schedules,
        ))
        .add_systems(Startup, (studio::spawn, scene::equipment, hud::spawn))
        .add_systems(
            Update,
            (
                toggle_fullscreen,
                studio::finish_gallery,
                // Apply scene spawns before interpolating. Lighting and the
                // fixture must see the same ball, camera and cue poses.
                (
                    scene::update_table,
                    scene::spawn_balls,
                    (scene::update_balls, scene::update_view, cue::select),
                    (surface::flex_nets, cue::clip_near_eye),
                    (table_light::upload, studio::fixture_visibility),
                )
                    .chain(),
                hud::refresh,
                hud::update_racks,
                hud::timeline,
                hud::update_chalk,
                hud::update_tip,
                hud::update_elevation,
                panel::refresh.after(toggle_fullscreen),
                hud::drop_ring
                    .after(panel::refresh)
                    .after(scene::update_view),
            ),
        )
        .run();
    Ok(())
}

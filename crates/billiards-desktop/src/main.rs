mod ball_set;
mod controls;
mod cue;
mod delivery;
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
    App::new()
        .insert_resource(skins)
        .insert_resource(player)
        .add_plugins(
            DefaultPlugins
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
            gt7::Gt7Plugin,
            hud::warmup::WarmupPlugin,
        ))
        .add_systems(Startup, (studio::spawn, scene::equipment, hud::spawn))
        .add_systems(
            Update,
            (
                toggle_fullscreen,
                scene::update_table,
                scene::spawn_balls,
                scene::update_balls,
                scene::update_view,
                surface::flex_nets,
                cue::select,
                cue::clip_near_eye,
                table_light::upload,
                studio::finish_gallery,
                studio::fixture_visibility,
                hud::refresh,
                hud::update_racks,
                hud::timeline,
                hud::update_tip,
                hud::update_elevation,
                panel::refresh,
                hud::drop_ring,
            )
                .chain(),
        )
        .run();
    Ok(())
}

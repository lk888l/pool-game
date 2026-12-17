//! Keep the first address covered until the room and GPU pipelines are ready.
use super::{Language, ink};
use bevy::{
    pbr::Lightmap,
    prelude::*,
    render::{ExtractSchedule, MainWorld, RenderApp, render_resource::PipelineCache},
    text::FontWeight,
};

pub struct WarmupPlugin;

impl Plugin for WarmupPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Last, finish.run_if(resource_exists::<Warmup>));
        app.sub_app_mut(RenderApp)
            .add_systems(ExtractSchedule, observe_pipelines);
    }
}

#[derive(Resource)]
pub struct Warmup {
    cover: Entity,
    pipelines_ready: bool,
    timed_out: bool,
    frames: u8,
}

pub fn ready(state: Option<Res<Warmup>>) -> bool {
    state.is_none()
}

fn observe_pipelines(
    mut main: ResMut<MainWorld>,
    cache: Res<PipelineCache>,
    hybrid: Option<ResMut<crate::hybrid_tonemapping::HybridStatus>>,
) {
    let elapsed = main.resource::<Time<Real>>().elapsed_secs();
    if let Some(mut state) = main.get_resource_mut::<Warmup>() {
        // Decide on fallback before Last can remove the cover.
        state.timed_out = elapsed >= 30.;
        state.pipelines_ready = hybrid.is_none_or(|mut status| status.ready(state.timed_out))
            && cache.pipelines().next().is_some()
            && cache.waiting_pipelines().next().is_none();
    }
}

fn finish(
    mut commands: Commands,
    mut state: ResMut<Warmup>,
    time: Res<Time<Real>>,
    server: Res<AssetServer>,
    roots: Query<&WorldAssetRoot>,
    maps: Query<&Lightmap>,
) {
    // Materials can only queue their GPU pipelines after their assets arrive.
    // Confirm readiness across the main/render worlds for consecutive frames.
    let loaded = state.pipelines_ready
        && !roots.is_empty()
        && roots
            .iter()
            .all(|root| server.is_loaded_with_dependencies(root.id()))
        && maps
            .iter()
            .next()
            .is_some_and(|map| server.is_loaded(map.image.id()));
    state.frames = if loaded { state.frames + 1 } else { 0 };
    if state.frames < 4 {
        if !state.timed_out {
            return;
        }
        warn!("Initial scene is taking longer than expected. Removing the loading screen.");
    }
    commands.entity(state.cover).despawn();
    commands.remove_resource::<Warmup>();
    info!("Table ready at {:.2} s", time.elapsed_secs());
}

pub(super) fn spawn(
    commands: &mut Commands,
    language: &Language,
    font: impl Fn(f32, FontWeight) -> TextFont,
    ivory: Handle<Image>,
) {
    let centered = Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    };
    let cover = commands
        .spawn((
            GlobalZIndex(100),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                ..centered.clone()
            },
            BackgroundColor(ink(13, 29, 28)),
            children![
                (
                    Node {
                        width: px(58),
                        height: px(58),
                        margin: UiRect::bottom(px(12)),
                        border_radius: BorderRadius::MAX,
                        ..centered
                    },
                    ImageNode::new(ivory),
                    BoxShadow::new(Color::BLACK.with_alpha(0.45), px(0), px(5), px(1), px(11)),
                    children![(
                        Node {
                            width: px(10),
                            height: px(10),
                            border_radius: BorderRadius::MAX,
                            ..default()
                        },
                        BackgroundColor(ink(181, 40, 37)),
                    )],
                ),
                (
                    Text::new(language.text("中式台球训练", "Chinese Pool")),
                    font(25., FontWeight::SEMIBOLD),
                    TextColor(ink(240, 237, 222)),
                ),
                (
                    Text::new(language.text("正在准备球房…", "Preparing the room…")),
                    font(14., FontWeight::NORMAL),
                    TextColor(ink(186, 195, 172)),
                ),
            ],
        ))
        .id();
    commands.insert_resource(Warmup {
        cover,
        pipelines_ready: false,
        timed_out: false,
        frames: 0,
    });
}

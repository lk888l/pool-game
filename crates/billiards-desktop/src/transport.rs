//! Table-space light transport. The receiver coordinates are fixed on the
//! slate or relative to the centre of a sphere, independent of the camera.
//! This keeps history out of MSAA, the HUD, and the final colour transform.
use crate::{
    settings::{LightingQuality as Quality, Settings},
    shaders::{BaizeMaterial, ResinBallMaterial},
    table_light::TableLight,
};
use bevy::{
    asset::RenderAssetUsages,
    core_pipeline::schedule::camera_driver,
    image::ImageSampler,
    prelude::*,
    render::{
        RenderApp, RenderStartup,
        extract_resource::ExtractResourcePlugin,
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{
                sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d,
                texture_cube, texture_storage_2d,
            },
            *,
        },
        renderer::{RenderContext, RenderGraph},
        storage::{GpuShaderBuffer, ShaderBuffer},
        texture::GpuImage,
    },
    shader::ShaderDefVal,
};

// Four rows of eight octahedral charts. Each includes a mirrored one-texel
// border. Additional balls use the analytic lighting path and still cast shadows.
const SLOTS: u32 = 32;
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;

impl Quality {
    fn bed(self) -> UVec2 {
        let width = match self {
            Self::Performance => 512,
            Self::Balanced => 1024,
            Self::Cinematic => 1536,
        };
        UVec2::new(width, width / 2)
    }

    fn tile(self) -> u32 {
        match self {
            Self::Performance => 24,
            Self::Balanced => 32,
            Self::Cinematic => 48,
        }
    }

    pub fn reflections(self) -> u32 {
        match self {
            Self::Performance => 1,
            Self::Balanced => 2,
            Self::Cinematic => 3,
        }
    }

    pub fn samples(self) -> u32 {
        match self {
            Self::Performance => 6,
            Self::Balanced => 12,
            Self::Cinematic => 32,
        }
    }

    fn settle(self) -> u8 {
        match self {
            Self::Performance => 4,
            Self::Balanced => 8,
            Self::Cinematic => 16,
        }
    }
}

#[derive(Clone)]
pub struct LightMaps {
    pub quality: Quality,
    pub incident: Handle<Image>,
    pub bounce: Handle<Image>,
    pub irradiance: Handle<Image>,
    raw: Handle<Image>,
    history: Handle<ShaderBuffer>,
}

impl LightMaps {
    pub fn new(
        quality: Quality,
        images: &mut Assets<Image>,
        buffers: &mut Assets<ShaderBuffer>,
    ) -> Self {
        let mut make = |label: &'static str, size: UVec2| {
            let mut image = Image::new_uninit(
                Extent3d {
                    width: size.x,
                    height: size.y,
                    ..default()
                },
                TextureDimension::D2,
                FORMAT,
                RenderAssetUsages::RENDER_WORLD,
            );
            image.texture_descriptor.label = Some(label);
            image.texture_descriptor.usage = TextureUsages::STORAGE_BINDING
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_DST;
            image.sampler = ImageSampler::linear();
            images.add(image)
        };
        let atlas = UVec2::new(8, SLOTS / 8) * quality.tile();
        let bed = quality.bed();
        info!("BILLIARDS_LIGHTING {quality:?}, bed {bed}, sphere charts {atlas}");
        Self {
            quality,
            incident: make("Direct light on the slate", bed),
            bounce: make("Ball bounce on the slate", bed),
            irradiance: make("Filtered sphere irradiance", atlas),
            raw: make("Sphere samples", atlas),
            // Two vec4s per texel, exclusively owned by the resolve invocation.
            history: buffers.add(ShaderBuffer::with_size(
                u64::from(atlas.x * atlas.y) * 32,
                RenderAssetUsages::RENDER_WORLD,
            )),
        }
    }
}

pub struct TransportPlugin;

impl Plugin for TransportPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractResourcePlugin::<TableLight>::default())
            .add_systems(Update, select_quality.before(crate::table_light::upload));
        app.sub_app_mut(RenderApp)
            .add_systems(RenderStartup, init)
            .add_systems(RenderGraph, transport.before(camera_driver));
    }
}

// Preview the draft immediately. Cancelling restores the previous maps'
// dimensions and starts with empty history. Binding layouts never change.
fn select_quality(
    settings: Res<Settings>,
    mut light: ResMut<TableLight>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut cloth: ResMut<Assets<BaizeMaterial>>,
    mut balls: ResMut<Assets<ResinBallMaterial>>,
) {
    let quality = settings.lighting();
    if quality == light.maps.quality {
        return;
    }
    let maps = LightMaps::new(quality, &mut images, &mut buffers);
    for (_, material) in cloth.iter_mut() {
        material.extension.bounce = maps.bounce.clone();
    }
    for (_, material) in balls.iter_mut() {
        material.extension.set_light_maps(&maps);
    }
    light.maps = maps;
}

struct Kernel {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

#[derive(Resource)]
struct Kernels([Kernel; 4]);

fn init(mut commands: Commands, server: Res<AssetServer>, cache: Res<PipelineCache>) {
    let shader = server.load("shaders/transport.wesl");
    let kernel = |name: &'static str, entries: &[BindGroupLayoutEntry]| {
        let layout = BindGroupLayoutDescriptor::new(name, entries);
        let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(name.into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            entry_point: Some(name.into()),
            // Share the exact scene layout and lighting functions with forward materials.
            shader_defs: vec![ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 0)],
            ..default()
        });
        Kernel { layout, id }
    };
    let output = || {
        (
            0,
            texture_storage_2d(FORMAT, StorageTextureAccess::WriteOnly),
        )
    };
    let data = || (106, storage_buffer_read_only_sized(false, None));
    let history = || (1, storage_buffer_sized(false, None));
    let linear = || (102, sampler(SamplerBindingType::Filtering));
    let float = TextureSampleType::Float { filterable: true };
    let room = || (103, texture_cube(float));
    let stage = ShaderStages::COMPUTE;
    commands.insert_resource(Kernels([
        kernel(
            "slate",
            &BindGroupLayoutEntries::with_indices(stage, (output(), data(), linear(), room())),
        ),
        kernel(
            "trace",
            &BindGroupLayoutEntries::with_indices(
                stage,
                (
                    output(),
                    data(),
                    history(),
                    linear(),
                    room(),
                    (107, texture_2d(float)),
                ),
            ),
        ),
        kernel(
            "resolve",
            &BindGroupLayoutEntries::with_indices(
                stage,
                (output(), data(), history(), (2, texture_2d(float))),
            ),
        ),
        kernel(
            "gather",
            &BindGroupLayoutEntries::with_indices(
                stage,
                (output(), data(), linear(), (109, texture_2d(float))),
            ),
        ),
    ]));
}

#[derive(PartialEq, Eq)]
struct Inputs {
    buffers: [BufferId; 2],
    views: [TextureViewId; 5],
}

#[derive(Default)]
struct Dispatch {
    groups: Option<(Inputs, [BindGroup; 4])>,
    revision: u64,
    remaining: u8,
}

impl Dispatch {
    // After convergence a stationary table, including arbitrary camera orbits,
    // needs no more compute work. Only the directional samples need refinement.
    fn advance(&mut self, revision: u64, quality: Quality) -> Option<usize> {
        let changed = self.revision != revision;
        if changed {
            self.revision = revision;
            self.remaining = quality.settle();
        }
        self.remaining = self.remaining.checked_sub(1)?;
        Some(usize::from(!changed))
    }
}

fn transport(
    mut ctx: RenderContext,
    light: Option<Res<TableLight>>,
    kernels: Res<Kernels>,
    cache: Res<PipelineCache>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    images: Res<RenderAssets<GpuImage>>,
    mut dispatch: Local<Dispatch>,
) {
    let Some(light) = light else { return };
    if light.revision == 0 {
        return;
    }
    let maps = &light.maps;
    let [Some(scene), Some(history)] =
        [&light.snapshot, &maps.history].map(|id| buffers.get(id).map(|gpu| &gpu.buffer))
    else {
        return;
    };
    let [
        Some(room),
        Some(direct),
        Some(bounce),
        Some(raw),
        Some(filtered),
    ] = [
        &light.room,
        &maps.incident,
        &maps.bounce,
        &maps.raw,
        &maps.irradiance,
    ]
    .map(|id| images.get(id))
    else {
        return;
    };
    let pipelines = kernels
        .0
        .each_ref()
        .map(|k| cache.get_compute_pipeline(k.id));
    if pipelines.iter().any(Option::is_none) {
        return;
    }

    let inputs = Inputs {
        buffers: [scene.id(), history.id()],
        views: [room, direct, bounce, raw, filtered].map(|t| t.texture_view.id()),
    };
    if dispatch
        .groups
        .as_ref()
        .is_none_or(|(key, _)| *key != inputs)
    {
        let group = |i: usize, entries: &[BindGroupEntry]| {
            ctx.render_device().create_bind_group(
                "Table transport",
                &cache.get_bind_group_layout(&kernels.0[i].layout),
                entries,
            )
        };
        let data = || (106, scene.as_entire_buffer_binding());
        let memory = || (1, history.as_entire_buffer_binding());
        let linear = (102, &direct.sampler);
        let probe = (103, &room.texture_view);
        dispatch.groups = Some((
            inputs,
            [
                group(
                    0,
                    &BindGroupEntries::with_indices((
                        (0, &direct.texture_view),
                        data(),
                        linear,
                        probe,
                    )),
                ),
                group(
                    1,
                    &BindGroupEntries::with_indices((
                        (0, &raw.texture_view),
                        data(),
                        memory(),
                        linear,
                        probe,
                        (107, &direct.texture_view),
                    )),
                ),
                group(
                    2,
                    &BindGroupEntries::with_indices((
                        (0, &filtered.texture_view),
                        data(),
                        memory(),
                        (2, &raw.texture_view),
                    )),
                ),
                group(
                    3,
                    &BindGroupEntries::with_indices((
                        (0, &bounce.texture_view),
                        data(),
                        linear,
                        (109, &filtered.texture_view),
                    )),
                ),
            ],
        ));
        dispatch.revision = 0;
        info!("BILLIARDS_LIGHTING active=surface-cache");
    }
    let Some(first) = dispatch.advance(light.revision, maps.quality) else {
        return;
    };
    let bed = maps.quality.bed() / 8;
    let tile = maps.quality.tile() / 8;
    let size = UVec3::new(tile, tile, light.visible.min(SLOTS));
    let grids = [bed.extend(1), size, size, bed.extend(1)];
    let (_, groups) = dispatch.groups.as_ref().unwrap();
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("Table light transport"),
            ..default()
        });
    for i in first..4 {
        let grid = grids[i];
        if grid.z == 0 {
            continue;
        }
        pass.set_pipeline(pipelines[i].unwrap());
        pass.set_bind_group(0, &groups[i], &[]);
        pass.dispatch_workgroups(grid.x, grid.y, grid.z);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_receivers_refresh_immediately_then_the_cache_sleeps() {
        for quality in Quality::ALL {
            let mut state = Dispatch::default();
            // Match the discrete azimuth counts in floor_integral.
            let sectors = match quality.samples() {
                6 => 3,
                12 => 4,
                32 => 8,
                _ => panic!("check the GPU sampling pattern"),
            };
            assert_eq!(quality.samples() % sectors, 0);
            assert_eq!(quality.tile() % 8, 0);
            assert_eq!(quality.bed() % 8, UVec2::ZERO);
            for revision in 1..=3 {
                assert_eq!(state.advance(revision, quality), Some(0));
            }
            for _ in 1..quality.settle() {
                assert_eq!(state.advance(3, quality), Some(1));
            }
            assert_eq!(state.advance(3, quality), None);
            assert_eq!(state.advance(3, quality), None);
            assert_eq!(state.advance(4, quality), Some(0));
        }
    }
}

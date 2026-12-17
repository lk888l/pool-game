//! Map the main camera's HDR buffer once, after bloom. Native Tony remains
//! installed as the fallback for a missing mask, LUT or pipeline.
mod mask;

use bevy::{
    asset::LoadState,
    core_pipeline::{
        Core3dSystems, FullscreenShader,
        schedule::Core3d,
        tonemapping::{Tonemapping, TonemappingLuts, tonemapping},
    },
    image::{ImageLoaderSettings, ImageSampler},
    post_process::bloom::bloom,
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{sampler, texture_2d, texture_3d, uniform_buffer},
            *,
        },
        renderer::{RenderAdapter, RenderContext, ViewQuery},
        texture::GpuImage,
        view::{ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms},
    },
    shader::{ShaderCacheError, ShaderDefVal},
};

pub struct HybridTonemappingPlugin;

#[derive(Component, Clone, Copy, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct HybridCamera;

#[derive(Component)]
pub struct PreserveOriginalTonemapping;

const LUT: &str = "studio/gt7.ktx2";

fn use_gt7(mode: Option<&str>) -> bool {
    match mode {
        Some("gt7") | None => true,
        Some("tony") => false,
        Some(other) => {
            warn!("Unknown BILLIARDS_TONEMAP={other:?}, using TonyMcMapface");
            false
        }
    }
}

impl Plugin for HybridTonemappingPlugin {
    fn build(&self, app: &mut App) {
        if !use_gt7(std::env::var("BILLIARDS_TONEMAP").ok().as_deref()) {
            info!("BILLIARDS_TONEMAP active=tony");
            return;
        }
        app.add_plugins(ExtractComponentPlugin::<HybridCamera>::default());
        mask::install(app);
        app.sub_app_mut(RenderApp)
            .init_resource::<HybridStatus>()
            .add_systems(RenderStartup, check_adapter)
            .add_systems(
                Render,
                init_pipeline
                    .in_set(RenderSystems::PrepareResources)
                    .run_if(not(resource_exists::<HybridPipeline>)),
            )
            .add_systems(
                Core3d,
                (
                    map_scene.after(bloom).before(tonemapping),
                    restore_tony.after(tonemapping),
                )
                    .in_set(Core3dSystems::PostProcess),
            );
    }
}

#[derive(Default, Resource, PartialEq)]
pub(crate) enum HybridStatus {
    #[default]
    Loading,
    Active,
    Disabled,
}

impl HybridStatus {
    fn disabled(&self) -> bool {
        *self == Self::Disabled
    }

    fn fallback(&mut self, reason: &str) {
        warn!("BILLIARDS_TONEMAP active=tony fallback: {reason}");
        *self = Self::Disabled;
    }

    pub(crate) fn ready(&mut self, timed_out: bool) -> bool {
        if *self == Self::Loading && timed_out {
            self.fallback("initialization timed out waiting for coverage, LUT or pipeline");
        }
        *self != Self::Loading
    }
}

#[derive(Resource)]
struct HybridPipeline {
    layout: BindGroupLayoutDescriptor,
    id: CachedRenderPipelineId,
    lut: Handle<Image>,
    show_mask: bool,
}

fn check_adapter(adapter: Res<RenderAdapter>, mut status: ResMut<HybridStatus>) {
    let flags = adapter
        .get_texture_format_features(TextureFormat::R8Unorm)
        .flags;
    if !flags.contains(
        TextureFormatFeatureFlags::MULTISAMPLE_X4 | TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE,
    ) {
        status.fallback("4x MSAA coverage resolve unavailable");
    }
}

fn init_pipeline(
    mut commands: Commands,
    server: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
    pipelines: Res<PipelineCache>,
    mut status: ResMut<HybridStatus>,
    mut shader: Local<Option<Handle<Shader>>>,
) {
    if status.disabled() {
        return;
    }
    // A queued pipeline referring to an absent shader would keep the
    // renderer's global warmup queue nonempty even after falling back.
    let shader = shader.get_or_insert_with(|| server.load("shaders/hybrid_tonemapping.wesl"));
    match server.get_load_state(shader.id()) {
        Some(LoadState::Loaded) => {}
        Some(LoadState::Failed(_)) => {
            status.fallback("hybrid shader failed to load");
            return;
        }
        _ => return,
    }
    let lut = server
        .load_builder()
        .with_settings(|settings: &mut ImageLoaderSettings| {
            settings.is_srgb = false;
            settings.sampler = ImageSampler::linear();
        })
        .load(LUT);
    let layout = BindGroupLayoutDescriptor::new(
        "hybrid tone mapping",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_3d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_3d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let show_mask = std::env::var_os("BILLIARDS_QA_MODE").is_some()
        && std::env::var("BILLIARDS_QA_MASK").is_ok_and(|s| s == "1");
    let mut shader_defs = vec![
        "TONEMAP_METHOD_TONY_MC_MAPFACE".into(),
        ShaderDefVal::UInt("TONEMAPPING_LUT_TEXTURE_BINDING_INDEX".into(), 3),
        ShaderDefVal::UInt("TONEMAPPING_LUT_SAMPLER_BINDING_INDEX".into(), 4),
    ];
    if show_mask {
        shader_defs.push("SHOW_COVERAGE".into());
    }
    let id = pipelines.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("hybrid tone mapping".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: shader.clone(),
            shader_defs,
            targets: vec![Some(ColorTargetState {
                format: TextureFormat::Rgba16Float,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            ..default()
        }),
        ..default()
    });
    commands.insert_resource(HybridPipeline {
        layout,
        id,
        lut,
        show_mask,
    });
}

type SceneView = (
    &'static ViewTarget,
    &'static ViewUniformOffset,
    Option<&'static mask::Coverage>,
    &'static mut Tonemapping,
);

// The main camera usually reuses the same HDR source and resolve texture.
// Rebuild on a resize, a swap of HDR targets or a LUT/uniform replacement.
#[derive(PartialEq)]
struct Inputs {
    view: BufferId,
    hdr: TextureViewId,
    mask: TextureViewId,
    tony: TextureViewId,
    gt7: TextureViewId,
}

#[allow(clippy::too_many_arguments)]
fn map_scene(
    view: ViewQuery<SceneView, With<HybridCamera>>,
    mut status: ResMut<HybridStatus>,
    pipeline: Option<Res<HybridPipeline>>,
    pipelines: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    server: Res<AssetServer>,
    luts: Res<TonemappingLuts>,
    uniforms: Res<ViewUniforms>,
    mut cached: Local<Option<(Inputs, BindGroup)>>,
    mut ctx: RenderContext,
) {
    let Some(pipeline) = pipeline else { return };
    if status.disabled() {
        return;
    }
    let (target, offset, coverage, mut method) = view.into_inner();
    if *method != Tonemapping::TonyMcMapface
        || target.main_texture_format() != TextureFormat::Rgba16Float
    {
        return;
    }
    let Some(gt7) = images.get(&pipeline.lut) else {
        if let Some(LoadState::Failed(_)) = server.get_load_state(pipeline.lut.id()) {
            status.fallback("GT7 LUT failed to load");
        }
        return;
    };
    let desc = &gt7.texture_descriptor;
    if desc.dimension != TextureDimension::D3
        || desc.format != TextureFormat::Rgba16Float
        || desc.size
            != (Extent3d {
                width: 65,
                height: 65,
                depth_or_array_layers: 65,
            })
    {
        status.fallback("expected 65³ RGBA16F GT7 LUT");
        return;
    }
    let Some(render_pipeline) = pipelines.get_render_pipeline(pipeline.id) else {
        if let CachedPipelineState::Err(
            ShaderCacheError::ProcessShaderError(_) | ShaderCacheError::CreateShaderModule(_),
        ) = pipelines.get_render_pipeline_state(pipeline.id)
        {
            status.fallback("hybrid shader failed to compile");
        }
        return;
    };
    let (Some(mask), Some(tony), Some(buffer)) = (
        coverage.and_then(mask::Coverage::view),
        images.get(&luts.tony_mc_mapface),
        uniforms.uniforms.buffer(),
    ) else {
        if *status == HybridStatus::Active {
            warn!("BILLIARDS_TONEMAP temporary fallback to Tony (view resources unavailable)");
            *status = HybridStatus::Loading;
        }
        return;
    };

    // This swaps the view's two HDR textures. All early returns must precede it.
    let post = target.post_process_write();
    let inputs = Inputs {
        view: buffer.id(),
        hdr: post.source.id(),
        mask: mask.id(),
        tony: tony.texture_view.id(),
        gt7: gt7.texture_view.id(),
    };
    let group = match &mut *cached {
        Some((last, group)) if *last == inputs => group,
        slot => {
            let group = ctx.render_device().create_bind_group(
                "hybrid tone mapping",
                &pipelines.get_bind_group_layout(&pipeline.layout),
                &BindGroupEntries::sequential((
                    &uniforms.uniforms,
                    post.source,
                    mask,
                    &tony.texture_view,
                    &tony.sampler,
                    &gt7.texture_view,
                    &gt7.sampler,
                )),
            );
            &mut slot.insert((inputs, group)).1
        }
    };
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("hybrid tone mapping"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            ..default()
        });
    pass.set_pipeline(render_pipeline);
    pass.set_bind_group(0, &*group, &[offset.offset]);
    pass.draw(0..3, 0..1);

    // Only the extracted camera is changed. Native tonemapping checks this
    // flag before swapping textures. Restore it in the same view schedule.
    *method = Tonemapping::None;
    if *status != HybridStatus::Active {
        info!(
            "BILLIARDS_TONEMAP active={}",
            if pipeline.show_mask { "mask" } else { "gt7" }
        );
        *status = HybridStatus::Active;
    }
}

fn restore_tony(view: ViewQuery<&mut Tonemapping, With<HybridCamera>>) {
    let mut method = view.into_inner();
    if *method == Tonemapping::None {
        *method = Tonemapping::TonyMcMapface;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_explicit_modes() {
        assert!(use_gt7(None));
        assert!(use_gt7(Some("gt7")));
        assert!(!use_gt7(Some("tony")));
        assert!(!use_gt7(Some("other")));
    }

    #[test]
    fn warmup_needs_a_draw_or_a_permanent_fallback() {
        let mut status = HybridStatus::Loading;
        assert!(!status.ready(false));
        assert!(status.ready(true));
        assert!(status.disabled());
        let mut active = HybridStatus::Active;
        assert!(active.ready(true));
        assert!(!active.disabled());
    }
}

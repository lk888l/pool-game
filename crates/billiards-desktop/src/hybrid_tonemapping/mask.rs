//! Reuse the opaque pass's depth per sample so balls, the cue and pocket
//! fittings take precedence over the three protected table surfaces.
use std::collections::HashMap;

use bevy::{
    asset::LoadState,
    core_pipeline::{
        Core3d, Core3dSystems,
        core_3d::{CORE_3D_DEPTH_FORMAT, main_opaque_pass_3d, main_transparent_pass_3d},
    },
    ecs::system::SystemParam,
    mesh::MeshVertexBufferLayoutRef,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems,
        camera::ExtractedCamera,
        mesh::{RenderMesh, allocator::MeshAllocator},
        render_asset::RenderAssets,
        render_resource::{binding_types::uniform_buffer, *},
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        texture::TextureCache,
        view::{ViewDepthStencilTexture, ViewUniform, ViewUniformOffset, ViewUniforms},
    },
    shader::ShaderCacheError,
};

use super::{HybridCamera, HybridStatus, PreserveOriginalTonemapping};

const SAMPLES: u32 = 4;
const FORMAT: TextureFormat = TextureFormat::R8Unorm;
// One mesh each for the bed, cushion noses and wooden rails.
const SURFACES: usize = 3;
type Models = [Mat4; SURFACES];

pub(super) fn install(app: &mut App) {
    let Some(render) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render
        .world_mut()
        .register_required_components::<HybridCamera, Coverage>();
    render
        .init_resource::<Surfaces>()
        .add_systems(ExtractSchedule, extract)
        .add_systems(RenderStartup, init)
        .add_systems(Render, reset.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Render,
            prepare
                .in_set(RenderSystems::PrepareBindGroups)
                .run_if(enabled),
        )
        .add_systems(
            Core3d,
            draw.in_set(Core3dSystems::MainPass)
                .after(main_opaque_pass_3d)
                .before(main_transparent_pass_3d)
                .run_if(enabled),
        );
}

fn enabled(status: Res<HybridStatus>) -> bool {
    !status.disabled()
}

#[derive(Component, Default)]
pub(super) struct Coverage(Option<TextureView>);

impl Coverage {
    pub(super) fn view(&self) -> Option<&TextureView> {
        self.0.as_ref()
    }
}

// Invalidate before view rendering even when a missing view component or a
// disabled effect prevents the draw system from running at all.
fn reset(mut views: Query<&mut Coverage>) {
    for mut coverage in &mut views {
        coverage.0 = None;
    }
}

#[derive(Resource, Default)]
struct Surfaces(Vec<(AssetId<Mesh>, Mat4)>);

fn extract(
    meshes: Extract<Query<(&Mesh3d, &GlobalTransform), With<PreserveOriginalTonemapping>>>,
    mut surfaces: ResMut<Surfaces>,
) {
    surfaces.0.clear();
    surfaces.0.extend(
        meshes
            .iter()
            .map(|(mesh, transform)| (mesh.id(), transform.to_matrix())),
    );
}

#[derive(Resource)]
struct MaskPipeline {
    shader: Handle<Shader>,
    layout: BindGroupLayoutDescriptor,
    variants: HashMap<MeshVertexBufferLayoutRef, CachedRenderPipelineId>,
    models: UniformBuffer<Models>,
    bindings: Option<(BufferId, BindGroup)>,
}

fn init(mut commands: Commands, server: Res<AssetServer>) {
    let layout = BindGroupLayoutDescriptor::new(
        "table mask",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX,
            (
                uniform_buffer::<ViewUniform>(true),
                uniform_buffer::<Models>(false),
            ),
        ),
    );
    commands.insert_resource(MaskPipeline {
        shader: server.load("shaders/tonemap_mask.wesl"),
        layout,
        variants: default(),
        models: default(),
        bindings: None,
    });
}

impl MaskPipeline {
    fn specialize(&mut self, mesh: &RenderMesh, cache: &PipelineCache) {
        if self.variants.contains_key(&mesh.layout) {
            return;
        }
        let Ok(positions) = mesh
            .layout
            .0
            .get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])
        else {
            return;
        };
        if positions.attributes[0].format != VertexFormat::Float32x3 {
            return;
        }
        let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("table mask".into()),
            layout: vec![self.layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                buffers: vec![positions],
                ..default()
            },
            primitive: PrimitiveState {
                cull_mode: Some(Face::Back),
                ..default()
            },
            multisample: MultisampleState {
                count: SAMPLES,
                ..default()
            },
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::Equal),
                stencil: default(),
                bias: default(),
            }),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                targets: vec![Some(ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: ColorWrites::RED,
                })],
                ..default()
            }),
            ..default()
        });
        self.variants.insert(mesh.layout.clone(), id);
    }
}

#[derive(SystemParam)]
struct MaskAssets<'w> {
    server: Res<'w, AssetServer>,
    meshes: Res<'w, RenderAssets<RenderMesh>>,
    cache: Res<'w, PipelineCache>,
}

fn prepare(
    surfaces: Res<Surfaces>,
    assets: MaskAssets,
    mut pipeline: ResMut<MaskPipeline>,
    mut status: ResMut<HybridStatus>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    uniforms: Res<ViewUniforms>,
) {
    if pipeline.variants.is_empty() {
        match assets.server.get_load_state(pipeline.shader.id()) {
            Some(LoadState::Loaded) => {}
            Some(LoadState::Failed(_)) => {
                status.fallback("table mask shader failed to load");
                return;
            }
            _ => return,
        }
    }
    let Some(view_buffer) = uniforms.uniforms.buffer() else {
        pipeline.bindings = None;
        return;
    };
    if surfaces.0.len() != SURFACES {
        return;
    }
    for (id, _) in &surfaces.0 {
        if let Some(mesh) = assets.meshes.get(*id) {
            pipeline.specialize(mesh, &assets.cache);
        }
    }
    for id in pipeline.variants.values() {
        if let CachedPipelineState::Err(
            ShaderCacheError::ProcessShaderError(_) | ShaderCacheError::CreateShaderModule(_),
        ) = assets.cache.get_render_pipeline_state(*id)
        {
            status.fallback("table mask shader failed to compile");
            return;
        }
    }
    let models = std::array::from_fn(|i| surfaces.0[i].1);
    if pipeline.models.buffer().is_none() || pipeline.models.get() != &models {
        pipeline.models.set(models);
        pipeline.models.write_buffer(&device, &queue);
    }
    if pipeline
        .bindings
        .as_ref()
        .is_none_or(|(id, _)| *id != view_buffer.id())
    {
        let bindings = device.create_bind_group(
            "table mask",
            &assets.cache.get_bind_group_layout(&pipeline.layout),
            &BindGroupEntries::sequential((&uniforms.uniforms, &pipeline.models)),
        );
        pipeline.bindings = Some((view_buffer.id(), bindings));
    }
}

type MaskView = (
    &'static ExtractedCamera,
    &'static ViewDepthStencilTexture,
    &'static ViewUniformOffset,
    &'static mut Coverage,
);

fn draw(
    view: ViewQuery<MaskView, With<HybridCamera>>,
    surfaces: Res<Surfaces>,
    assets: MaskAssets,
    allocator: Res<MeshAllocator>,
    pipeline: Res<MaskPipeline>,
    mut textures: ResMut<TextureCache>,
    mut ctx: RenderContext,
) {
    let (camera, depth, offset, mut coverage) = view.into_inner();
    if !camera.hdr || depth.texture().sample_count() != SAMPLES || surfaces.0.len() != SURFACES {
        return;
    }
    let Some((_, bindings)) = &pipeline.bindings else {
        return;
    };
    let desc = TextureDescriptor {
        label: Some("table mask samples"),
        size: depth.texture().size(),
        mip_level_count: 1,
        sample_count: SAMPLES,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    };
    let resolved = textures.get(
        ctx.render_device(),
        TextureDescriptor {
            label: Some("table mask coverage"),
            sample_count: 1,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            ..desc
        },
    );
    let samples = textures.get(ctx.render_device(), desc);
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("table mask"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &samples.default_view,
            resolve_target: Some(&resolved.default_view),
            depth_slice: None,
            ops: Operations {
                load: LoadOp::Clear(default()),
                store: StoreOp::Discard,
            },
        })],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: &depth.attachment.texture.default_view,
            depth_ops: None,
            stencil_ops: None,
        }),
        ..default()
    });
    if let Some(viewport) = &camera.viewport {
        pass.set_camera_viewport(viewport);
    }
    pass.set_bind_group(0, bindings, &[offset.offset]);
    for (i, (id, _)) in surfaces.0.iter().enumerate() {
        let (Some(mesh), Some(vertices)) =
            (assets.meshes.get(*id), allocator.mesh_vertex_slice(id))
        else {
            return;
        };
        // SurfaceMesh::finish emits uncompressed, non-indexed triangle lists.
        if mesh.indexed() || mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return;
        }
        let Some(variant) = pipeline
            .variants
            .get(&mesh.layout)
            .and_then(|id| assets.cache.get_render_pipeline(*id))
        else {
            return;
        };
        pass.set_render_pipeline(variant);
        pass.set_vertex_buffer(0, vertices.buffer.slice(..));
        let instance = i as u32;
        pass.draw(vertices.range, instance..instance + 1);
    }
    drop(pass);
    coverage.0 = Some(resolved.default_view);
}

use std::f32::consts::TAU;

use bevy::{
    asset::RenderAssetUsages, light::NotShadowCaster, mesh::Indices, prelude::*,
    render::render_resource::PrimitiveTopology,
};

/// A small occlusion penumbra at the six fixed cabinet feet. Dynamic shadows
/// on the playing surface are evaluated directly in the cloth shader.
#[derive(Resource)]
pub struct ContactPatches {
    disc: Handle<Mesh>,
    ink: Handle<StandardMaterial>,
}

impl ContactPatches {
    pub fn new(meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) -> Self {
        const SEGMENTS: u32 = 40;
        const TINT: [f32; 3] = [0.006, 0.005, 0.004];
        let mut positions = vec![[0.0, 0.0, 0.0]];
        let mut colors = vec![[TINT[0], TINT[1], TINT[2], 0.94]];
        let mut indices = Vec::new();
        for (i, (radius, opacity)) in [
            (0.16, 0.84),
            (0.32, 0.70),
            (0.50, 0.46),
            (0.70, 0.19),
            (0.88, 0.038),
            (1.0, 0.0),
        ]
        .into_iter()
        .enumerate()
        {
            for segment in 0..SEGMENTS {
                let angle = TAU * segment as f32 / SEGMENTS as f32;
                positions.push([radius * angle.cos(), 0.0, radius * angle.sin()]);
                colors.push([TINT[0], TINT[1], TINT[2], opacity]);
                let a = 1 + i as u32 * SEGMENTS + segment;
                let b = 1 + i as u32 * SEGMENTS + (segment + 1) % SEGMENTS;
                if i == 0 {
                    indices.extend([0, b, a]);
                } else {
                    indices.extend([a - SEGMENTS, b, a, a - SEGMENTS, b - SEGMENTS, b]);
                }
            }
        }
        let disc = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_NORMAL,
            vec![[0.0, 1.0, 0.0]; positions.len()],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices));
        Self {
            disc: meshes.add(disc),
            ink: materials.add(StandardMaterial {
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                ..default()
            }),
        }
    }

    pub fn patch(&self) -> impl Bundle {
        (
            Mesh3d(self.disc.clone()),
            MeshMaterial3d(self.ink.clone()),
            NotShadowCaster,
        )
    }
}

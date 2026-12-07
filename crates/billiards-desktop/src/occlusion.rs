use std::f32::consts::TAU;

use bevy::{
    asset::RenderAssetUsages, light::NotShadowCaster, mesh::Indices, prelude::*,
    render::render_resource::PrimitiveTopology,
};
use billiards_domain::Point;
use billiards_game::Session;
use billiards_sim::SimState;

/// Near-field occlusion of the overhead strips, which do not support shadow
/// maps. Only the tiny region where a ball or a levelling foot meets its
/// receiver needs this extra attenuation; the spotlight, screen-space contact
/// shadows, and GTAO handle broader shading.
#[derive(Resource)]
pub struct ContactPatches {
    disc: Handle<Mesh>,
    ink: Handle<StandardMaterial>,
}

impl ContactPatches {
    pub fn new(meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) -> Self {
        const SEGMENTS: u32 = 40;
        // Deep emerald-tinted near-field contact shadow to blend cleanly with
        // real GTAO and screen-space contact shadows without looking inked-on.
        const TINT: [f32; 3] = [0.004, 0.026, 0.015];
        let mut positions = vec![[0.0, 0.0, 0.0]];
        let mut colors = vec![[TINT[0], TINT[1], TINT[2], 0.58]];
        let mut indices = Vec::new();
        for (i, (radius, opacity)) in [
            (0.18, 0.54),
            (0.36, 0.40),
            (0.55, 0.22),
            (0.74, 0.085),
            (0.89, 0.020),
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

#[derive(Component)]
pub struct BallShade(pub String);

#[derive(Resource)]
pub struct PocketMouths(pub Vec<Point>);

pub fn update_ball_shades(
    sim: Res<SimState>,
    session: Res<Session>,
    mouths: Res<PocketMouths>,
    mut shades: Query<(&BallShade, &mut Transform, &mut Visibility)>,
) {
    let table = &session.setup().table;
    for (shade, mut transform, mut visibility) in &mut shades {
        let Some(ball) = sim.balls.get(&shade.0) else {
            continue;
        };
        let p = ball.position;
        // Let the contact patch contract at the cutout so it never spans a pocket.
        let gap = mouths
            .0
            .iter()
            .map(|&center| (center - p).length())
            .fold(f32::INFINITY, f32::min);
        let radius = (gap - table.ball_radius_m * 1.95).clamp(0.0, table.ball_radius_m * 1.85);
        *visibility = if ball.pocketed || radius < 0.001 {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        transform.translation = Vec3::new(p.x, table.height_m + 0.00024, p.z);
        transform.scale = Vec3::new(radius, 1.0, radius);
    }
}

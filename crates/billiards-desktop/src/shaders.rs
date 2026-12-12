use bevy::{
    material::OpaqueRendererMethod,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};

pub const FIXTURE_HEIGHT_M: f32 = 2.22;

pub type BaizeMaterial = ExtendedMaterial<StandardMaterial, BaizeExtension>;
pub type ResinBallMaterial = ExtendedMaterial<StandardMaterial, ResinBallExtension>;

/// Forward materials for the baize pile and polished resin.
pub struct BilliardsMaterialsPlugin;

impl Plugin for BilliardsMaterialsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            MaterialPlugin::<BaizeMaterial>::default(),
            MaterialPlugin::<ResinBallMaterial>::default(),
        ));
    }
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct BaizeParams {
    /// Tangent-space pile slope, directional diffuse contrast, sheen weight, Charlie roughness.
    pub pile: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct BaizeExtension {
    #[uniform(100)]
    pub params: BaizeParams,
}

impl BaizeExtension {
    pub fn bed() -> Self {
        Self {
            params: BaizeParams {
                pile: Vec4::new(0.28, 0.14, 0.12, 0.68),
            },
        }
    }

    pub fn cushion() -> Self {
        Self {
            params: BaizeParams {
                pile: Vec4::new(0.22, 0.10, 0.10, 0.72),
            },
        }
    }
}

impl MaterialExtension for BaizeExtension {
    fn fragment_shader() -> ShaderRef {
        "shaders/baize.wesl".into()
    }
}

/// One polished dielectric interface over either an inlay or a solid pigment.
pub fn polished_resin(
    base_color: Color,
    base_color_texture: Option<Handle<Image>>,
    polish_normal: Handle<Image>,
    polish_orm: Handle<Image>,
    room_specular: Handle<Image>,
    room_diffuse: Handle<Image>,
) -> ResinBallMaterial {
    ExtendedMaterial {
        base: StandardMaterial {
            base_color,
            base_color_texture,
            normal_map_texture: Some(polish_normal),
            metallic_roughness_texture: Some(polish_orm),
            metallic: 0.0,
            // One dielectric surface, F0 = 0.16 * 0.58² ≈ 0.054 (IOR ≈ 1.60).
            // A second clearcoat lobe would count the polished interface twice.
            reflectance: 0.58,
            // The linear ORM stores absolute roughness, including sparse polish scuffs.
            perceptual_roughness: 1.0,
            opaque_render_method: OpaqueRendererMethod::Forward,
            ..default()
        },
        extension: ResinBallExtension::new(room_specular, room_diffuse),
    }
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct ResinBallParams {
    /// Bed height and ball radius in metres, updated when the table changes.
    pub ball_metrics: Vec2,
    /// Half the playing length and width (world XZ), not the cabinet footprint.
    pub bed_half_extents: Vec2,
    /// Number (0 = cue), then padding to the next uniform array.
    pub markings: Vec4,
    /// Nearest visible balls. The W component is zero for unused slots.
    pub nearby: [Vec4; 4],
    pub pigments: [Vec4; 4],
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct ResinBallExtension {
    #[uniform(100)]
    pub params: ResinBallParams,
    #[texture(101, dimension = "cube")]
    #[sampler(102)]
    pub room_specular: Handle<Image>,
    #[texture(103, dimension = "cube")]
    pub room_diffuse: Handle<Image>,
    #[texture(104)]
    #[sampler(105)]
    pub numbers: Handle<Image>,
}

impl ResinBallExtension {
    pub fn new(room_specular: Handle<Image>, room_diffuse: Handle<Image>) -> Self {
        Self {
            params: ResinBallParams {
                ball_metrics: Vec2::new(0.798, 0.028575),
                bed_half_extents: Vec2::ZERO,
                markings: Vec4::ZERO,
                nearby: [Vec4::ZERO; 4],
                pigments: [Vec4::ZERO; 4],
            },
            room_specular,
            room_diffuse,
            numbers: default(),
        }
    }
}

impl MaterialExtension for ResinBallExtension {
    fn fragment_shader() -> ShaderRef {
        "shaders/resin_ball.wesl".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resin_uses_one_dielectric_interface_and_absolute_roughness() {
        for color in [Color::WHITE, Color::srgb_u8(255, 195, 4)] {
            let material = polished_resin(
                color,
                None,
                Handle::default(),
                Handle::default(),
                Handle::default(),
                Handle::default(),
            );
            assert_eq!(material.base.base_color, color);
            assert_eq!(material.base.metallic, 0.0);
            assert_eq!(material.base.clearcoat, 0.0);
            assert_eq!(material.base.specular_transmission, 0.0);
            assert_eq!(material.base.perceptual_roughness, 1.0);
            assert!(material.base.normal_map_texture.is_some());
            assert!(material.base.metallic_roughness_texture.is_some());
            let f0 = 0.16 * material.base.reflectance.powi(2);
            let ior = (1.0 + f0.sqrt()) / (1.0 - f0.sqrt());
            assert!((1.59..1.62).contains(&ior));
        }
    }
}

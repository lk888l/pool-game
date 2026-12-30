mod rect_light;

use crate::table_light::TableLight;
use bevy::{
    material::OpaqueRendererMethod,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    render::storage::ShaderBuffer,
    shader::ShaderRef,
};

pub type NetMaterial = ExtendedMaterial<StandardMaterial, NetExtension>;
pub type BaizeMaterial = ExtendedMaterial<StandardMaterial, BaizeExtension>;
pub type CueMaterial = ExtendedMaterial<StandardMaterial, CueFinish>;
pub type ResinBallMaterial = ExtendedMaterial<StandardMaterial, ResinBallExtension>;

/// Forward materials for the playing equipment.
pub struct BilliardsMaterialsPlugin;

impl Plugin for BilliardsMaterialsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            MaterialPlugin::<NetMaterial>::default(),
            MaterialPlugin::<BaizeMaterial>::default(),
            MaterialPlugin::<CueMaterial>::default(),
            MaterialPlugin::<ResinBallMaterial>::default(),
        ))
        .add_systems(
            PreUpdate,
            rect_light::prepare.run_if(resource_exists::<crate::hud::warmup::Warmup>),
        );
    }
}

/// Satin finish applied after sampling the standard material's roughness map.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct CueFinish {
    #[uniform(100)]
    pub roughness_floor: f32,
    #[uniform(100)]
    pub grazing_reflection: f32,
}

impl MaterialExtension for CueFinish {
    fn fragment_shader() -> ShaderRef {
        "shaders/cue_finish.wesl".into()
    }
}

/// The weave and its normals stay in the original mesh. Only a small
/// list of balls touching this pocket changes during a drop or replay.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct NetExtension {
    #[storage(100, read_only)]
    pub contacts: Handle<ShaderBuffer>,
}

impl MaterialExtension for NetExtension {
    fn vertex_shader() -> ShaderRef {
        "shaders/pocket_net.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        Self::vertex_shader()
    }
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct BaizeParams {
    /// Tangent-space pile slope, directional diffuse contrast, sheen weight, Charlie roughness.
    pub pile: Vec4,
    /// Bundle dimensions along and across the pile, in the mesh's metre UVs.
    pub tuft_size_m: Vec2,
    /// Lateral bend in bundle widths.
    pub tuft_bend: f32,
    pub tuft_strength: f32,
    /// Local slope, diffuse contrast, grazing response of bundles and of individual tips.
    pub tuft_response: Vec4,
}

impl BaizeParams {
    fn new(pile: Vec4, tuft_strength: f32) -> Self {
        Self {
            pile,
            tuft_size_m: Vec2::new(0.006, 0.0012),
            tuft_bend: 0.85,
            tuft_strength,
            tuft_response: Vec4::new(0.085, 0.05, 0.20, 0.25),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct BaizeExtension {
    #[uniform(100)]
    pub params: BaizeParams,
    #[texture(103, dimension = "cube")]
    #[sampler(102)]
    pub room_diffuse: Handle<Image>,
    #[texture(104)]
    #[sampler(105)]
    pub orm: Handle<Image>,
    #[storage(106, read_only)]
    pub scene: Handle<ShaderBuffer>,
    #[texture(108)]
    pub bounce: Handle<Image>,
}

impl BaizeExtension {
    pub fn bed(scene: &TableLight, orm: Handle<Image>) -> Self {
        Self {
            scene: scene.snapshot.clone(),
            room_diffuse: scene.room.clone(),
            bounce: scene.maps.bounce.clone(),
            orm,
            params: BaizeParams::new(Vec4::new(0.28, 0.14, 0.12, 0.68), 1.0),
        }
    }

    pub fn cushion(scene: &TableLight, orm: Handle<Image>) -> Self {
        Self {
            params: BaizeParams::new(Vec4::new(0.22, 0.10, 0.10, 0.72), 0.7),
            ..Self::bed(scene, orm)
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
    /// Number (0 = cue), followed by alignment padding.
    pub markings: Vec4,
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
    #[storage(106, read_only)]
    pub scene: Handle<ShaderBuffer>,
    #[texture(107)]
    pub incident: Handle<Image>,
    #[texture(108)]
    pub bounce: Handle<Image>,
    #[texture(109)]
    pub irradiance: Handle<Image>,
    #[storage(110, read_only)]
    pub rails: Handle<ShaderBuffer>,
}

impl ResinBallExtension {
    pub fn set_light_maps(&mut self, maps: &crate::transport::LightMaps) {
        self.incident = maps.incident.clone();
        self.bounce = maps.bounce.clone();
        self.irradiance = maps.irradiance.clone();
    }

    pub fn new(room_specular: Handle<Image>, room_diffuse: Handle<Image>) -> Self {
        Self {
            params: ResinBallParams {
                markings: Vec4::ZERO,
            },
            room_specular,
            room_diffuse,
            numbers: default(),
            scene: default(),
            incident: default(),
            bounce: default(),
            irradiance: default(),
            rails: default(),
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

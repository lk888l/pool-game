//! Cabinet-specific materials for the procedural top. Only the active table
//! needs textures. The lip and skirt share a handle to avoid a visible seam.
use bevy::{math::Affine2, prelude::*};

use super::texture;
use crate::tables::Finish;

pub struct Trim {
    pub finish: Finish,
    pub rail: Handle<StandardMaterial>,
    pub hide: Handle<StandardMaterial>,
}

impl Trim {
    pub fn new(
        finish: Finish,
        server: &AssetServer,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let mut rail = StandardMaterial {
            normal_map_texture: Some(texture(server, "materials/timber-normal.ktx2", false)),
            uv_transform: Affine2::from_scale(Vec2::new(1.0 / 0.78, 1.0 / 0.18)),
            ..default()
        };
        let hide_orm = texture(server, "materials/pocket-hide-orm.ktx2", false);
        let mut hide = StandardMaterial {
            normal_map_texture: Some(texture(server, "materials/pocket-hide-normal.ktx2", false)),
            metallic_roughness_texture: Some(hide_orm.clone()),
            occlusion_texture: Some(hide_orm),
            perceptual_roughness: 1.0,
            clearcoat_perceptual_roughness: 0.36,
            uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.078)),
            ..default()
        };
        match finish {
            Finish::Kx11 => {
                rail.base_color = Color::srgb_u8(26, 28, 36);
                rail.perceptual_roughness = 0.31;
                rail.reflectance = 0.35;
                rail.clearcoat = 0.17;
                rail.clearcoat_perceptual_roughness = 0.21;
                hide.base_color = Color::srgb_u8(242, 225, 206);
                hide.reflectance = 0.30;
                hide.clearcoat = 0.06;
            }
            Finish::Q8 => {
                let orm = texture(server, "materials/timber-orm.ktx2", false);
                rail.base_color_texture =
                    Some(texture(server, "materials/timber-color.ktx2", true));
                rail.metallic_roughness_texture = Some(orm.clone());
                rail.occlusion_texture = Some(orm);
                rail.perceptual_roughness = 1.0;
                rail.reflectance = 0.42;
                rail.clearcoat = 0.44;
                rail.clearcoat_perceptual_roughness = 0.19;
                hide.base_color = Color::linear_rgb(2.10, 2.12, 2.16);
                hide.base_color_texture =
                    Some(texture(server, "materials/pocket-hide-color.ktx2", true));
                hide.reflectance = 0.32;
                hide.clearcoat = 0.08;
            }
        }
        Self {
            finish,
            rail: materials.add(rail),
            hide: materials.add(hide),
        }
    }
}

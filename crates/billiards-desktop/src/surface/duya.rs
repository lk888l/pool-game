//! Materials for the fixed Duya trim. The GLB includes its own wood, leather
//! and indirect lighting, while the moving nets and cloth remain procedural.
use bevy::{
    gltf::GltfMaterialName, pbr::Lightmap, prelude::*, render::render_resource::TextureFormat,
};

pub fn finish_duya(
    mut commands: Commands,
    added: Query<
        (Entity, &GltfMaterialName, &MeshMaterial3d<StandardMaterial>),
        Added<GltfMaterialName>,
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    for (entity, name, handle) in &added {
        let Some((part, _)) = name
            .0
            .strip_prefix("DY | ")
            .and_then(|s| s.split_once(" | "))
        else {
            continue;
        };
        let Some(mut mat) = materials.get_mut(&handle.0) else {
            continue;
        };
        // Only the six oak caps share the non-indexed mesh used for GT7 grading.
        if part == "18" {
            commands.entity(entity).insert(crate::gt7::TableColorGrade);
        }
        match part {
            "01" => {
                mat.clearcoat = 0.61;
                mat.clearcoat_perceptual_roughness = 0.15;
            }
            // Give the raised lettering the reflected light of its backing.
            "13" => mat.emissive = LinearRgba::rgb(0.09, 0.085, 0.08),
            "16" | "18" => {
                mat.clearcoat = 0.19;
                mat.clearcoat_perceptual_roughness = 0.21;
            }
            _ => {}
        }
        // UV1 carries RGB irradiance. The red channel doubles as occlusion.
        if let Some(image) = mat.occlusion_texture.clone() {
            mat.lightmap_exposure = if part == "01" { 235. } else { 325. };
            commands.entity(entity).insert(Lightmap {
                image,
                uv_rect: Rect::from_corners(Vec2::ZERO, Vec2::ONE),
                bicubic_sampling: true,
            });
        }
        for handle in [
            &mat.base_color_texture,
            &mat.normal_map_texture,
            &mat.metallic_roughness_texture,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(mut image) = images.get_mut(handle) {
                generate_mips(&mut image);
            }
        }
    }
}

// The GLB embeds single-level, tightly tiled PNGs. Build each shared texture's
// mip chain once, including the long rectangular grain on the oak rails.
fn generate_mips(image: &mut Image) {
    let size = image.texture_descriptor.size;
    let (mut w, mut h) = (size.width as usize, size.height as usize);
    if image.texture_descriptor.mip_level_count != 1
        || size.depth_or_array_layers != 1
        || !matches!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
        )
        || !w.is_power_of_two()
        || !h.is_power_of_two()
    {
        return;
    }
    let Some(data) = image.data.as_mut().filter(|d| d.len() == w * h * 4) else {
        return;
    };
    data.reserve(data.len() / 2);
    // The colour maps here are low-contrast dark grain. The normal and
    // packed roughness/metalness maps use linear channel values.
    while w > 1 || h > 1 {
        let base = data.len() - w * h * 4;
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let dx = usize::from(w > 1) * 4;
        let dy = usize::from(h > 1) * 4 * w;
        for y in 0..nh {
            for x in 0..nw {
                let start = base + 8 * (x + w * y);
                for i in start..start + 4 {
                    let sum = [i, i + dx, i + dy, i + dx + dy]
                        .map(|j| u16::from(data[j]))
                        .into_iter()
                        .sum::<u16>();
                    data.push(((sum + 2) / 4) as u8);
                }
            }
        }
        w = nw;
        h = nh;
        image.texture_descriptor.mip_level_count += 1;
    }
    image.sampler = super::tiled_sampler(8);
}

#[cfg(test)]
#[test]
fn duya_rectangular_mips_are_complete_and_idempotent() {
    use bevy::render::render_resource::{Extent3d, TextureDimension};
    for (width, height) in [(4, 2), (2, 4)] {
        let mut image = Image::new_fill(
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[43, 128, 247, 255],
            TextureFormat::Rgba8Unorm,
            default(),
        );
        generate_mips(&mut image);
        generate_mips(&mut image);
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
        assert_eq!(image.data.unwrap(), [43, 128, 247, 255].repeat(8 + 2 + 1));
    }
}

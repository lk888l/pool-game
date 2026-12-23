//! Complete cues, in metres, with +Y pointing at the chalked face.
//! Each crown is placed tangent to the selected point without moving the aim line.
use crate::{settings::CueKind, surface::Palette};
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    mesh::VertexAttributeValues,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

/// Each entry describes the very same lathed section used for the mesh.
/// Store the axial interval, both radii, mean linear tint and metallic weight.
#[derive(Component)]
pub struct CueSections {
    pub tip: f32,
    pub pieces: Vec<[[f32; 4]; 2]>,
}

/// The lathe's local +X is the top of the shaft. Intersect the taper with
/// slightly inclined growth layers. On the crown, each layer first appears
/// as a narrow point, then opens out down both sides towards the butt.
fn ash_color(u: f32, from_tip_mm: f32) -> [u8; 4] {
    let z = from_tip_mm;
    let theta = std::f32::consts::TAU * u + 0.025 * (z * 0.027).sin() + 0.045;
    let (s, c) = theta.sin_cos();
    let r = 4.83 + 0.00696 * z;
    let drift = 0.13 * (z * 0.031).sin() + 0.07 * (z * 0.054 + 1.7).sin();
    let fibre = r * s + 0.05 * (z * 0.041 + s).sin();
    let ring = r * (c - 0.23 * s.abs()) + 0.0175 * z + drift;
    let phase = (ring / 2.51 + 0.083 * (ring * 0.92).sin() + 0.28).rem_euclid(1.);
    let pores = 0.5 + 0.26 * (fibre * 29. + z * 0.59).sin() + 0.24 * (fibre * 13. - z * 0.8).cos();
    let early = (1. - (phase - 0.135).abs() / 0.078).clamp(0., 1.);
    let late = (1. - (phase - 0.22).abs() / 0.21).clamp(0., 1.);
    let grain = 6. * (fibre * 5.4).sin() + 4. * (fibre * 15.7).cos() + 4. * (pores - 0.5);
    let dark = early * (79. + 29. * pores) + 36. * late + grain;
    // Four hand-spliced points with a fine maple veneer below the ash.
    let edge = z - (735. + 176. * (2. * theta).sin().abs());
    let rgb = if edge > 11. {
        Vec3::new(29., 22., 18.) + grain * 0.27
    } else if edge > 3.5 {
        Vec3::new(133., 59., 31.) - grain
    } else if edge > 0. {
        Vec3::new(236., 195., 127.)
    } else {
        Vec3::new(223., 187., 133.) - Vec3::new(0.95, 1., 0.85) * dark
    };
    [rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]
}

fn ash_grain() -> Image {
    let (mut w, mut h) = (256usize, 4096usize);
    let mut pixels = Vec::with_capacity(w * h * 6);
    for y in 0..h {
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let z = (1. - (y as f32 + 0.5) / h as f32) * 917.;
            pixels.extend(ash_color(u, z));
        }
    }
    let mut image = Image::new_uninit(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    // Include all mips so the end grain does not flicker when zooming out.
    while w > 1 || h > 1 {
        let start = pixels.len() - w * h * 4;
        for y in 0..(h / 2).max(1) {
            for x in 0..(w / 2).max(1) {
                let base = start + 8 * (y * w + x);
                let dx = if w > 1 { 4 } else { 0 };
                let dy = if h > 1 { 4 * w } else { 0 };
                for i in base..base + 4 {
                    let sum = [i, i + dx, i + dy, i + dx + dy]
                        .map(|j| pixels[j] as u16)
                        .iter()
                        .sum::<u16>();
                    pixels.push(((sum + 2) / 4) as u8);
                }
            }
        }
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        image.texture_descriptor.mip_level_count += 1;
    }
    image.data = Some(pixels);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        anisotropy_clamp: 16,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

pub fn spawn(
    commands: &mut Commands,
    parent: Entity,
    palette: &Palette,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    let ebony = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(26, 19, 16),
        perceptual_roughness: 0.25,
        clearcoat: 0.55,
        clearcoat_perceptual_roughness: 0.13,
        ..default()
    });
    let copper = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(225, 117, 60),
        metallic: 0.86,
        perceptual_roughness: 0.29,
        ..default()
    });
    let ash = materials.add(StandardMaterial {
        base_color_texture: Some(images.add(ash_grain())),
        // The shaft ORM already contains the burnished wood roughness.
        // Keep the finish satin so specular sparkle cannot mask the points.
        perceptual_roughness: 1.0,
        clearcoat: 0.10,
        clearcoat_perceptual_roughness: 0.34,
        ..materials
            .get(&palette.maple)
            .expect("shaft material")
            .clone()
    });
    for kind in CueKind::ALL {
        let cue = commands
            .spawn((
                kind,
                ChildOf(parent),
                Transform::default(),
                Visibility::Hidden,
            ))
            .id();
        let mut position = 0.0;
        let tip = kind.tip_mm() * 0.0005;
        let mut radius = 0.0005;
        let mut pieces = Vec::new();
        const SIDES: u32 = 48;
        let mut section = |end: f32, bottom: f32, material: &Handle<StandardMaterial>| {
            let finish = materials.get(material).expect("cue finish");
            let tint = if *material == palette.graphite {
                Color::srgb_u8(41, 45, 48)
            } else if *material == ash {
                Color::srgb_u8(221, 181, 128)
            } else if *material == palette.maple {
                Color::srgb_u8(234, 202, 154)
            } else if *material == palette.walnut {
                Color::srgb_u8(82, 34, 35)
            } else if *material == palette.chalk {
                Color::srgb_u8(49, 100, 126)
            } else {
                finish.base_color
            };
            pieces.push([
                [position, end, radius, bottom],
                tint.to_linear()
                    .to_vec3()
                    .extend(finish.metallic)
                    .to_array(),
            ]);
            let mut piece = ConicalFrustum {
                radius_top: radius,
                radius_bottom: bottom,
                height: end - position,
            }
            .mesh()
            .resolution(SIDES)
            .build();
            // Longitudinal fibres span the joint between the two tapers.
            // Use a single polar projection across all six chalk rings.
            if let Some(VertexAttributeValues::Float32x2(uvs)) =
                piece.attribute_mut(Mesh::ATTRIBUTE_UV_0)
            {
                for [u, v] in uvs.iter_mut().take(2 * (SIDES as usize + 1)) {
                    if *material == palette.graphite {
                        *v = 1. - (end - *v * (end - position)) / 0.29;
                    } else if *material == palette.chalk {
                        let r = (bottom + *v * (radius - bottom)) / (2. * tip);
                        let (sin, cos) = (*u * std::f32::consts::TAU).sin_cos();
                        *u = 0.5 + r * cos;
                        *v = 0.5 - r * sin;
                    }
                }
            }
            let piece = piece.with_generated_tangents().expect("cue tangents");
            commands.spawn((
                ChildOf(cue),
                Mesh3d(meshes.add(piece)),
                MeshMaterial3d(material.clone()),
                Transform::from_xyz(0., -(position + end) * 0.5, 0.),
            ));
            position = end;
            radius = bottom;
        };
        let crown = kind.crown_radius();
        for i in 1..=6 {
            let r = tip * (i as f32 / 6.);
            section(crown - (crown * crown - r * r).sqrt(), r, &palette.chalk);
        }
        section(0.0049, tip, &palette.leather);
        match kind {
            CueKind::Chinese => {
                section(0.0057, tip, &palette.ivory);
                section(0.014, 0.00535, &ebony);
                section(0.30, 0.00655, &palette.graphite);
                section(0.84, 0.0109, &palette.graphite);
                section(0.843, 0.011, &palette.brass);
                section(1.057, 0.0126, &ebony);
                section(1.065, 0.0127, &palette.chrome);
                section(1.39, 0.0147, &ebony);
                section(1.394, 0.0147, &palette.brass);
                section(1.437, 0.0149, &ebony);
                section(1.448, 0.0143, &palette.wrap);
            }
            CueKind::Snooker => {
                section(0.013, tip + 0.00008, &palette.brass);
                section(0.93, 0.01121, &ash);
                section(1.082, 0.0123, &ebony);
                section(1.096, 0.0124, &palette.brass);
                section(1.435, 0.0146, &ebony);
                section(1.439, 0.0146, &palette.ivory);
                section(1.459, 0.0147, &ebony);
                section(1.473, 0.014, &palette.wrap);
            }
            CueKind::American => {
                section(0.024, tip, &palette.ivory);
                section(0.29, 0.0067, &palette.maple);
                section(0.745, 0.0104, &palette.maple);
                section(0.751, 0.0105, &palette.wrap);
                section(0.756, 0.0106, &palette.chrome);
                section(0.768, 0.0108, &palette.brass);
                section(0.773, 0.0109, &palette.chrome);
                section(0.779, 0.0110, &palette.wrap);
                section(1.02, 0.0128, &palette.walnut);
                section(1.32, 0.0146, &palette.wrap);
                section(1.326, 0.0147, &palette.brass);
                section(1.425, 0.0153, &palette.walnut);
                section(1.445, 0.0148, &palette.wrap);
            }
            CueKind::Break => {
                // Stiff, broad carbon shaft with a short reinforced ferrule
                // and twin copper rings visible from the address position.
                section(0.016, tip, &palette.ivory);
                section(0.019, tip, &copper);
                section(0.023, tip, &ebony);
                section(0.0245, tip, &copper);
                section(0.34, 0.00715, &palette.graphite);
                section(0.73, 0.0108, &palette.graphite);
                section(0.734, 0.01085, &copper);
                section(0.751, 0.011, &ebony);
                section(0.755, 0.01105, &copper);
                section(1.00, 0.0131, &palette.graphite);
                section(1.008, 0.0132, &copper);
                section(1.365, 0.0149, &palette.wrap);
                section(1.371, 0.015, &copper);
                section(1.451, 0.0153, &ebony);
                section(1.466, 0.0148, &palette.wrap);
            }
        }
        commands.entity(cue).insert(CueSections { tip, pieces });
    }
}

pub fn select(
    settings: Res<crate::settings::Settings>,
    controls: Res<crate::controls::Controls>,
    replay: Res<crate::replay::Replay>,
    mut cues: Query<(&CueKind, &mut Visibility)>,
) {
    let selected = if let Some((clip, _)) = replay.active() {
        clip.impact.cue
    } else if controls.finish.is_some()
        && let Some((impact, _)) = replay.latest()
    {
        impact.cue
    } else {
        settings.cue()
    };
    for (kind, mut visible) in &mut cues {
        visible.set_if_neq(if selected == *kind {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ash_rings_close_on_the_crown_and_meet_the_seam() {
        let crests = |u| {
            let dark = |mm| ash_color(u, mm as f32)[0] < 160;
            (1..710)
                .filter(|&mm| dark(mm) && !dark(mm - 1))
                .collect::<Vec<_>>()
        };
        let crown = crests(0.);
        assert!((6..=9).contains(&crown.len()), "{crown:?}");
        for z in 1..700 {
            assert!(ash_color(0., z as f32)[0].abs_diff(ash_color(1., z as f32)[0]) <= 1);
        }
        for u in [0.05, -0.05] {
            let side = crests(u);
            for apex in crown.iter().filter(|&&mm| mm < 630) {
                assert!(
                    side.iter().any(|mm| (3..68).contains(&(mm - apex))),
                    "tip {apex}, side {u} {side:?}"
                );
            }
        }
    }
}

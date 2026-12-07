use std::f32::consts::FRAC_PI_2;

use bevy::{
    anti_alias::{
        contrast_adaptive_sharpening::ContrastAdaptiveSharpening, taa::TemporalAntiAliasing,
    },
    camera::Exposure,
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    light::{PointLightShadowMap, ShadowFilteringMethod},
    math::Affine2,
    mesh::VertexAttributeValues,
    pbr::{
        ContactShadows, DefaultOpaqueRendererMethod, ParallaxMappingMethod,
        ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel,
        ScreenSpaceReflections,
    },
    post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter},
    prelude::*,
    render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection},
};

use crate::{controls::Controls, shaders::FIXTURE_HEIGHT_M, surface};

const ROOM_X: f32 = 9.2;
const ROOM_Z: f32 = 7.6;

#[derive(Component)]
pub struct Fixture;

pub fn spawn(
    mut commands: Commands,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // Use deferred rendering for opaque surfaces so GTAO, SSR, and Contact Shadows
    // operate cleanly across the table cloth, phenolic balls, rails, and cabinet.
    commands.insert_resource(DefaultOpaqueRendererMethod::deferred());
    commands.insert_resource(PointLightShadowMap { size: 2048 });
    commands.insert_resource(ClearColor(Color::srgb_u8(14, 18, 19)));
    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb_u8(200, 214, 214),
        brightness: 5.8,
        ..default()
    });
    commands.spawn((
        Fixture,
        WorldAssetRoot(
            server.load(GltfAssetLabel::Scene(0).from_asset("models/training-luminaire.glb")),
        ),
        Transform::from_xyz(0.0, FIXTURE_HEIGHT_M, 0.0),
    ));
    // Width is local X; RectLight emits toward local -Z. Each source lines up
    // with a diffuser in the fixture model.
    for z in [-0.17, 0.17] {
        commands.spawn((
            RectLight {
                color: Color::srgb_u8(255, 248, 236),
                intensity: 5400.0,
                width: 1.92,
                height: 0.085,
                range: 7.4,
            },
            Transform::from_xyz(0.0, FIXTURE_HEIGHT_M - 0.005, z)
                .with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
        ));
    }
    commands.spawn((
        SpotLight {
            color: Color::srgb_u8(255, 246, 228),
            intensity: 20_000.0,
            range: 5.8,
            radius: 0.14,
            inner_angle: 0.66,
            outer_angle: 1.06,
            shadow_maps_enabled: true,
            soft_shadows_enabled: true,
            contact_shadows_enabled: true,
            shadow_depth_bias: 0.0012,
            shadow_normal_bias: 0.45,
            ..default()
        },
        Transform::from_xyz(0.52, FIXTURE_HEIGHT_M - 0.025, -0.39)
            .looking_at(Vec3::Y * 0.64, Vec3::Z),
    ));

    // Punchy AgX filmic grade: uniform across luminance sections (avoiding
    // section-transition discontinuity in linear space) with gentle gamma
    // depth (pow > 1 preserves blacks smoothly without crushing dark rooms).
    let color_grading = ColorGrading::with_identical_sections(
        ColorGradingGlobal {
            post_saturation: 1.06,
            ..default()
        },
        ColorGradingSection {
            saturation: 1.03,
            contrast: 1.0,
            gamma: 0.96,
            gain: 1.02,
            lift: 0.0,
        },
    );

    let lighting_effects = (
        ScreenSpaceAmbientOcclusion {
            // 4 spp temporally accumulated by TAA: smooth crevice depth at half the GPU cost.
            quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Low,
            radius: 0.30,
            constant_object_thickness: 0.12,
        },
        ScreenSpaceReflections {
            // Mirror-polished phenolic balls (~0.03) and polished metallic accents only;
            // rougher brushed metals and wood smoothly sample the 512px HDR studio cubemap.
            min_perceptual_roughness: 0.0..0.0,
            max_perceptual_roughness: 0.14..0.24,
            edge_fadeout: 0.0..0.06,
            thickness: 0.07,
            linear_steps: 14,
            linear_march_exponent: 1.9,
            bisection_steps: 2,
            use_secant: true,
        },
        ContactShadows {
            linear_steps: 6,
            thickness: 0.035,
            length: 0.11,
        },
        ShadowFilteringMethod::Temporal,
    );

    let post_process = (
        Msaa::Off,
        TemporalAntiAliasing::default(),
        ContrastAdaptiveSharpening {
            enabled: true,
            sharpening_strength: 0.35,
            denoise: true,
        },
        Bloom {
            intensity: 0.065,
            low_frequency_boost: 0.35,
            low_frequency_boost_curvature: 0.75,
            high_pass_frequency: 0.85,
            prefilter: BloomPrefilter {
                threshold: 1.25,
                threshold_softness: 0.35,
            },
            composite_mode: BloomCompositeMode::EnergyConserving,
            ..default()
        },
        Tonemapping::AgX,
        color_grading,
        DebandDither::Enabled,
    );

    commands.spawn((
        Camera3d::default(),
        Exposure { ev100: 8.42 },
        EnvironmentMapLight {
            diffuse_map: server.load("studio/training-room-diffuse.ktx2"),
            specular_map: server.load("studio/training-room-specular.ktx2"),
            intensity: 155.0,
            ..default()
        },
        Projection::Perspective(PerspectiveProjection {
            fov: 48_f32.to_radians(),
            near: 0.035,
            far: 20.0,
            ..default()
        }),
        Transform::from_xyz(-2.4, 1.7, 0.0).looking_at(Vec3::Y * 0.8, Vec3::Y),
        lighting_effects,
        post_process,
    ));
    room(&mut commands, &server, &mut meshes, &mut materials);
}

pub fn fixture_visibility(
    controls: Res<Controls>,
    camera: Single<&Transform, With<Camera3d>>,
    fixture: Single<&mut Visibility, With<Fixture>>,
) {
    // Overhead observation can put the lens above the hanging lamp. The lights
    // are siblings, so the same illumination is retained in both views.
    let visibility = if controls.overview || camera.translation.y > FIXTURE_HEIGHT_M - 0.10 {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    let mut current = fixture.into_inner();
    if *current != visibility {
        *current = visibility;
    }
}

fn with_tangents(mut mesh: Mesh) -> Mesh {
    let _ = mesh.generate_tangents();
    mesh
}

/// Builds a cuboid of exact world `size` with isotropic world-scale UVs so
/// architectural plaster, oak grain, and woven upholstery tile cleanly without
/// stretching across walls or slats, and generates tangents for normal maps.
fn box_mesh(size: Vec3, tile_m: f32, vertical_grain: bool) -> Mesh {
    let mut mesh = Cuboid::from_size(size).mesh().build();
    let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
        _ => return with_tangents(mesh),
    };
    let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
        _ => return with_tangents(mesh),
    };
    let inv = 1.0 / tile_m;
    let uvs: Vec<[f32; 2]> = positions
        .iter()
        .zip(&normals)
        .map(|(p, n)| {
            let (u, v) = if n[1].abs() > 0.5 {
                if size.x >= size.z {
                    (p[0], p[2])
                } else {
                    (p[2], p[0])
                }
            } else if n[0].abs() > 0.5 {
                if vertical_grain {
                    (p[1], p[2])
                } else {
                    (p[2], p[1])
                }
            } else if vertical_grain {
                (p[1], p[0])
            } else {
                (p[0], p[1])
            };
            [u * inv, v * inv]
        })
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    with_tangents(mesh)
}

fn room(
    commands: &mut Commands,
    server: &AssetServer,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let carpet_orm = surface::texture(server, "materials/carpet-orm.ktx2", false);
    let carpet = materials.add(StandardMaterial {
        base_color_texture: Some(surface::texture(server, "materials/carpet.ktx2", true)),
        normal_map_texture: Some(surface::texture(
            server,
            "materials/carpet-normal.ktx2",
            false,
        )),
        metallic_roughness_texture: Some(carpet_orm.clone()),
        occlusion_texture: Some(carpet_orm),
        depth_map: Some(surface::texture(
            server,
            "materials/carpet-depth.ktx2",
            false,
        )),
        parallax_depth_scale: 0.0032,
        parallax_mapping_method: ParallaxMappingMethod::Occlusion,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.26,
        uv_transform: Affine2::from_scale(Vec2::new(ROOM_X, ROOM_Z) / 0.5),
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(with_tangents(
            Plane3d::default().mesh().size(ROOM_X, ROOM_Z).build(),
        ))),
        MeshMaterial3d(carpet),
    ));

    let plaster_orm = surface::texture(server, "materials/plaster-orm.ktx2", false);
    let plaster = materials.add(StandardMaterial {
        base_color_texture: Some(surface::texture(
            server,
            "materials/plaster-color.ktx2",
            true,
        )),
        normal_map_texture: Some(surface::texture(
            server,
            "materials/plaster-normal.ktx2",
            false,
        )),
        metallic_roughness_texture: Some(plaster_orm.clone()),
        occlusion_texture: Some(plaster_orm),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.30,
        ..default()
    });

    let oak_color = surface::texture(server, "materials/oak-color.ktx2", true);
    let oak_normal = surface::texture(server, "materials/oak-normal.ktx2", false);
    let oak_orm = surface::texture(server, "materials/oak-orm.ktx2", false);
    let oak = materials.add(StandardMaterial {
        base_color: Color::srgb(0.96, 0.93, 0.89),
        base_color_texture: Some(oak_color.clone()),
        normal_map_texture: Some(oak_normal.clone()),
        metallic_roughness_texture: Some(oak_orm.clone()),
        occlusion_texture: Some(oak_orm.clone()),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        clearcoat: 0.28,
        clearcoat_perceptual_roughness: 0.26,
        ..default()
    });
    let dark_oak = materials.add(StandardMaterial {
        base_color: Color::srgb(0.66, 0.60, 0.56),
        base_color_texture: Some(oak_color),
        normal_map_texture: Some(oak_normal),
        metallic_roughness_texture: Some(oak_orm.clone()),
        occlusion_texture: Some(oak_orm),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        clearcoat: 0.24,
        clearcoat_perceptual_roughness: 0.28,
        ..default()
    });

    let shadow_gap = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(20, 24, 24),
        perceptual_roughness: 0.90,
        reflectance: 0.20,
        ..default()
    });

    let upholstery_orm = surface::texture(server, "materials/upholstery-orm.ktx2", false);
    let upholstery = materials.add(StandardMaterial {
        base_color_texture: Some(surface::texture(
            server,
            "materials/upholstery-color.ktx2",
            true,
        )),
        normal_map_texture: Some(surface::texture(
            server,
            "materials/upholstery-normal.ktx2",
            false,
        )),
        metallic_roughness_texture: Some(upholstery_orm.clone()),
        occlusion_texture: Some(upholstery_orm),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.34,
        ..default()
    });

    let maple_orm = surface::texture(server, "materials/maple-orm.ktx2", false);
    let maple = materials.add(StandardMaterial {
        base_color_texture: Some(surface::texture(server, "materials/maple-color.ktx2", true)),
        normal_map_texture: Some(surface::texture(
            server,
            "materials/maple-normal.ktx2",
            false,
        )),
        metallic_roughness_texture: Some(maple_orm.clone()),
        occlusion_texture: Some(maple_orm),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        clearcoat: 0.42,
        clearcoat_perceptual_roughness: 0.20,
        ..default()
    });

    let unit_cube = meshes.add(Cuboid::default());
    // Continuous plaster, an oak dado and a recessed shadow gap around the room.
    for (along_x, half_span, wall_offset) in [
        (true, ROOM_X * 0.5, ROOM_Z * 0.5),
        (false, ROOM_Z * 0.5, ROOM_X * 0.5),
    ] {
        let wall_size = |height: f32, depth: f32| {
            if along_x {
                Vec3::new(half_span * 2.0, height, depth)
            } else {
                Vec3::new(depth, height, half_span * 2.0)
            }
        };
        let plaster_mesh = meshes.add(box_mesh(wall_size(4.15, 0.10), 1.35, false));
        let dado_mesh = meshes.add(box_mesh(wall_size(0.76, 0.07), 0.65, false));
        let trim_mesh = meshes.add(box_mesh(wall_size(0.010, 0.024), 0.65, false));

        for sign in [-1.0, 1.0] {
            let mut place = |bottom: f32,
                             top: f32,
                             inset: f32,
                             mesh: &Handle<Mesh>,
                             scale: Option<Vec3>,
                             material: &Handle<StandardMaterial>| {
                let y = (bottom + top) * 0.5;
                let offset = sign * (wall_offset - inset);
                let p = if along_x {
                    Vec3::new(0.0, y, offset)
                } else {
                    Vec3::new(offset, y, 0.0)
                };
                let mut transform = Transform::from_translation(p);
                if let Some(s) = scale {
                    transform = transform.with_scale(s);
                }
                commands.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    transform,
                ));
            };
            place(0.0, 4.15, 0.0, &plaster_mesh, None, &plaster);
            place(0.0, 0.76, 0.062, &dado_mesh, None, &dark_oak);
            place(
                0.0,
                0.075,
                0.088,
                &unit_cube,
                Some(wall_size(0.075, 0.055)),
                &shadow_gap,
            );
            place(
                0.758,
                0.788,
                0.073,
                &unit_cube,
                Some(wall_size(0.030, 0.055)),
                &shadow_gap,
            );
            place(0.780, 0.790, 0.099, &trim_mesh, None, &oak);
        }
    }

    // A fitted bench, fluted timber backing and a wall-mounted cue rack give the
    // far wall a recognisable scale at playing eye height.
    let wall_x = ROOM_X * 0.5;
    let slat_mesh = meshes.add(box_mesh(Vec3::new(0.035, 1.15, 0.050), 0.65, true));
    for i in 0..34 {
        commands.spawn((
            Mesh3d(slat_mesh.clone()),
            MeshMaterial3d(oak.clone()),
            Transform::from_xyz(wall_x - 0.104, 1.38, -2.95 + i as f32 * 0.073),
        ));
    }
    for z in [-2.68, -0.87] {
        commands.spawn((
            Mesh3d(unit_cube.clone()),
            MeshMaterial3d(shadow_gap.clone()),
            Transform::from_xyz(wall_x - 0.36, 0.18, z).with_scale(Vec3::new(0.38, 0.36, 0.09)),
        ));
    }
    let bench_frame = meshes.add(box_mesh(Vec3::new(0.48, 0.10, 2.20), 0.65, false));
    commands.spawn((
        Mesh3d(bench_frame),
        MeshMaterial3d(oak.clone()),
        Transform::from_xyz(wall_x - 0.37, 0.38, -1.78),
    ));
    let bench_pad = meshes.add(box_mesh(Vec3::new(0.46, 0.072, 2.17), 0.28, false));
    commands.spawn((
        Mesh3d(bench_pad),
        MeshMaterial3d(upholstery),
        Transform::from_xyz(wall_x - 0.37, 0.462, -1.78),
    ));
    let rack_rail = meshes.add(box_mesh(Vec3::new(0.11, 0.08, 0.77), 0.55, false));
    for y in [0.17, 1.21] {
        commands.spawn((
            Mesh3d(rack_rail.clone()),
            MeshMaterial3d(oak.clone()),
            Transform::from_xyz(wall_x - 0.115, y, 1.75),
        ));
    }
    let cue_butt = meshes.add(with_tangents(
        ConicalFrustum {
            radius_top: 0.012,
            radius_bottom: 0.015,
            height: 0.72 - 0.21,
        }
        .mesh()
        .build(),
    ));
    let cue_shaft = meshes.add(with_tangents(
        ConicalFrustum {
            radius_top: 0.005,
            radius_bottom: 0.012,
            height: 1.65 - 0.72,
        }
        .mesh()
        .build(),
    ));
    for i in 0..4 {
        let z = 1.52 + i as f32 * 0.145;
        for (center_y, mesh, material) in [
            ((0.21 + 0.72) * 0.5, &cue_butt, &dark_oak),
            ((0.72 + 1.65) * 0.5, &cue_shaft, &maple),
        ] {
            commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_xyz(wall_x - 0.14, center_y, z),
            ));
        }
    }

    // Three focused warm wall washers graze the fluted oak wall, cue rack, and
    // side plaster without flooding the room or adding unnecessary GPU cost.
    for (eye, target, color, intensity, range, inner_angle, outer_angle) in [
        (
            Vec3::new(wall_x - 0.88, 2.16, -1.78),
            Vec3::new(wall_x, 0.76, -1.78),
            Color::srgb_u8(255, 214, 165),
            4200.0,
            3.6,
            0.34,
            0.98,
        ),
        (
            Vec3::new(wall_x - 0.84, 2.16, 1.75),
            Vec3::new(wall_x, 0.80, 1.75),
            Color::srgb_u8(255, 214, 165),
            3800.0,
            3.4,
            0.30,
            0.92,
        ),
        (
            Vec3::new(-0.35, 2.14, -ROOM_Z * 0.5 + 0.84),
            Vec3::new(-0.35, 0.76, -ROOM_Z * 0.5),
            Color::srgb_u8(255, 222, 180),
            3000.0,
            3.4,
            0.34,
            0.96,
        ),
    ] {
        commands.spawn((
            SpotLight {
                color,
                intensity,
                radius: 0.12,
                range,
                inner_angle,
                outer_angle,
                ..default()
            },
            Transform::from_translation(eye).looking_at(target, Vec3::Y),
        ));
    }
}

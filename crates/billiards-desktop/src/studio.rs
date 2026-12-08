use std::f32::consts::FRAC_PI_2;

use bevy::{
    anti_alias::{
        contrast_adaptive_sharpening::ContrastAdaptiveSharpening, taa::TemporalAntiAliasing,
    },
    camera::Exposure,
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    light::{NotShadowCaster, PointLightShadowMap, ShadowFilteringMethod},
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
const ROOM_H: f32 = 3.55;
const RUG_X: f32 = 5.0;
const RUG_Z: f32 = 3.55;

#[derive(Component)]
pub struct Fixture;

#[derive(Component)]
pub struct Ceiling;

pub fn spawn(
    mut commands: Commands,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // Deferred opaque pipeline so GTAO, SSR, and Contact Shadows ground every
    // ball, cushion overhang, milled rail, and Q8 cabinet leg cleanly.
    commands.insert_resource(DefaultOpaqueRendererMethod::deferred());
    commands.insert_resource(PointLightShadowMap { size: 2048 });
    commands.insert_resource(ClearColor(Color::srgb_u8(178, 182, 188)));
    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb_u8(226, 230, 236),
        brightness: 46.0,
        ..default()
    });

    commands.spawn((
        Fixture,
        WorldAssetRoot(
            server.load(GltfAssetLabel::Scene(0).from_asset("models/training-luminaire.glb")),
        ),
        Transform::from_xyz(0.0, FIXTURE_HEIGHT_M, 0.0),
    ));

    // Twin overhead tournament RectLights aligned with the fixture diffusers.
    // Crisp neutral-daylight LED bars illuminate the table bed evenly from corner
    // to corner and paint ShootersPool-style linear specular highlights on balls.
    for z in [-0.17, 0.17] {
        commands.spawn((
            RectLight {
                color: Color::srgb_u8(255, 253, 248),
                intensity: 7400.0,
                width: 2.08,
                height: 0.085,
                range: 6.4,
            },
            Transform::from_xyz(0.0, FIXTURE_HEIGHT_M - 0.005, z)
                .with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
        ));
    }

    // Single shadow-casting overhead tournament key spotlight providing even
    // broadcast illumination across the slate bed with crisp grounded shadows.
    commands.spawn((
        SpotLight {
            color: Color::srgb_u8(255, 252, 246),
            intensity: 18_500.0,
            range: 6.2,
            radius: 0.11,
            inner_angle: 0.72,
            outer_angle: 1.18,
            shadow_maps_enabled: true,
            soft_shadows_enabled: true,
            contact_shadows_enabled: true,
            shadow_depth_bias: 0.0010,
            shadow_normal_bias: 0.36,
            ..default()
        },
        Transform::from_xyz(0.12, FIXTURE_HEIGHT_M - 0.03, -0.10)
            .looking_at(Vec3::Y * 0.72, Vec3::Z),
    ));

    // Photographic ShootersPool AgX filmic grade: clean white-grey architectural
    // tonal separation, crisp specular rolloff, and rich emerald championship baize.
    let color_grading = ColorGrading::with_identical_sections(
        ColorGradingGlobal {
            post_saturation: 1.05,
            ..default()
        },
        ColorGradingSection {
            saturation: 1.02,
            contrast: 1.04,
            gamma: 0.99,
            gain: 1.02,
            lift: 0.0,
        },
    );

    let lighting_effects = (
        ScreenSpaceAmbientOcclusion {
            // 4 spp temporally accumulated by TAA: smooth crevice depth at half the GPU cost.
            quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Low,
            radius: 0.28,
            constant_object_thickness: 0.11,
        },
        ScreenSpaceReflections {
            // Keep SSR focused on mirror-polished phenolic balls (~0.02), lacquered
            // walnut rails, and polished metallic trim; room surfaces use the 512px HDR probe.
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
            thickness: 0.030,
            length: 0.10,
        },
        ShadowFilteringMethod::Temporal,
    );

    let post_process = (
        Msaa::Off,
        TemporalAntiAliasing::default(),
        ContrastAdaptiveSharpening {
            enabled: true,
            sharpening_strength: 0.34,
            denoise: true,
        },
        Bloom {
            intensity: 0.036,
            low_frequency_boost: 0.24,
            low_frequency_boost_curvature: 0.72,
            high_pass_frequency: 0.88,
            prefilter: BloomPrefilter {
                threshold: 1.55,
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
        Exposure { ev100: 8.60 },
        EnvironmentMapLight {
            diffuse_map: server.load("studio/training-room-diffuse.ktx2"),
            specular_map: server.load("studio/training-room-specular.ktx2"),
            intensity: 210.0,
            ..default()
        },
        Projection::Perspective(PerspectiveProjection {
            fov: 46_f32.to_radians(),
            near: 0.035,
            far: 22.0,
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
    fixture: Single<&mut Visibility, (With<Fixture>, Without<Ceiling>)>,
    mut ceilings: Query<&mut Visibility, (With<Ceiling>, Without<Fixture>)>,
) {
    // Overhead observation can put the lens above the hanging lamp or ceiling.
    // The lights are siblings, so the same illumination is retained in all views.
    let fixture_vis = if controls.overview || camera.translation.y > FIXTURE_HEIGHT_M - 0.10 {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    let mut current = fixture.into_inner();
    if *current != fixture_vis {
        *current = fixture_vis;
    }

    let ceiling_vis = if controls.overview || camera.translation.y > ROOM_H - 0.55 {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut vis in &mut ceilings {
        if *vis != ceiling_vis {
            *vis = ceiling_vis;
        }
    }
}

fn with_tangents(mut mesh: Mesh) -> Mesh {
    let _ = mesh.generate_tangents();
    mesh
}

/// Builds a cuboid of exact world `size` with isotropic world-scale UVs so
/// architectural plaster, grey-ash timber, and upholstery tile cleanly without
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

/// Builds a horizontal floor plane with world-scale UVs oriented along world X/Z.
fn floor_patch(width_x: f32, depth_z: f32, tile_x: f32, tile_z: f32) -> Mesh {
    let mut mesh = Plane3d::default().mesh().size(width_x, depth_z).build();
    let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
        _ => return with_tangents(mesh),
    };
    let uvs: Vec<[f32; 2]> = positions
        .iter()
        .map(|p| [p[0] / tile_x, p[2] / tile_z])
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    with_tangents(mesh)
}

fn spawn_box(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    size: Vec3,
    tile_m: f32,
    vertical_grain: bool,
    material: &Handle<StandardMaterial>,
    pos: Vec3,
) {
    commands.spawn((
        Mesh3d(meshes.add(box_mesh(size, tile_m, vertical_grain))),
        MeshMaterial3d(material.clone()),
        Transform::from_translation(pos),
        NotShadowCaster,
    ));
}

/// Sleek recessed architectural acoustic panel in layered grey tones:
/// satin anodized-grey aluminum frame, mid-grey acoustic felt backing,
/// pale weathered grey-ash ribs, brushed silver inlay, and soft cove glow.
#[allow(clippy::too_many_arguments)]
fn spawn_architectural_panel(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    center: Vec3,
    normal_axis: Vec3,
    width: f32,
    height: f32,
    frame_mat: &Handle<StandardMaterial>,
    backing_mat: &Handle<StandardMaterial>,
    wood_mat: &Handle<StandardMaterial>,
    metal_mat: &Handle<StandardMaterial>,
    sconce_glow: &Handle<StandardMaterial>,
) {
    let rot = Quat::from_rotation_arc(Vec3::Z, normal_axis.normalize());
    let root = commands
        .spawn((
            Transform::from_translation(center).with_rotation(rot),
            Visibility::Inherited,
        ))
        .id();

    let mut part = |size: Vec3, offset: Vec3, mat: &Handle<StandardMaterial>| {
        commands.spawn((
            ChildOf(root),
            Mesh3d(meshes.add(box_mesh(size, 0.72, true))),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(offset),
            NotShadowCaster,
        ));
    };

    let ft = 0.028;
    let fd = 0.040;
    // Satin architectural grey aluminum perimeter surround
    part(
        Vec3::new(width, ft, fd),
        Vec3::new(0.0, (height - ft) * 0.5, fd * 0.5),
        frame_mat,
    );
    part(
        Vec3::new(width, ft, fd),
        Vec3::new(0.0, -(height - ft) * 0.5, fd * 0.5),
        frame_mat,
    );
    part(
        Vec3::new(ft, height - ft * 2.0, fd),
        Vec3::new(-(width - ft) * 0.5, 0.0, fd * 0.5),
        frame_mat,
    );
    part(
        Vec3::new(ft, height - ft * 2.0, fd),
        Vec3::new((width - ft) * 0.5, 0.0, fd * 0.5),
        frame_mat,
    );

    // Mid-grey matte acoustic interior backing
    let inner_w = width - ft * 2.0;
    let inner_h = height - ft * 2.0;
    part(
        Vec3::new(inner_w, inner_h, 0.012),
        Vec3::new(0.0, 0.0, 0.010),
        backing_mat,
    );

    // Vertical pale grey-ash architectural ribs inside the recessed bay
    let rib_count = 7;
    let span = inner_w * 0.80;
    for i in 0..rib_count {
        let t = if rib_count > 1 {
            i as f32 / (rib_count - 1) as f32 - 0.5
        } else {
            0.0
        };
        part(
            Vec3::new(0.036, inner_h * 0.90, 0.022),
            Vec3::new(t * span, 0.0, 0.024),
            wood_mat,
        );
    }

    // Minimal brushed-silver architectural centerline & top soft indirect LED lip
    part(
        Vec3::new(inner_w * 0.92, 0.010, 0.006),
        Vec3::new(0.0, 0.0, 0.036),
        metal_mat,
    );
    part(
        Vec3::new(inner_w * 0.94, 0.022, 0.012),
        Vec3::new(0.0, inner_h * 0.5 - 0.014, 0.020),
        sconce_glow,
    );
}

fn room(
    commands: &mut Commands,
    server: &AssetServer,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    // --- Modern White-Grey & Grey Architectural Billiards Gallery PBR Palette ---
    // Keep room surfaces free of clearcoat and above the SSR roughness cutoff (0.24)
    // so SSR and clearcoat stay reserved for the table hero assets (phenolic balls,
    // milled walnut rails, brass/gold trim), preserving 60+ fps.
    let carpet_orm = surface::texture(server, "materials/carpet-orm.ktx2", false);
    let rug_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.98, 0.98, 0.99),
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
        parallax_depth_scale: 0.0022,
        parallax_mapping_method: ParallaxMappingMethod::Occlusion,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.22,
        uv_transform: Affine2::from_scale(Vec2::new(RUG_X, RUG_Z) / 0.58),
        ..default()
    });

    let plaster_color = surface::texture(server, "materials/plaster-color.ktx2", true);
    let plaster_normal = surface::texture(server, "materials/plaster-normal.ktx2", false);
    let plaster_orm = surface::texture(server, "materials/plaster-orm.ktx2", false);

    // Off-white / pale mineral-grey Venetian architectural plaster walls
    let plaster = materials.add(StandardMaterial {
        base_color: Color::srgb(0.99, 0.99, 1.0),
        base_color_texture: Some(plaster_color.clone()),
        normal_map_texture: Some(plaster_normal.clone()),
        metallic_roughness_texture: Some(plaster_orm.clone()),
        occlusion_texture: Some(plaster_orm.clone()),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.24,
        ..default()
    });

    // Crisp medium architectural stone-grey micro-cement dado wainscot & bench legs
    let stone_dado = materials.add(StandardMaterial {
        base_color: Color::srgb(0.65, 0.67, 0.70),
        base_color_texture: Some(plaster_color),
        normal_map_texture: Some(plaster_normal),
        metallic_roughness_texture: Some(plaster_orm.clone()),
        occlusion_texture: Some(plaster_orm),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.28,
        ..default()
    });

    let oak_color = surface::texture(server, "materials/oak-color.ktx2", true);
    let oak_normal = surface::texture(server, "materials/oak-normal.ktx2", false);
    let oak_orm = surface::texture(server, "materials/oak-orm.ktx2", false);

    // Pale weathered grey-ash architectural timber for slats, sills, ledges, and cue rack
    let light_ash_grey = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 1.0, 1.0),
        base_color_texture: Some(oak_color.clone()),
        normal_map_texture: Some(oak_normal.clone()),
        metallic_roughness_texture: Some(oak_orm.clone()),
        occlusion_texture: Some(oak_orm.clone()),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.38,
        ..default()
    });

    // Staggered weathered silver-grey ash perimeter floorboards
    let hardwood_floor = materials.add(StandardMaterial {
        base_color: Color::srgb(0.90, 0.91, 0.93),
        base_color_texture: Some(oak_color),
        normal_map_texture: Some(oak_normal),
        metallic_roughness_texture: Some(oak_orm.clone()),
        occlusion_texture: Some(oak_orm),
        perceptual_roughness: 0.90,
        metallic: 0.0,
        reflectance: 0.44,
        ..default()
    });

    // Dark walnut cue butt finish on the wall cue rack (natural wood contrast)
    let cue_walnut = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(68, 42, 26),
        perceptual_roughness: 0.30,
        metallic: 0.0,
        ..default()
    });

    // Satin anodized architectural medium-grey aluminum for baseboards, pilasters, and mullions
    let graphite_trim = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(130, 134, 141),
        perceptual_roughness: 0.36,
        metallic: 0.68,
        ..default()
    });

    // Soft medium dove-grey acoustic felt backing behind the fluted grey-ash slats
    let acoustic_felt = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(152, 156, 162),
        perceptual_roughness: 0.96,
        metallic: 0.0,
        reflectance: 0.16,
        ..default()
    });

    // Crisp alabaster white-grey coffered ceiling
    let ceiling_mat = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(228, 231, 235),
        perceptual_roughness: 0.92,
        metallic: 0.0,
        reflectance: 0.22,
        ..default()
    });

    // Brushed satin silver-aluminum architectural inlay strips
    let satin_silver = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(204, 208, 214),
        perceptual_roughness: 0.26,
        metallic: 0.90,
        ..default()
    });

    // Soft overcast daylight architectural glazing (cool misty pale-grey sky,
    // satin roughness above SSR threshold so windows stay bright without harsh glare)
    let daylight_glass = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(212, 217, 224),
        emissive: LinearRgba::new(0.58, 0.62, 0.68, 1.0),
        perceptual_roughness: 0.30,
        metallic: 0.0,
        reflectance: 0.50,
        ..default()
    });

    // Clean architectural neutral-warm 3500K linear cove LED strips
    let cove_glow = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(252, 248, 242),
        emissive: LinearRgba::new(1.25, 1.18, 1.06, 1.0),
        perceptual_roughness: 0.38,
        metallic: 0.0,
        ..default()
    });

    let upholstery_orm = surface::texture(server, "materials/upholstery-orm.ktx2", false);
    let upholstery = materials.add(StandardMaterial {
        base_color: Color::srgb(0.84, 0.86, 0.89),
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
        reflectance: 0.24,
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
        ..default()
    });

    let chalk_blue = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(42, 98, 128),
        perceptual_roughness: 0.94,
        ..default()
    });

    // --- 1. Coplanar Layered Floor (y = 0.0): Dove-Grey Carpet + Weathered Grey-Ash Planks ---
    commands.spawn((
        Mesh3d(meshes.add(with_tangents(
            Plane3d::default().mesh().size(RUG_X, RUG_Z).build(),
        ))),
        MeshMaterial3d(rug_mat),
        NotShadowCaster,
    ));

    let side_z = (ROOM_Z - RUG_Z) * 0.5;
    let side_x = (ROOM_X - RUG_X) * 0.5;
    for (w, d, pos) in [
        (ROOM_X, side_z, Vec3::new(0.0, 0.0, -(RUG_Z + side_z) * 0.5)),
        (ROOM_X, side_z, Vec3::new(0.0, 0.0, (RUG_Z + side_z) * 0.5)),
        (side_x, RUG_Z, Vec3::new(-(RUG_X + side_x) * 0.5, 0.0, 0.0)),
        (side_x, RUG_Z, Vec3::new((RUG_X + side_x) * 0.5, 0.0, 0.0)),
    ] {
        // 6 staggered planks per 0.84m tile -> authentic 14 cm x 144 cm floorboards
        commands.spawn((
            Mesh3d(meshes.add(floor_patch(w, d, 1.44, 0.84))),
            MeshMaterial3d(hardwood_floor.clone()),
            Transform::from_translation(pos),
            NotShadowCaster,
        ));
    }

    // Flush brushed satin-silver aluminum border inlay framing the dove-grey carpet
    let border_w = 0.022;
    for (size, pos) in [
        (
            Vec3::new(RUG_X + border_w * 2.0, 0.001, border_w),
            Vec3::new(0.0, 0.0005, -RUG_Z * 0.5),
        ),
        (
            Vec3::new(RUG_X + border_w * 2.0, 0.001, border_w),
            Vec3::new(0.0, 0.0005, RUG_Z * 0.5),
        ),
        (
            Vec3::new(border_w, 0.001, RUG_Z),
            Vec3::new(-RUG_X * 0.5, 0.0005, 0.0),
        ),
        (
            Vec3::new(border_w, 0.001, RUG_Z),
            Vec3::new(RUG_X * 0.5, 0.0005, 0.0),
        ),
    ] {
        commands.spawn((
            Mesh3d(meshes.add(box_mesh(size, 0.6, false))),
            MeshMaterial3d(satin_silver.clone()),
            Transform::from_translation(pos),
            NotShadowCaster,
        ));
    }

    // --- 2. Off-White Plaster Walls (+X, -X, +Z) with Stone-Grey Architectural Dado ---
    let half_x = ROOM_X * 0.5;
    let half_z = ROOM_Z * 0.5;
    let build_wainscot_wall = |commands: &mut Commands,
                               meshes: &mut Assets<Mesh>,
                               along_x: bool,
                               span: f32,
                               offset: f32,
                               inward_sign: f32| {
        let wall_size = |h: f32, d: f32| {
            if along_x {
                Vec3::new(span, h, d)
            } else {
                Vec3::new(d, h, span)
            }
        };
        let place = |commands: &mut Commands,
                     meshes: &mut Assets<Mesh>,
                     bottom: f32,
                     top: f32,
                     inset: f32,
                     depth: f32,
                     tile: f32,
                     mat: &Handle<StandardMaterial>| {
            let y = (bottom + top) * 0.5;
            let coord = offset + inward_sign * inset;
            let pos = if along_x {
                Vec3::new(0.0, y, coord)
            } else {
                Vec3::new(coord, y, 0.0)
            };
            spawn_box(
                commands,
                meshes,
                wall_size(top - bottom, depth),
                tile,
                false,
                mat,
                pos,
            );
        };
        // Full off-white mineral plaster wall
        place(commands, meshes, 0.0, ROOM_H, -0.05, 0.10, 1.45, &plaster);
        // Satin medium-graphite baseboard plinth
        place(
            commands,
            meshes,
            0.0,
            0.095,
            0.022,
            0.044,
            0.80,
            &graphite_trim,
        );
        // Architectural stone-grey micro-cement dado wainscot
        place(
            commands,
            meshes,
            0.095,
            0.79,
            0.016,
            0.032,
            1.15,
            &stone_dado,
        );
        // Slim brushed-silver reveal inlay directly beneath the dado cap
        place(
            commands,
            meshes,
            0.785,
            0.796,
            0.033,
            0.008,
            0.80,
            &satin_silver,
        );
        // Pale grey-ash dado cap ledge
        place(
            commands,
            meshes,
            0.796,
            0.836,
            0.026,
            0.052,
            0.85,
            &light_ash_grey,
        );
    };

    // East (+X), West (-X), and South (+Z) walls
    build_wainscot_wall(commands, meshes, false, ROOM_Z, half_x, -1.0);
    build_wainscot_wall(commands, meshes, false, ROOM_Z, -half_x, 1.0);
    build_wainscot_wall(commands, meshes, true, ROOM_X, half_z, -1.0);

    // Corner architectural grey-aluminum pilasters framing the gallery volume
    for sx in [-1.0, 1.0] {
        for sz in [-1.0, 1.0] {
            spawn_box(
                commands,
                meshes,
                Vec3::new(0.14, ROOM_H, 0.14),
                0.8,
                false,
                &graphite_trim,
                Vec3::new(sx * (half_x - 0.06), ROOM_H * 0.5, sz * (half_z - 0.06)),
            );
        }
    }

    // --- 3. North (-Z) Soft-Daylight Architectural Gallery Window Wall ---
    let win_z = -half_z;
    let sill_y = 0.56;
    let head_y = 3.02;
    let wall_d = 0.16;
    let bays: [(f32, f32); 3] = [(-3.45, -1.35), (-1.05, 1.05), (1.35, 3.45)];

    spawn_box(
        commands,
        meshes,
        Vec3::new(ROOM_X, sill_y, wall_d),
        1.45,
        false,
        &stone_dado,
        Vec3::new(0.0, sill_y * 0.5, win_z - wall_d * 0.5),
    );
    spawn_box(
        commands,
        meshes,
        Vec3::new(ROOM_X, ROOM_H - head_y, wall_d),
        1.45,
        false,
        &plaster,
        Vec3::new(0.0, (ROOM_H + head_y) * 0.5, win_z - wall_d * 0.5),
    );
    spawn_box(
        commands,
        meshes,
        Vec3::new(ROOM_X, 0.095, 0.038),
        0.80,
        false,
        &graphite_trim,
        Vec3::new(0.0, 0.0475, win_z + 0.019),
    );
    spawn_box(
        commands,
        meshes,
        Vec3::new(ROOM_X, 0.042, wall_d + 0.065),
        0.85,
        false,
        &light_ash_grey,
        Vec3::new(0.0, sill_y + 0.021, win_z - wall_d * 0.5 + 0.032),
    );

    let piers: [(f32, f32); 4] = [
        (-half_x, -3.45),
        (-1.35, -1.05),
        (1.05, 1.35),
        (3.45, half_x),
    ];
    for (x0, x1) in piers {
        spawn_box(
            commands,
            meshes,
            Vec3::new(x1 - x0, head_y - sill_y, wall_d),
            1.45,
            false,
            &plaster,
            Vec3::new(
                (x0 + x1) * 0.5,
                (sill_y + head_y) * 0.5,
                win_z - wall_d * 0.5,
            ),
        );
    }

    // Overcast daylight misty-grey glazing with satin graphite-grey mullions
    for (x0, x1) in bays {
        let cx = (x0 + x1) * 0.5;
        let w = x1 - x0;
        let h = head_y - sill_y;
        let cy = (sill_y + head_y) * 0.5;
        let glass_z = win_z - wall_d + 0.015;

        commands.spawn((
            Mesh3d(meshes.add(box_mesh(Vec3::new(w + 0.02, h + 0.02, 0.02), 1.0, false))),
            MeshMaterial3d(daylight_glass.clone()),
            Transform::from_xyz(cx, cy, glass_z),
            NotShadowCaster,
        ));

        // Clean architectural header valance glow tucked under the window head
        commands.spawn((
            Mesh3d(meshes.add(box_mesh(Vec3::new(w - 0.08, 0.022, 0.016), 1.0, false))),
            MeshMaterial3d(cove_glow.clone()),
            Transform::from_xyz(cx, head_y - 0.048, glass_z + 0.052),
            NotShadowCaster,
        ));

        let m_t = 0.038;
        let m_d = 0.060;
        let mullion_z = glass_z + 0.034;
        for (size, pos) in [
            (
                Vec3::new(w, m_t, m_d),
                Vec3::new(cx, head_y - m_t * 0.5, mullion_z),
            ),
            (
                Vec3::new(m_t, h, m_d),
                Vec3::new(x0 + m_t * 0.5, cy, mullion_z),
            ),
            (
                Vec3::new(m_t, h, m_d),
                Vec3::new(x1 - m_t * 0.5, cy, mullion_z),
            ),
            (
                Vec3::new(0.028, h, m_d * 0.85),
                Vec3::new(cx, cy, mullion_z),
            ),
            (
                Vec3::new(w, 0.028, m_d * 0.85),
                Vec3::new(cx, 2.38, mullion_z),
            ),
        ] {
            commands.spawn((
                Mesh3d(meshes.add(box_mesh(size, 0.6, false))),
                MeshMaterial3d(graphite_trim.clone()),
                Transform::from_translation(pos),
                NotShadowCaster,
            ));
        }
    }

    // --- 4. East Feature Wall (+X): Pale Grey-Ash Slats, Dove-Grey Banquette, Acoustic Bay & Cue Rack ---
    let wall_x = half_x;

    // Mid-slate acoustic felt backing behind the fluted grey-ash slat wall
    spawn_box(
        commands,
        meshes,
        Vec3::new(0.018, 2.22, 2.64),
        0.90,
        false,
        &acoustic_felt,
        Vec3::new(wall_x - 0.014, 1.94, -1.73),
    );
    let slat_mesh = meshes.add(box_mesh(Vec3::new(0.034, 2.14, 0.042), 0.78, true));
    for i in 0..34 {
        commands.spawn((
            Mesh3d(slat_mesh.clone()),
            MeshMaterial3d(light_ash_grey.clone()),
            Transform::from_xyz(wall_x - 0.040, 1.92, -2.94 + i as f32 * 0.073),
            NotShadowCaster,
        ));
    }
    // Satin graphite header & continuous neutral-warm linear grazing LED strip above slats
    spawn_box(
        commands,
        meshes,
        Vec3::new(0.056, 0.032, 2.66),
        0.8,
        false,
        &graphite_trim,
        Vec3::new(wall_x - 0.034, 3.048, -1.73),
    );
    commands.spawn((
        Mesh3d(meshes.add(box_mesh(Vec3::new(0.018, 0.020, 2.58), 1.0, false))),
        MeshMaterial3d(cove_glow.clone()),
        Transform::from_xyz(wall_x - 0.044, 3.016, -1.73),
        NotShadowCaster,
    ));

    // Low-profile architectural gallery banquette (stone-grey base + heathered dove-grey seating)
    for z in [-2.60, -0.86] {
        spawn_box(
            commands,
            meshes,
            Vec3::new(0.42, 0.34, 0.068),
            0.60,
            true,
            &stone_dado,
            Vec3::new(wall_x - 0.36, 0.17, z),
        );
    }
    spawn_box(
        commands,
        meshes,
        Vec3::new(0.50, 0.085, 2.18),
        0.75,
        false,
        &light_ash_grey,
        Vec3::new(wall_x - 0.37, 0.375, -1.73),
    );
    spawn_box(
        commands,
        meshes,
        Vec3::new(0.48, 0.082, 2.14),
        0.30,
        false,
        &upholstery,
        Vec3::new(wall_x - 0.37, 0.458, -1.73),
    );
    for z in [-2.24, -1.22] {
        spawn_box(
            commands,
            meshes,
            Vec3::new(0.11, 0.32, 0.96),
            0.30,
            false,
            &upholstery,
            Vec3::new(wall_x - 0.16, 0.66, z),
        );
    }

    // Architectural grey aluminum & pale ash acoustic bay
    spawn_architectural_panel(
        commands,
        meshes,
        Vec3::new(wall_x - 0.005, 1.62, 0.48),
        Vec3::NEG_X,
        1.04,
        1.08,
        &graphite_trim,
        &acoustic_felt,
        &light_ash_grey,
        &satin_silver,
        &cove_glow,
    );

    // Wall-mounted pale grey-ash & brushed-silver cue rack + tournament cues + chalk
    let rack_rail = meshes.add(box_mesh(Vec3::new(0.10, 0.072, 0.82), 0.60, false));
    for y in [0.18, 1.24] {
        commands.spawn((
            Mesh3d(rack_rail.clone()),
            MeshMaterial3d(light_ash_grey.clone()),
            Transform::from_xyz(wall_x - 0.085, y, 1.92),
            NotShadowCaster,
        ));
    }
    spawn_box(
        commands,
        meshes,
        Vec3::new(0.012, 0.022, 0.74),
        0.5,
        false,
        &satin_silver,
        Vec3::new(wall_x - 0.136, 1.24, 1.92),
    );
    let cue_butt = meshes.add(with_tangents(
        ConicalFrustum {
            radius_top: 0.012,
            radius_bottom: 0.0155,
            height: 0.72 - 0.21,
        }
        .mesh()
        .build(),
    ));
    let cue_collar = meshes.add(Cylinder::new(0.0124, 0.018).mesh().resolution(16).build());
    let cue_shaft = meshes.add(with_tangents(
        ConicalFrustum {
            radius_top: 0.0052,
            radius_bottom: 0.012,
            height: 1.66 - 0.73,
        }
        .mesh()
        .build(),
    ));
    for i in 0..4 {
        let z = 1.69 + i as f32 * 0.15;
        for (center_y, mesh, material) in [
            ((0.21 + 0.72) * 0.5, &cue_butt, &cue_walnut),
            (0.725, &cue_collar, &satin_silver),
            ((0.73 + 1.66) * 0.5, &cue_shaft, &maple),
        ] {
            commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_xyz(wall_x - 0.11, center_y, z),
                NotShadowCaster,
            ));
        }
    }
    for z in [1.18, 1.24] {
        spawn_box(
            commands,
            meshes,
            Vec3::splat(0.024),
            0.1,
            false,
            &chalk_blue,
            Vec3::new(wall_x - 0.032, 0.848, z),
        );
    }

    // --- 5. South Gallery Wall (+Z) & West Acoustic Wall (-X) ---
    for x in [-1.55, 1.55] {
        spawn_architectural_panel(
            commands,
            meshes,
            Vec3::new(x, 1.78, half_z - 0.005),
            Vec3::NEG_Z,
            1.02,
            1.16,
            &graphite_trim,
            &acoustic_felt,
            &light_ash_grey,
            &satin_silver,
            &cove_glow,
        );
    }

    // West (-X) wall: fluted pale grey-ash acoustic wall & daylight architectural clerestory
    spawn_box(
        commands,
        meshes,
        Vec3::new(0.018, 1.22, 3.30),
        0.90,
        false,
        &acoustic_felt,
        Vec3::new(-half_x + 0.014, 1.46, 0.0),
    );
    let west_slat = meshes.add(box_mesh(Vec3::new(0.030, 1.18, 0.044), 0.76, true));
    for i in 0..42 {
        commands.spawn((
            Mesh3d(west_slat.clone()),
            MeshMaterial3d(light_ash_grey.clone()),
            Transform::from_xyz(-half_x + 0.036, 1.46, -1.52 + i as f32 * 0.074),
            NotShadowCaster,
        ));
    }
    commands.spawn((
        Mesh3d(meshes.add(box_mesh(Vec3::new(0.03, 0.76, 4.20), 1.0, false))),
        MeshMaterial3d(daylight_glass),
        Transform::from_xyz(-half_x + 0.015, 2.60, 0.0),
        NotShadowCaster,
    ));
    for (size, pos) in [
        (
            Vec3::new(0.05, 0.038, 4.26),
            Vec3::new(-half_x + 0.025, 2.22, 0.0),
        ),
        (
            Vec3::new(0.05, 0.038, 4.26),
            Vec3::new(-half_x + 0.025, 2.98, 0.0),
        ),
        (
            Vec3::new(0.05, 0.78, 0.038),
            Vec3::new(-half_x + 0.025, 2.60, -2.11),
        ),
        (
            Vec3::new(0.05, 0.78, 0.038),
            Vec3::new(-half_x + 0.025, 2.60, 2.11),
        ),
        (
            Vec3::new(0.04, 0.76, 0.028),
            Vec3::new(-half_x + 0.025, 2.60, -0.70),
        ),
        (
            Vec3::new(0.04, 0.76, 0.028),
            Vec3::new(-half_x + 0.025, 2.60, 0.70),
        ),
    ] {
        commands.spawn((
            Mesh3d(meshes.add(box_mesh(size, 0.6, false))),
            MeshMaterial3d(graphite_trim.clone()),
            Transform::from_translation(pos),
            NotShadowCaster,
        ));
    }

    // --- 6. Soft Alabaster White-Grey Coffered Architectural Ceiling (Hidden in Overview) ---
    let ceiling_root = commands
        .spawn((Ceiling, Transform::default(), Visibility::Inherited))
        .id();
    let mut spawn_ceiling_part = |size: Vec3, pos: Vec3, mat: &Handle<StandardMaterial>| {
        commands.spawn((
            ChildOf(ceiling_root),
            Mesh3d(meshes.add(box_mesh(size, 1.5, false))),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(pos),
            NotShadowCaster,
        ));
    };
    spawn_ceiling_part(
        Vec3::new(ROOM_X + 0.4, 0.12, ROOM_Z + 0.4),
        Vec3::new(0.0, ROOM_H + 0.06, 0.0),
        &ceiling_mat,
    );
    let coffer_x = 5.6;
    let coffer_z = 4.2;
    let soffit_h = 0.24;
    let soffit_y = ROOM_H - soffit_h * 0.5;
    let margin_z = (ROOM_Z - coffer_z) * 0.5;
    let margin_x = (ROOM_X - coffer_x) * 0.5;
    for (size, pos) in [
        (
            Vec3::new(ROOM_X, soffit_h, margin_z),
            Vec3::new(0.0, soffit_y, -(coffer_z + margin_z) * 0.5),
        ),
        (
            Vec3::new(ROOM_X, soffit_h, margin_z),
            Vec3::new(0.0, soffit_y, (coffer_z + margin_z) * 0.5),
        ),
        (
            Vec3::new(margin_x, soffit_h, coffer_z),
            Vec3::new(-(coffer_x + margin_x) * 0.5, soffit_y, 0.0),
        ),
        (
            Vec3::new(margin_x, soffit_h, coffer_z),
            Vec3::new((coffer_x + margin_x) * 0.5, soffit_y, 0.0),
        ),
    ] {
        spawn_ceiling_part(size, pos, &ceiling_mat);
    }
    let cove_y = ROOM_H - soffit_h + 0.04;
    for (size, pos) in [
        (
            Vec3::new(coffer_x, 0.025, 0.025),
            Vec3::new(0.0, cove_y, -coffer_z * 0.5 + 0.014),
        ),
        (
            Vec3::new(coffer_x, 0.025, 0.025),
            Vec3::new(0.0, cove_y, coffer_z * 0.5 - 0.014),
        ),
        (
            Vec3::new(0.025, 0.025, coffer_z),
            Vec3::new(-coffer_x * 0.5 + 0.014, cove_y, 0.0),
        ),
        (
            Vec3::new(0.025, 0.025, coffer_z),
            Vec3::new(coffer_x * 0.5 - 0.014, cove_y, 0.0),
        ),
    ] {
        spawn_ceiling_part(size, pos, &cove_glow);
    }

    // --- 7. Focused Gallery Wall Washers & Compact Cabinet Fill (Zero Extra Shadows) ---
    // Clean neutral-white architectural spots gently model the off-white plaster,
    // pale grey-ash slats, and stone-grey dado while keeping light clusters lean.
    for (eye, target, color, intensity, range) in [
        (
            Vec3::new(wall_x - 1.15, 2.80, -1.73),
            Vec3::new(wall_x, 1.00, -1.73),
            Color::srgb_u8(252, 250, 248),
            6800.0,
            4.5,
        ),
        (
            Vec3::new(wall_x - 1.15, 2.75, 1.25),
            Vec3::new(wall_x, 1.00, 1.25),
            Color::srgb_u8(252, 250, 248),
            6400.0,
            4.5,
        ),
        (
            Vec3::new(0.0, 2.75, half_z - 1.20),
            Vec3::new(0.0, 1.05, half_z),
            Color::srgb_u8(250, 249, 247),
            5600.0,
            4.5,
        ),
    ] {
        commands.spawn((
            SpotLight {
                color,
                intensity,
                radius: 0.18,
                range,
                inner_angle: 0.48,
                outer_angle: 1.18,
                ..default()
            },
            Transform::from_translation(eye).looking_at(target, Vec3::Y),
        ));
    }

    // Compact low-level daylight bounce proxies below bed height so the Q8
    // varnished wood cabinet aprons and brushed-gold legs sit cleanly in the bright gallery.
    for z in [-1.85, 1.85] {
        commands.spawn((
            PointLight {
                color: Color::srgb_u8(242, 245, 250),
                intensity: 1050.0,
                range: 3.2,
                radius: 0.35,
                ..default()
            },
            Transform::from_xyz(0.0, 0.58, z),
        ));
    }
}

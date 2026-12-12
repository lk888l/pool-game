use std::f32::consts::FRAC_PI_2;

use bevy::{
    camera::Exposure,
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    light::{NotShadowCaster, PointLightShadowMap, ShadowFilteringMethod},
    math::Affine2,
    mesh::VertexAttributeValues,
    pbr::DefaultOpaqueRendererMethod,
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

/// Marker placed on imported GLTF scene roots whose meshes already have baked
/// occlusion or sit above/below the playfield and should skip dynamic shadow maps.
#[derive(Component)]
pub struct NoShadowTree;

/// A 2.3 m tournament canopy. Match the strip apertures in resin_ball.wesl.
fn tournament_light(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let frame = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(32, 35, 38),
        metallic: 0.45,
        perceptual_roughness: 0.3,
        ..default()
    });
    let opal = materials.add(StandardMaterial {
        emissive: LinearRgba::rgb(15800., 15300., 14600.),
        ..default()
    });
    let cube = meshes.add(Cuboid::default());
    commands
        .spawn((
            Fixture,
            Transform::from_xyz(0., FIXTURE_HEIGHT_M, 0.),
            Visibility::Inherited,
        ))
        .with_children(|root| {
            let mut bar = |pos, size, mat: &Handle<StandardMaterial>| {
                root.spawn((
                    Mesh3d(cube.clone()),
                    MeshMaterial3d(mat.clone()),
                    NotShadowCaster,
                    Transform::from_translation(pos).with_scale(size),
                ));
            };
            for z in [-0.63, 0.63] {
                bar(Vec3::new(0., 0.03, z), Vec3::new(2.34, 0.06, 0.085), &frame);
                bar(
                    Vec3::new(0., -0.0025, z),
                    Vec3::new(2.28, 0.005, 0.028),
                    &opal,
                );
                for x in [-0.85, 0.85] {
                    let h = ROOM_H - FIXTURE_HEIGHT_M;
                    bar(Vec3::new(x, h * 0.5, z), Vec3::new(0.006, h, 0.006), &frame);
                }
            }
            for x in [-1., -0.5, 0., 0.5, 1.] {
                bar(
                    Vec3::new(x, 0.025, 0.),
                    Vec3::new(0.101, 0.05, 1.18),
                    &frame,
                );
                bar(
                    Vec3::new(x, -0.0025, 0.),
                    Vec3::new(0.040, 0.005, 0.80),
                    &opal,
                );
            }
        });
}

pub fn spawn(
    mut commands: Commands,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // Pure Forward PBR + Hardware 2x MSAA:
    // - Full float32 clearcoat & IOR precision on Aramith phenolic balls and flat mahogany rails
    // - Zero TAA ghosting on rolling balls or razor-sharp specular highlights
    // - Half the MSAA framebuffer bandwidth of 4x MSAA with crisp hardware-antialiased edges
    // - Zero G-buffer / SSR / Ultra-GTAO / ContactShadows full-screen raymarch bloat
    commands.insert_resource(DefaultOpaqueRendererMethod::forward());
    commands.insert_resource(PointLightShadowMap { size: 1536 });
    commands.insert_resource(ClearColor(Color::srgb_u8(38, 42, 48)));
    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb_u8(240, 242, 246),
        brightness: 12.0,
        ..default()
    });

    tournament_light(&mut commands, &mut meshes, &mut materials);

    // Two broad emitter proxies integrate the seven physical strips on the cloth.
    // Smooth resin resolves each aperture separately in the reflection pass.
    for z in [-0.39, 0.39] {
        commands.spawn((
            RectLight {
                color: Color::srgb_u8(255, 252, 246),
                intensity: 9200.0,
                width: 2.28,
                height: 0.30,
                range: 4.4,
            },
            Transform::from_xyz(0.0, FIXTURE_HEIGHT_M - 0.005, z)
                .with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
        ));
    }

    // Single centered overhead shadow-casting spotlight with Castaño 9-tap Gaussian PCF:
    // casts clean single grounded shadows for balls, cue, and cushions (no double-shadow
    // artifacts) while halving shadow map rasterization and per-pixel PCF fetches.
    commands.spawn((
        SpotLight {
            color: Color::srgb_u8(255, 250, 242),
            intensity: 13500.0,
            range: 6.2,
            radius: 0.02,
            inner_angle: 0.74,
            outer_angle: 1.24,
            shadow_maps_enabled: true,
            soft_shadows_enabled: false,
            shadow_depth_bias: 0.0012,
            shadow_normal_bias: 0.28,
            ..default()
        },
        Transform::from_xyz(0.0, FIXTURE_HEIGHT_M - 0.025, 0.0)
            .looking_at(Vec3::new(0.0, 0.76, 0.0), Vec3::Z),
    ));

    let color_grading = ColorGrading::with_identical_sections(
        ColorGradingGlobal {
            post_saturation: 1.11,
            ..default()
        },
        ColorGradingSection {
            contrast: 1.032,
            ..default()
        },
    );

    let post_process = (
        Msaa::Sample2,
        ShadowFilteringMethod::Gaussian,
        Bloom {
            intensity: 0.014,
            low_frequency_boost: 0.05,
            low_frequency_boost_curvature: 0.50,
            high_pass_frequency: 0.92,
            prefilter: BloomPrefilter {
                threshold: 2.35,
                threshold_softness: 0.25,
            },
            composite_mode: BloomCompositeMode::EnergyConserving,
            ..default()
        },
        Tonemapping::TonyMcMapface,
        color_grading,
        DebandDither::Enabled,
    );

    commands.spawn((
        Camera3d::default(),
        Exposure { ev100: 8.20 },
        EnvironmentMapLight {
            diffuse_map: server.load("studio/training-room-diffuse.ktx2"),
            specular_map: server.load("studio/training-room-specular.ktx2"),
            intensity: 185.0,
            ..default()
        },
        post_process,
    ));
    room(&mut commands, &server, &mut meshes, &mut materials);
}

/// Attaches `NotShadowCaster` once to meshes spawned beneath any `NoShadowTree`
/// root (e.g. the 63k-tri Q8 cabinet with baked floor AO and the overhead lamp).
pub fn disable_tree_shadows(
    mut commands: Commands,
    added: Query<Entity, (Added<Mesh3d>, Without<NotShadowCaster>)>,
    parents: Query<&ChildOf>,
    no_shadow_roots: Query<(), With<NoShadowTree>>,
) {
    for entity in &added {
        let mut cursor = entity;
        loop {
            if no_shadow_roots.contains(cursor) {
                commands.entity(entity).insert(NotShadowCaster);
                break;
            }
            match parents.get(cursor) {
                Ok(parent) => cursor = parent.parent(),
                Err(_) => break,
            }
        }
    }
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

/// Sleek recessed architectural acoustic panel framing the championship gallery.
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

    let inner_w = width - ft * 2.0;
    let inner_h = height - ft * 2.0;
    part(
        Vec3::new(inner_w, inner_h, 0.012),
        Vec3::new(0.0, 0.0, 0.010),
        backing_mat,
    );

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
    // --- Crisp, Deep Championship Billiards Club Palette ---
    // Lower-key architectural room tones keep the brightly lit emerald cloth,
    // glossy Aramith balls, and dark mahogany Joy Q8 table sharp and vivid.
    let carpet_orm = surface::texture(server, "materials/carpet-orm.ktx2", false);
    let rug_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.74, 0.77),
        base_color_texture: Some(surface::texture(server, "materials/carpet.ktx2", true)),
        normal_map_texture: Some(surface::texture(
            server,
            "materials/carpet-normal.ktx2",
            false,
        )),
        metallic_roughness_texture: Some(carpet_orm.clone()),
        occlusion_texture: Some(carpet_orm),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.18,
        uv_transform: Affine2::from_scale(Vec2::new(RUG_X, RUG_Z) / 0.58),
        ..default()
    });

    let plaster_color = surface::texture(server, "materials/plaster-color.ktx2", true);
    let plaster_normal = surface::texture(server, "materials/plaster-normal.ktx2", false);
    let plaster_orm = surface::texture(server, "materials/plaster-orm.ktx2", false);

    // Refined calm architectural mineral-stone plaster walls (never bright milky fog).
    let plaster = materials.add(StandardMaterial {
        base_color: Color::srgb(0.53, 0.56, 0.60),
        base_color_texture: Some(plaster_color.clone()),
        normal_map_texture: Some(plaster_normal.clone()),
        metallic_roughness_texture: Some(plaster_orm.clone()),
        occlusion_texture: Some(plaster_orm.clone()),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.22,
        ..default()
    });

    // Deep charcoal-slate micro-cement dado wainscot & bench legs.
    let stone_dado = materials.add(StandardMaterial {
        base_color: Color::srgb(0.52, 0.54, 0.58),
        base_color_texture: Some(plaster_color),
        normal_map_texture: Some(plaster_normal),
        metallic_roughness_texture: Some(plaster_orm.clone()),
        occlusion_texture: Some(plaster_orm),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.24,
        ..default()
    });

    let oak_color = surface::texture(server, "materials/oak-color.ktx2", true);
    let oak_normal = surface::texture(server, "materials/oak-normal.ktx2", false);
    let oak_orm = surface::texture(server, "materials/oak-orm.ktx2", false);

    // Warm smoked-ash architectural timber for slats, sills, ledges, and cue rack.
    let light_ash_grey = materials.add(StandardMaterial {
        base_color: Color::srgb(0.78, 0.76, 0.73),
        base_color_texture: Some(oak_color.clone()),
        normal_map_texture: Some(oak_normal.clone()),
        metallic_roughness_texture: Some(oak_orm.clone()),
        occlusion_texture: Some(oak_orm.clone()),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.32,
        ..default()
    });

    // Staggered smoked-walnut / dark-ash perimeter floorboards.
    let hardwood_floor = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.71, 0.70),
        base_color_texture: Some(oak_color),
        normal_map_texture: Some(oak_normal),
        metallic_roughness_texture: Some(oak_orm.clone()),
        occlusion_texture: Some(oak_orm),
        perceptual_roughness: 0.88,
        metallic: 0.0,
        reflectance: 0.36,
        ..default()
    });

    // Dark walnut cue butt finish on the wall cue rack.
    let cue_walnut = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(62, 36, 22),
        perceptual_roughness: 0.28,
        metallic: 0.0,
        ..default()
    });

    // Crisp dark anodized charcoal-aluminum for baseboards, pilasters, and mullions.
    let graphite_trim = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(84, 88, 96),
        perceptual_roughness: 0.36,
        metallic: 0.68,
        ..default()
    });

    // Deep charcoal acoustic felt backing behind the fluted timber slats.
    let acoustic_felt = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(90, 94, 102),
        perceptual_roughness: 0.96,
        metallic: 0.0,
        reflectance: 0.14,
        ..default()
    });

    // Quiet architectural slate coffered ceiling so reflections stay crisp and deep.
    let ceiling_mat = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(162, 166, 174),
        perceptual_roughness: 0.92,
        metallic: 0.0,
        reflectance: 0.18,
        ..default()
    });

    // Brushed satin silver-aluminum architectural inlay strips.
    let satin_silver = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(176, 180, 188),
        perceptual_roughness: 0.26,
        metallic: 0.90,
        ..default()
    });

    // Clear architectural twilight glazing (cool dusk blue-slate, zero foggy glare).
    let daylight_glass = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(176, 190, 208),
        emissive: LinearRgba::new(0.42, 0.48, 0.56, 1.0),
        perceptual_roughness: 0.24,
        metallic: 0.0,
        reflectance: 0.45,
        ..default()
    });

    // Restrained warm 3200K linear architectural cove LED strips.
    let cove_glow = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(248, 240, 226),
        emissive: LinearRgba::new(1.35, 1.24, 1.08, 1.0),
        perceptual_roughness: 0.38,
        metallic: 0.0,
        ..default()
    });

    let upholstery_orm = surface::texture(server, "materials/upholstery-orm.ktx2", false);
    let upholstery = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.74, 0.78),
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
        reflectance: 0.20,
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
        base_color: Color::srgb_u8(38, 92, 124),
        perceptual_roughness: 0.94,
        ..default()
    });

    // --- 1. Coplanar Layered Floor (y = 0.0): Slate Carpet + Smoked Ash Planks ---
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
        commands.spawn((
            Mesh3d(meshes.add(floor_patch(w, d, 1.44, 0.84))),
            MeshMaterial3d(hardwood_floor.clone()),
            Transform::from_translation(pos),
            NotShadowCaster,
        ));
    }

    // Flush brushed satin-silver aluminum border inlay framing the carpet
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

    // --- 2. Plaster Walls (+X, -X, +Z) with Charcoal Architectural Dado ---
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
        place(commands, meshes, 0.0, ROOM_H, -0.05, 0.10, 1.45, &plaster);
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

    build_wainscot_wall(commands, meshes, false, ROOM_Z, half_x, -1.0);
    build_wainscot_wall(commands, meshes, false, ROOM_Z, -half_x, 1.0);
    build_wainscot_wall(commands, meshes, true, ROOM_X, half_z, -1.0);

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

    // --- 3. North (-Z) Architectural Gallery Window Wall ---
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

    // --- 4. East Feature Wall (+X): Timber Slats, Banquette, Acoustic Bay & Cue Rack ---
    let wall_x = half_x;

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

    // --- 6. Coffered Architectural Ceiling (Hidden in Overview) ---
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

    // --- 7. Restrained Architectural Accents (Zero Extra Shadows, Lean Light Cluster) ---
    // Warm architectural wall washers model the slats and cue rack without washing out
    // the table's contrast, while a gentle cool window fill models the Q8 diamond legs.
    for (eye, target, color, intensity, range) in [
        (
            Vec3::new(wall_x - 1.25, 2.85, -1.60),
            Vec3::new(wall_x, 1.10, -1.60),
            Color::srgb_u8(255, 242, 226),
            5800.0,
            4.8,
        ),
        (
            Vec3::new(wall_x - 1.25, 2.75, 1.55),
            Vec3::new(wall_x, 1.05, 1.55),
            Color::srgb_u8(255, 244, 228),
            5400.0,
            4.8,
        ),
        (
            Vec3::new(-2.1, 2.35, win_z + 0.25),
            Vec3::new(0.0, 0.55, 0.0),
            Color::srgb_u8(224, 235, 252),
            13500.0,
            8.5,
        ),
        (
            Vec3::new(0.8, 2.20, half_z - 0.35),
            Vec3::new(0.0, 0.55, 0.0),
            Color::srgb_u8(250, 242, 232),
            7200.0,
            8.0,
        ),
    ] {
        commands.spawn((
            SpotLight {
                color,
                intensity,
                radius: 0.22,
                range,
                inner_angle: 0.52,
                outer_angle: 1.16,
                ..default()
            },
            Transform::from_translation(eye).looking_at(target, Vec3::Y),
        ));
    }
}

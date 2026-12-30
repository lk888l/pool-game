//! Light transport in the club. Cycles bakes the room and its probe. The same
//! seven apertures light the table and are intersected by the ball shader.
use std::{
    f32::consts::{FRAC_PI_2, PI},
    sync::LazyLock,
};

use bevy::{
    camera::Exposure,
    core_pipeline::{
        prepass::DepthPrepass,
        tonemapping::{DebandDither, Tonemapping},
    },
    gltf::GltfMaterialName,
    image::{ImageLoaderSettings, ImageSampler},
    light::{
        NotShadowCaster,
        cluster::{ClusterConfig, ClusterFarZMode},
    },
    pbr::{DefaultOpaqueRendererMethod, Lightmap},
    post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter},
    prelude::*,
    render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection},
};

use crate::{controls::Controls, surface};

pub const ROOM_SPECULAR: &str = "studio/training-room-specular.ktx2";
pub const ROOM_DIFFUSE: &str = "studio/training-room-diffuse.ktx2";
const ROOM_H: f32 = 3.55;
const CLUB_EXPOSURE: Exposure = Exposure { ev100: 7.76 };
pub const ENVIRONMENT_SCALE: f32 = 1.3;

type Strip = (f32, f32, f32, f32);
pub struct Canopy {
    pub height: f32,
    pub radiance: [f32; 3],
    pub strips: [Strip; 7],
}

// Emitting plane Y, RGB radiance (cd/m²), rectangles (centre X/Z, full width/depth).
pub static CANOPY: LazyLock<Canopy> = LazyLock::new(|| {
    let (height, radiance, strips) =
        ron::from_str(include_str!("../../../assets/studio/canopy.ron")).expect("built-in canopy");
    Canopy {
        height,
        radiance,
        strips,
    }
});

#[derive(Component)]
pub struct Fixture;

#[derive(Component)]
pub struct Ceiling;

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
    let [r, g, b] = CANOPY.radiance;
    // A diffuser coincides with its own rectangular source. Evaluating
    // the LTC there is singular, producing dark specks at grazing angles.
    // Unlit colours enter the HDR buffer after exposure, before bloom.
    let exposure = CLUB_EXPOSURE.exposure();
    let opal = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(r * exposure, g * exposure, b * exposure),
        unlit: true,
        ..default()
    });
    let cube = meshes.add(Cuboid::default());
    let root = commands
        .spawn((
            Fixture,
            Transform::from_xyz(0., CANOPY.height, 0.),
            Visibility::Inherited,
        ))
        .id();
    let peak = r.max(g).max(b);
    for (x, z, w, d) in CANOPY.strips {
        let long = w > d;
        let housing = if long {
            Vec3::new(w + 0.060, 0.060, d + 0.057)
        } else {
            Vec3::new(w + 0.061, 0.050, d + 0.38)
        };
        for (size, at, material) in [
            (
                housing,
                Vec3::new(x, housing.y * 0.5 + 0.005, z),
                frame.clone(),
            ),
            (
                Vec3::new(w, 0.005, d),
                Vec3::new(x, 0.0025, z),
                opal.clone(),
            ),
        ] {
            commands.spawn((
                ChildOf(root),
                Mesh3d(cube.clone()),
                MeshMaterial3d(material),
                NotShadowCaster,
                Transform::from_translation(at).with_scale(size),
            ));
        }
        if long {
            for sx in [-0.85, 0.85] {
                let top = ROOM_H - CANOPY.height;
                let h = top - 0.065;
                for (y, size) in [
                    (top - 0.015, Vec3::new(0.072, 0.030, 0.072)),
                    (top - 0.5 * h, Vec3::new(0.006, h, 0.006)),
                    (0.070, Vec3::new(0.022, 0.017, 0.022)),
                ] {
                    commands.spawn((
                        ChildOf(root),
                        Mesh3d(cube.clone()),
                        MeshMaterial3d(frame.clone()),
                        NotShadowCaster,
                        Transform::from_xyz(sx, y, z).with_scale(size),
                    ));
                }
            }
        }
        // The cutoff limits the LTC pass to the playing equipment. Walls
        // and furniture already receive the canopy in their static bake.
        commands.spawn((
            RectLight {
                color: Color::linear_rgb(r / peak, g / peak, b / peak),
                intensity: peak * PI * w * d,
                width: w,
                height: d,
                range: 2.52,
            },
            Transform::from_xyz(x, CANOPY.height, z)
                .with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
        ));
    }
}

pub fn spawn(
    mut commands: Commands,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.insert_resource(DefaultOpaqueRendererMethod::forward());
    commands.insert_resource(ClearColor(Color::srgb_u8(38, 42, 48)));
    commands.insert_resource(GlobalAmbientLight {
        brightness: 0.,
        affects_lightmapped_meshes: false,
        ..default()
    });
    tournament_light(&mut commands, &mut meshes, &mut materials);
    commands.spawn(WorldAssetRoot(
        server.load(GltfAssetLabel::Scene(0).from_asset("studio/gallery.glb")),
    ));
    let color_grading = ColorGrading::with_identical_sections(
        ColorGradingGlobal {
            post_saturation: 1.045,
            ..default()
        },
        ColorGradingSection {
            contrast: 1.003,
            ..default()
        },
    );

    let post_process = (
        Msaa::Sample4,
        Bloom {
            intensity: 0.020,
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

    // A cut from a high orbit to the cue can put the rails beyond the
    // previous view's light clusters. Keep the depth range valid on frame one.
    let mut clusters = ClusterConfig::default();
    if let ClusterConfig::FixedZ { z_config, .. } = &mut clusters {
        z_config.far_z_mode = ClusterFarZMode::Constant(crate::camera::FAR_M);
    }
    commands.spawn((
        Camera3d::default(),
        clusters,
        crate::gt7::Gt7Camera,
        // The single table has few instances. Drawing the visible batches
        // directly saves the per-view GPU binning and indirect argument passes.
        bevy::render::view::NoIndirectDrawing,
        // From behind the cue, the bed covers most of the baked room. Resolve
        // visibility before evaluating lightmaps and multi-light materials.
        DepthPrepass,
        CLUB_EXPOSURE,
        EnvironmentMapLight {
            diffuse_map: server.load(ROOM_DIFFUSE),
            specular_map: server.load(ROOM_SPECULAR),
            intensity: ENVIRONMENT_SCALE,
            ..default()
        },
        post_process,
    ));
}

/// The bake reuses the GLB's second UV set. Keep the timber, plaster and
/// fabric tile size in UV0 independent of the lightmap's chart density.
pub fn finish_gallery(
    mut commands: Commands,
    server: Res<AssetServer>,
    session: Res<billiards_game::Session>,
    catalog: Res<crate::tables::TableCatalog>,
    added: Query<
        (Entity, &GltfMaterialName, &MeshMaterial3d<StandardMaterial>),
        Added<GltfMaterialName>,
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (entity, name, handle) in &added {
        let Some(key) = name.0.strip_prefix("Club_") else {
            continue;
        };
        let mut mat = materials
            .get_mut(&handle.0)
            .expect("loaded gallery material");
        let mut finish = |rgb: [u8; 3], base, normal, orm| {
            mat.base_color = Color::srgb_u8(rgb[0], rgb[1], rgb[2]);
            mat.base_color_texture = Some(surface::tiled_texture(&server, base, true, 8));
            mat.normal_map_texture = Some(surface::tiled_texture(&server, normal, false, 8));
            let packed = surface::tiled_texture(&server, orm, false, 8);
            mat.occlusion_texture = Some(packed.clone());
            mat.metallic_roughness_texture = Some(packed);
            mat.perceptual_roughness = 1.;
        };
        match key {
            "wall" | "dado" => {
                finish(
                    if key == "wall" {
                        [149, 153, 160]
                    } else {
                        [105, 114, 123]
                    },
                    "materials/plaster-color.ktx2",
                    "materials/plaster-normal.ktx2",
                    "materials/plaster-orm.ktx2",
                );
                mat.reflectance = 0.16;
            }
            "floor" | "slat" | "shelf" => {
                let tint = match key {
                    "floor" => [168, 149, 139],
                    "slat" => [165, 148, 128],
                    _ => [154, 124, 108],
                };
                finish(
                    tint,
                    "materials/oak-color.ktx2",
                    "materials/oak-normal.ktx2",
                    "materials/oak-orm.ktx2",
                );
                mat.reflectance = 0.27;
            }
            "seat" | "linen" | "welt" => {
                let tint = match key {
                    "seat" => [159, 171, 173],
                    "welt" => [158, 186, 188],
                    _ => [170, 151, 117],
                };
                finish(
                    tint,
                    "materials/upholstery-color.ktx2",
                    "materials/upholstery-normal.ktx2",
                    "materials/upholstery-orm.ktx2",
                );
                mat.reflectance = 0.15;
            }
            "rug" => {
                finish(
                    [219, 225, 231],
                    "materials/carpet.ktx2",
                    "materials/carpet-normal.ktx2",
                    "materials/carpet-orm.ktx2",
                );
                mat.reflectance = 0.14;
            }
            "bronze" | "brass" | "iron" => {
                mat.perceptual_roughness = if key == "iron" { 0.52 } else { 0.34 };
                mat.metallic = 0.72;
            }
            "opal" => {
                mat.emissive = LinearRgba::rgb(900., 654., 441.);
                mat.emissive_exposure_weight = 1.;
            }
            "glass" => {
                let sky = server.load("materials/club-glass.ktx2");
                mat.emissive_texture = Some(sky);
                mat.emissive = LinearRgba::rgb(780., 780., 780.);
                mat.emissive_exposure_weight = 1.;
                mat.perceptual_roughness = 0.28;
            }
            "print" => {
                mat.base_color = Color::WHITE;
                mat.base_color_texture = Some(server.load("materials/club-print.ktx2"));
                mat.perceptual_roughness = 0.9;
            }
            "ceiling" => {
                commands.entity(entity).insert(Ceiling);
            }
            _ => {}
        }
        // Only the rug's UV island contains baked shadows from the table.
        let mut bake = "studio/gallery-light.png";
        if key == "rug"
            && let Some(set) = catalog.get(&session.setup().table.id)
            && let Some(rug) = set.active().rug_lightmap.as_deref()
        {
            bake = rug;
        }
        mat.lightmap_exposure = 960.;
        commands.entity(entity).insert((
            NotShadowCaster,
            Lightmap {
                image: server
                    .load_builder()
                    .with_settings(|s: &mut ImageLoaderSettings| s.sampler = ImageSampler::linear())
                    .load(bevy::asset::AssetPath::parse(bake)),
                uv_rect: Rect::from_corners(Vec2::ZERO, Vec2::ONE),
                bicubic_sampling: true,
            },
        ));
    }
}

pub(crate) type BelowFixture = (Without<Ceiling>, Without<Fixture>);

pub fn fixture_visibility(
    controls: Res<Controls>,
    replay: Res<crate::replay::Replay>,
    camera: Single<&Transform, With<Camera3d>>,
    cue: Single<(&Transform, &Visibility), (With<crate::scene::Cue>, BelowFixture)>,
    profiles: Query<(&crate::cue::CueSections, &Visibility), BelowFixture>,
    fixture: Single<&mut Visibility, (With<Fixture>, Without<Ceiling>)>,
    mut ceilings: Query<&mut Visibility, (With<Ceiling>, Without<Fixture>)>,
) {
    // Overhead observation can put the lens above the hanging lamp or ceiling.
    // The lights are siblings, so the same illumination is retained in all views.
    let overhead = controls.overhead() && replay.player.is_none();
    let (shaft, visible) = cue.into_inner();
    let high_cue = *visible != Visibility::Hidden
        && profiles.iter().any(|(profile, vis)| {
            let length = profile.pieces.last().unwrap()[0][1];
            *vis != Visibility::Hidden
                && (shaft.translation - shaft.rotation * Vec3::Y * length).y > CANOPY.height - 0.025
        });
    let fixture_vis = if high_cue || overhead || camera.translation.y > CANOPY.height - 0.10 {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    let mut current = fixture.into_inner();
    if *current != fixture_vis {
        *current = fixture_vis;
    }

    let ceiling_vis = if overhead || camera.translation.y > ROOM_H - 0.55 {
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

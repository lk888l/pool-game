use std::{collections::BTreeMap, io, path::Path};

use bevy::{ecs::system::SystemParam, light::NotShadowCaster, prelude::*};
use billiards_domain::{BallRole, TableSpec};
use billiards_game::{Session, SessionPhase};
use billiards_sim::SimState;
use serde::Deserialize;

use crate::{
    controls::Controls,
    occlusion::{BallShade, ContactPatches, PocketMouths},
    shaders::{BaizeMaterial, ResinBallMaterial},
    studio::NoShadowTree,
    surface::{self, Palette},
};

#[derive(Component)]
pub struct BallVisual {
    id: String,
    drop: Option<PocketDrop>,
}

struct PocketDrop {
    started: f64,
    throat: Vec3,
}
#[derive(Component)]
pub struct Cue;

#[derive(Deserialize)]
struct TableSkin {
    cabinet: String,
    reference_m: [f32; 3],
    #[serde(default)]
    feet_xz_m: Vec<[f32; 2]>,
    #[serde(default)]
    floor_shadow: Option<FloorShadow>,
}

#[derive(Deserialize)]
struct FloorShadow {
    image: String,
    size_xz_m: [f32; 2],
}

#[derive(Resource)]
pub struct TableSkins(BTreeMap<String, TableSkin>);

#[derive(SystemParam)]
pub struct TableArt<'w> {
    skins: Res<'w, TableSkins>,
    server: Res<'w, AssetServer>,
    patches: Res<'w, ContactPatches>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    ball_materials: ResMut<'w, Assets<ResinBallMaterial>>,
}

impl TableSkins {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = std::fs::read(path)?;
        let skins: BTreeMap<String, TableSkin> = ron::de::from_bytes(&bytes).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {err}", path.display()),
            )
        })?;
        for (id, skin) in &skins {
            if skin
                .reference_m
                .iter()
                .any(|&size| !size.is_finite() || size <= 0.0)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: invalid model dimensions for {id}", path.display()),
                ));
            }
            if let Some(shadow) = &skin.floor_shadow {
                if shadow
                    .size_xz_m
                    .iter()
                    .any(|&size| !size.is_finite() || size <= 0.0)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{}: invalid floor shadow size for {id}", path.display()),
                    ));
                }
                if !path
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(&shadow.image)
                    .is_file()
                {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!(
                            "{}: missing floor shadow for {id}: {}",
                            path.display(),
                            shadow.image
                        ),
                    ));
                }
            }
            let cabinet = path.parent().unwrap_or(Path::new(".")).join(&skin.cabinet);
            if !cabinet.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "{}: missing cabinet for {id}: {}",
                        path.display(),
                        cabinet.display()
                    ),
                ));
            }
        }
        Ok(Self(skins))
    }
}

pub fn equipment(
    mut commands: Commands,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut baize_materials: ResMut<Assets<BaizeMaterial>>,
    mut ball_materials: ResMut<Assets<ResinBallMaterial>>,
) {
    let palette = Palette::new(
        &server,
        &mut materials,
        &mut baize_materials,
        &mut ball_materials,
    );
    commands.insert_resource(ContactPatches::new(&mut meshes, &mut materials));
    // Local +Y runs from the butt to the tip. The cue origin is the chalked face.
    // Tournament pro cue construction: chalked layered leather tip, ivory ferrule,
    // pro-taper maple shaft, black/chrome joint collar rings, walnut forearm,
    // black Irish-linen grip wrap, walnut butt sleeve, and rubber bumper.
    let cue = commands
        .spawn((Cue, Transform::default(), Visibility::Hidden))
        .id();
    for (start, end, top, bottom, material) in [
        (0.000, 0.0016, 0.0044, 0.0054, &palette.chalk),
        (0.0016, 0.0052, 0.0054, 0.0055, &palette.leather),
        (0.0052, 0.024, 0.0055, 0.0058, &palette.ivory),
        (0.024, 0.745, 0.0058, 0.0104, &palette.maple),
        (0.745, 0.751, 0.0104, 0.0105, &palette.wrap),
        (0.751, 0.756, 0.0105, 0.0106, &palette.chrome),
        (0.756, 0.768, 0.0106, 0.0108, &palette.brass),
        (0.768, 0.773, 0.0108, 0.0109, &palette.chrome),
        (0.773, 0.779, 0.0109, 0.0110, &palette.wrap),
        (0.779, 1.02, 0.0110, 0.0128, &palette.walnut),
        (1.02, 1.32, 0.0128, 0.0146, &palette.wrap),
        (1.32, 1.326, 0.0146, 0.0147, &palette.brass),
        (1.326, 1.425, 0.0147, 0.0153, &palette.walnut),
        (1.425, 1.445, 0.0153, 0.0148, &palette.wrap),
    ] {
        let piece = ConicalFrustum {
            radius_top: top,
            radius_bottom: bottom,
            height: end - start,
        }
        .mesh()
        .resolution(32)
        .build()
        .with_generated_tangents()
        .expect("cue frustum generates tangents");
        commands.spawn((
            ChildOf(cue),
            Mesh3d(meshes.add(piece)),
            MeshMaterial3d(material.clone()),
            Transform::from_xyz(0.0, -(end + start) * 0.5, 0.0),
        ));
    }
    commands.insert_resource(palette);
}

pub fn update_table(
    mut commands: Commands,
    session: Res<Session>,
    mut meshes: ResMut<Assets<Mesh>>,
    palette: Res<Palette>,
    mut art: TableArt,
    mut loaded: Local<Option<(String, Entity)>>,
) {
    let table = &session.setup().table;
    if loaded.as_ref().is_some_and(|(id, _)| id == &table.id) {
        return;
    }
    if let Some((_, entity)) = loaded.take() {
        commands.entity(entity).despawn();
    }
    for handle in std::iter::once(&palette.cue_ball)
        .chain(std::iter::once(&palette.object_ball))
        .chain(palette.extra_balls.iter())
    {
        if let Some(mut mat) = art.ball_materials.get_mut(handle) {
            mat.extension.params.ball_metrics.x = table.height_m;
            mat.extension.params.ball_metrics.y = table.ball_radius_m;
            mat.extension.params.bed_half_extents = Vec2::new(table.length_m, table.width_m) * 0.5;
        }
    }
    let parent = commands
        .spawn((
            Name::new("Billiard table"),
            Transform::default(),
            Visibility::Inherited,
        ))
        .id();
    surface::build_surface(&mut commands, &mut meshes, &palette, parent, table);
    commands.insert_resource(PocketMouths(
        table
            .geometry()
            .pockets
            .iter()
            .map(|p| (p.mouth[0] + p.mouth[1]) * 0.5)
            .collect(),
    ));
    if let Some(skin) = art.skins.0.get(&table.id) {
        let scale = Vec3::new(table.length_m, table.height_m, table.width_m)
            / Vec3::from_array(skin.reference_m);
        commands.spawn((
            ChildOf(parent),
            NoShadowTree,
            WorldAssetRoot(
                art.server
                    .load(GltfAssetLabel::Scene(0).from_asset(skin.cabinet.clone())),
            ),
            Transform::from_scale(scale),
        ));
        if let Some(shadow) = &skin.floor_shadow {
            let [w, d] = shadow.size_xz_m;
            let material = StandardMaterial {
                base_color_texture: Some(art.server.load(shadow.image.clone())),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                ..default()
            };
            commands.spawn((
                ChildOf(parent),
                Name::new("Baked cabinet floor visibility"),
                Mesh3d(meshes.add(Plane3d::default().mesh().size(w * scale.x, d * scale.z))),
                MeshMaterial3d(art.materials.add(material)),
                Transform::from_xyz(0.0, 0.0003, 0.0),
                NotShadowCaster,
            ));
        }
        for &[x, z] in &skin.feet_xz_m {
            commands.spawn((
                ChildOf(parent),
                art.patches.patch(),
                Transform::from_xyz(x * scale.x, 0.0005, z * scale.z).with_scale(Vec3::new(
                    0.18 * scale.x,
                    1.0,
                    0.18 * scale.z,
                )),
            ));
        }
    } else {
        generic_stand(&mut commands, &mut meshes, &palette, parent, table);
    }
    *loaded = Some((table.id.clone(), parent));
}

// A new table ID is playable before an artist supplies its cabinet.
fn generic_stand(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    palette: &Palette,
    parent: Entity,
    table: &TableSpec,
) {
    let cube = meshes.add(
        Cuboid::default()
            .mesh()
            .build()
            .with_generated_tangents()
            .expect("stand cuboid generates tangents"),
    );
    let mut timber = |pos, scale| {
        commands.spawn((
            ChildOf(parent),
            Mesh3d(cube.clone()),
            MeshMaterial3d(palette.walnut.clone()),
            Transform::from_translation(pos).with_scale(scale),
        ));
    };
    let (x, y, z) = (table.length_m, table.height_m, table.width_m);
    timber(Vec3::Y * y * 0.86, Vec3::new(x * 0.94, y * 0.22, z * 0.86));
    for sx in [-1.0, 1.0] {
        for sz in [-1.0, 1.0] {
            timber(
                Vec3::new(sx * x * 0.38, y * 0.38, sz * z * 0.33),
                Vec3::new(0.13, y * 0.76, 0.13),
            );
        }
    }
}

pub fn spawn_balls(
    mut commands: Commands,
    session: Res<Session>,
    palette: Res<Palette>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut practice: Local<Option<(usize, Entity)>>,
    patches: Res<ContactPatches>,
) {
    if practice
        .as_ref()
        .is_some_and(|(index, _)| *index == session.practice_index())
    {
        return;
    }
    if let Some((_, entity)) = practice.take() {
        commands.entity(entity).despawn();
    }
    let parent = commands
        .spawn((
            Name::new("Practice balls"),
            Transform::default(),
            Visibility::Inherited,
        ))
        .id();
    let setup = session.setup();
    let center_y = setup.table.height_m + setup.table.ball_radius_m;
    let sphere = meshes.add(
        Sphere::new(setup.table.ball_radius_m)
            .mesh()
            .uv(96, 64)
            .with_generated_tangents()
            .expect("ball sphere generates tangents"),
    );
    let mut objects =
        std::iter::once(&palette.object_ball).chain(palette.extra_balls.iter().cycle());
    for ball in &setup.practice.balls {
        let material = if ball.role == BallRole::Cue {
            &palette.cue_ball
        } else {
            objects.next().expect("cyclic ball palette")
        };
        commands.spawn((
            ChildOf(parent),
            BallVisual {
                id: ball.id.clone(),
                drop: None,
            },
            Mesh3d(sphere.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_xyz(ball.position.x, center_y, ball.position.z),
        ));
        commands.spawn((
            ChildOf(parent),
            BallShade(ball.id.clone()),
            patches.patch(),
            Transform::from_xyz(
                ball.position.x,
                setup.table.height_m + 0.00024,
                ball.position.z,
            ),
            Visibility::Hidden,
        ));
    }
    *practice = Some((session.practice_index(), parent));
}

pub fn update_balls(
    session: Res<Session>,
    sim: Res<SimState>,
    time: Res<Time>,
    mut balls: Query<(&mut BallVisual, &mut Transform, &mut Visibility)>,
) {
    let table = &session.setup().table;
    let center_y = table.height_m + table.ball_radius_m;
    for (mut visual, mut transform, mut visible) in &mut balls {
        let Some(ball) = sim.balls.get(&visual.id) else {
            continue;
        };
        let p = Vec3::new(ball.position.x, center_y, ball.position.z);
        transform.rotation = Quat::from_array(ball.rotation);
        if ball.pocketed {
            // A pocket fact ends the simulated body. Let the rendered ball pass
            // beneath the lining before hiding it; resetting clears this pose.
            let drop = visual.drop.get_or_insert_with(|| {
                let throat = table
                    .geometry()
                    .pockets
                    .iter()
                    .map(|pocket| {
                        let c = (pocket.capture[0] + pocket.capture[1]) * 0.5;
                        Vec3::new(c.x, center_y, c.z)
                    })
                    .min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)))
                    .unwrap_or(p);
                PocketDrop {
                    started: time.elapsed_secs_f64(),
                    throat,
                }
            });
            let elapsed = (time.elapsed_secs_f64() - drop.started) as f32;
            // 22 cm takes just over 0.21 seconds under gravity.
            let fall = (4.905 * elapsed * elapsed).min(0.22);
            transform.translation = p.lerp(drop.throat, (elapsed / 0.14).min(1.0)) - Vec3::Y * fall;
            *visible = if fall >= 0.22 {
                Visibility::Hidden
            } else {
                Visibility::Visible
            };
        } else {
            visual.drop = None;
            transform.translation = p;
            *visible = Visibility::Visible;
        }
    }
}

pub fn update_view(
    session: Res<Session>,
    controls: Res<Controls>,
    sim: Res<SimState>,
    window: Single<&Window>,
    camera: Single<&mut Transform, (With<Camera3d>, Without<Cue>)>,
    cue: Single<(&mut Transform, &mut Visibility), With<Cue>>,
    mut anchor: Local<Vec3>,
) {
    let setup = session.setup();
    let table = &setup.table;
    let cue_ball = setup
        .practice
        .balls
        .iter()
        .find(|ball| ball.role == BallRole::Cue)
        .expect("validated cue ball");
    let pos = sim
        .balls
        .get(&cue_ball.id)
        .map_or(cue_ball.position, |ball| ball.position);
    let ball = Vec3::new(pos.x, table.height_m + table.ball_radius_m, pos.z);
    let direction = controls.direction();
    let ready = session.phase() == SessionPhase::Ready;
    if ready || *anchor == Vec3::ZERO {
        *anchor = ball;
    }
    let mut camera = camera.into_inner();
    if controls.overview {
        let aspect = (window.width() / window.height().max(1.0)).max(0.2);
        let distance = (table.width_m + 0.42).max((table.length_m + 0.48) / aspect) * 1.40;
        let target = Vec3::Y * table.height_m;
        *camera = Transform::from_translation(target + Vec3::new(0.0, distance, distance * 0.14))
            .looking_at(target, Vec3::Y);
    } else {
        let eye = *anchor - direction * (controls.distance * controls.elevation.cos())
            + Vec3::Y * (controls.distance * controls.elevation.sin());
        *camera = Transform::from_translation(eye).looking_at(*anchor + direction * 0.39, Vec3::Y);
    }
    let (mut cue, mut visible) = cue.into_inner();
    *visible = if ready && !controls.overview {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    let axis = (direction - Vec3::Y * 0.065).normalize();
    cue.translation =
        ball - axis * (table.ball_radius_m + 0.009 + controls.withdrawal().unwrap_or(0.0));
    cue.rotation = Quat::from_rotation_arc(Vec3::Y, axis);
}

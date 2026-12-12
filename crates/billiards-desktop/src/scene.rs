use std::{collections::BTreeMap, io, path::Path};

use bevy::{camera::ScalingMode, ecs::system::SystemParam, light::NotShadowCaster, prelude::*};
use billiards_domain::{BallRole, TableSpec};
use billiards_game::{Session, SessionPhase};
use billiards_sim::{BallState, SimState};
use serde::Deserialize;

use crate::{
    controls::{Controls, Zoom},
    occlusion::{BallShade, ContactPatches, PocketMouths},
    shaders::{BaizeMaterial, ResinBallMaterial},
    studio::NoShadowTree,
    surface::{self, Palette},
};

#[derive(Component)]
pub struct BallVisual {
    id: String,
    drop: Option<PocketDrop>,
    start: Vec3,
    initial: Quat,
    number: usize,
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
    mut images: ResMut<Assets<Image>>,
) {
    let palette = Palette::new(
        &server,
        &mut materials,
        &mut baize_materials,
        &mut ball_materials,
        images.add(crate::ball_set::numbers()),
    );
    commands.insert_resource(ContactPatches::new(&mut meshes, &mut materials));
    let root = commands
        .spawn((Cue, Transform::default(), Visibility::Hidden))
        .id();
    crate::cue::spawn(
        &mut commands,
        root,
        &palette,
        &mut meshes,
        &mut materials,
        &mut images,
    );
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
    for handle in &palette.balls {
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
    mut materials: ResMut<Assets<ResinBallMaterial>>,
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
    let mut ordinal = 0;
    let mut used = [false; 16];
    for ball in &setup.practice.balls {
        let number = crate::ball_set::number(ball.role, &ball.id, ordinal);
        ordinal += usize::from(ball.role == BallRole::Object);
        let mut material = palette.balls[number].clone();
        if std::mem::replace(&mut used[number], true) {
            // A custom practice can use the same number twice. Its balls
            // still require independent reflection uniforms.
            let duplicate = materials.get(&material).expect("ball material").clone();
            material = materials.add(duplicate);
        }
        let initial = if number == 0 {
            Quat::from_rotation_z(0.42) * Quat::from_rotation_y(std::f32::consts::FRAC_PI_4)
        } else if setup.practice.balls.len() <= 2 {
            Quat::from_rotation_z(-0.22)
        } else {
            // Vary the stripe axes at rest. During play the physical rotation
            // multiplies this pose, so markings never track the camera.
            let n = number as f32;
            let (azimuth, tilt) = match number {
                3 | 4 | 8 | 10 | 11 | 12 => {
                    (0.46 * (n * 1.37).sin(), -0.58 + 0.21 * (n * 1.9).sin())
                }
                _ => (n * 1.39, n * 0.37),
            };
            Quat::from_euler(EulerRot::YZX, azimuth, tilt, n * 0.71)
        };
        let start = Vec3::new(ball.position.x, center_y, ball.position.z);
        let entity = commands
            .spawn((
                ChildOf(parent),
                BallVisual {
                    id: ball.id.clone(),
                    drop: None,
                    start,
                    initial,
                    number,
                },
                Mesh3d(sphere.clone()),
                MeshMaterial3d(material),
                Transform::from_translation(start),
            ))
            .id();
        commands.spawn((
            ChildOf(parent),
            BallShade(entity),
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

/// Render at a constant offset of one fixed tick. Sampling both ends of the
/// step avoids extrapolating the cue ball through a cushion on a fast rebound.
fn sample_pose(ball: &BallState, y: f32, alpha: f32) -> (Vec3, Quat) {
    let p = ball.position;
    let q = Quat::from_array(ball.rotation);
    if ball.pocketed || alpha >= 1.0 {
        return (Vec3::new(p.x, y, p.z), q);
    }
    let prev = ball.previous_position;
    let pos = prev + (p - prev) * alpha;
    let rot = Quat::from_array(ball.previous_rotation).slerp(q, alpha);
    (Vec3::new(pos.x, y, pos.z), rot)
}

pub fn update_balls(
    session: Res<Session>,
    sim: Res<SimState>,
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    mut balls: Query<(&mut BallVisual, &mut Transform, &mut Visibility)>,
) {
    let table = &session.setup().table;
    let center_y = table.height_m + table.ball_radius_m;
    let alpha = if sim.moving {
        fixed.overstep_fraction()
    } else {
        1.0
    };
    for (mut visual, mut transform, mut visible) in &mut balls {
        if session.reset_pending() {
            visual.drop = None;
            transform.translation = visual.start;
            transform.rotation = visual.initial;
            *visible = Visibility::Visible;
            continue;
        }
        let Some(ball) = sim.balls.get(&visual.id) else {
            continue;
        };
        let (p, rotation) = sample_pose(ball, center_y, alpha);
        transform.rotation = rotation * visual.initial;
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

/// Update only the four closest silhouettes within six radii. Updating a
/// material every idle frame would unnecessarily rebuild its GPU bind group.
pub fn update_reflections(
    session: Res<Session>,
    balls: Query<(&BallVisual, &Transform, &MeshMaterial3d<ResinBallMaterial>)>,
    mut materials: ResMut<Assets<ResinBallMaterial>>,
    mut neighbours: Local<Vec<(f32, Vec3, usize)>>,
) {
    let radius = session.setup().table.ball_radius_m;
    for (ball, pose, material) in &balls {
        neighbours.clear();
        for (other, other_pose, _) in &balls {
            if other.drop.is_some() || other.id == ball.id {
                continue;
            }
            let distance = pose.translation.distance_squared(other_pose.translation);
            if distance < (6.0 * radius).powi(2) {
                neighbours.push((distance, other_pose.translation, other.number));
            }
        }
        neighbours.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut nearby = [Vec4::ZERO; 4];
        let mut pigments = [Vec4::ZERO; 4];
        for (i, &(_, center, n)) in neighbours.iter().take(4).enumerate() {
            nearby[i] = center.extend(radius);
            let mut tint = crate::ball_set::color(n).to_linear().to_vec3();
            if n > 8 {
                tint = tint.lerp(Vec3::ONE, 0.32);
            }
            pigments[i] = tint.extend(1.);
        }
        if let Some(mat) = materials.get(&material.0)
            && (mat.extension.params.nearby != nearby || mat.extension.params.pigments != pigments)
            && let Some(mut mat) = materials.get_mut(&material.0)
        {
            mat.extension.params.nearby = nearby;
            mat.extension.params.pigments = pigments;
        }
    }
}

// Perspective screen distances are proportional to the tangent of the angle.
fn zoom_angle(angle: f32, zoom: f32) -> f32 {
    (angle.tan() / zoom).atan()
}

fn view_projection(table: &TableSpec, overview: bool, zoom: f32) -> Projection {
    const NEAR_M: f32 = 0.035;
    const FAR_M: f32 = 22.0;
    if overview {
        // Fit the timber, not just the playing bed. AutoMin adds space on the
        // non-limiting axis when the viewport changes, without stretching it.
        // The two-line HUD cards above need more clearance than the hint below.
        const TOP: f32 = 0.085;
        const BOTTOM: f32 = 0.055;
        let frame = surface::outer_rail_size(table) / Vec2::new(0.90, 1.0 - TOP - BOTTOM);
        Projection::Orthographic(OrthographicProjection {
            viewport_origin: Vec2::new(0.5, (1.0 - TOP + BOTTOM) * 0.5),
            scaling_mode: ScalingMode::AutoMin {
                min_width: frame.x,
                min_height: frame.y,
            },
            near: NEAR_M,
            far: FAR_M,
            ..OrthographicProjection::default_3d()
        })
    } else {
        Projection::Perspective(PerspectiveProjection {
            fov: 2.0 * zoom_angle(31.5_f32.to_radians() * 0.5, zoom),
            near: NEAR_M,
            far: FAR_M,
            ..default()
        })
    }
}

fn view_pose(table: &TableSpec, anchor: Vec3, controls: &Controls, zoom: f32) -> Transform {
    if controls.overview {
        return Transform::from_xyz(0.0, table.height_m + 2.0, 0.0)
            .looking_to(Vec3::NEG_Y, Vec3::NEG_Z);
    }
    let direction = controls.direction();
    let (rise, run) = controls.elevation.sin_cos();
    let eye = anchor + (Vec3::Y * rise - direction * run) * controls.distance;
    // Keep the viewing angle when widening the field so more of the near
    // cloth comes into view. When magnifying, keep the cue ball in frame.
    let offset = zoom_angle((controls.elevation * 0.65).min(0.135), zoom.max(1.0));
    let (s, c) = (controls.elevation - offset).sin_cos();
    Transform::from_translation(eye).looking_to(direction * c - Vec3::Y * s, Vec3::Y)
}

type PlayerCamera = (With<Camera3d>, Without<Cue>);

#[derive(Default)]
pub struct ViewState {
    anchor: Vec3,
    projection: Option<(bool, u64)>,
    zoom_progress: f32,
    strike_time: Option<f64>,
}

impl ViewState {
    fn advance_zoom(&mut self, zoom: Zoom, dt: f32) -> f32 {
        const ZOOM_SECONDS: f32 = 0.16;
        let target = match zoom {
            Zoom::Wide => -1.0,
            Zoom::Normal => 0.0,
            Zoom::Close => 1.0,
        };
        let step = dt / ZOOM_SECONDS;
        self.zoom_progress += (target - self.zoom_progress).clamp(-step, step);
        let t = self.zoom_progress.abs();
        let scale = 1.0 + t * t * (3.0 - 2.0 * t);
        if self.zoom_progress < 0.0 {
            scale.recip()
        } else {
            scale
        }
    }
}

// The cue coasts a short distance past its original point of contact, then
// returns towards the bridge. This animation never applies a second impulse.
fn follow_through(elapsed: f32, speed: f32) -> Option<f32> {
    if elapsed >= 0.48 {
        return None;
    }
    let release = (elapsed / 0.11).clamp(0., 1.);
    let pull = ((elapsed - 0.18) / 0.30).clamp(0., 1.);
    let reach = (speed * 0.038).min(0.105);
    Some(reach * release * (2. - release) - 0.62 * pull * pull * (3. - 2. * pull))
}

/// Keep the tip behind a cue ball that has checked up against a nearby object.
fn limit_advance(advance: f32, anchor: Vec3, dir: Vec3, radius: f32, sim: &SimState) -> f32 {
    let mut limit = advance;
    for state in sim.balls.values().filter(|b| !b.pocketed) {
        for at in [state.previous_position, state.position] {
            let delta = Vec3::new(at.x - anchor.x, 0., at.z - anchor.z);
            let along = delta.dot(dir);
            let side_sq = (delta - dir * along).length_squared();
            let reach_sq = (radius + 0.004).powi(2) - side_sq;
            if along >= 0.0 && reach_sq > 0.0 {
                limit = limit.min((along + radius - reach_sq.sqrt()).max(0.));
            }
        }
    }
    limit
}

pub fn update_view(
    session: Res<Session>,
    controls: Res<Controls>,
    sim: Res<SimState>,
    time: Res<Time>,
    camera: Single<(&mut Transform, &mut Projection), PlayerCamera>,
    cue: Single<(&mut Transform, &mut Visibility), With<Cue>>,
    mut state: Local<ViewState>,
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
        .filter(|_| !session.reset_pending())
        .map_or(cue_ball.position, |ball| ball.position);
    let ball = Vec3::new(pos.x, table.height_m + table.ball_radius_m, pos.z);
    let ready = session.phase() == SessionPhase::Ready;
    if ready || state.anchor == Vec3::ZERO {
        state.anchor = ball;
    }
    let (mut camera, mut projection) = camera.into_inner();
    let view = (controls.overview, session.generation());
    let previous_zoom = state.zoom_progress;
    let zoom = state.advance_zoom(controls.zoom, time.delta_secs());
    if state.projection != Some(view) || state.zoom_progress != previous_zoom {
        *projection = view_projection(table, controls.overview, zoom);
        state.projection = Some(view);
    }
    *camera = view_pose(table, state.anchor, &controls, zoom);
    let (mut cue, mut visible) = cue.into_inner();
    let dir = controls.direction();
    let advance = if session.phase() == SessionPhase::InMotion {
        let now = time.elapsed_secs_f64();
        let elapsed = (now - *state.strike_time.get_or_insert(now)) as f32;
        controls
            .last_speed
            .and_then(|speed| follow_through(elapsed, speed))
            .map(|s| limit_advance(s, state.anchor, dir, table.ball_radius_m, &sim))
    } else {
        state.strike_time = None;
        ready.then(|| -0.009 - controls.withdrawal().unwrap_or(0.0))
    };
    *visible = if advance.is_some() && !controls.overview {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    let axis = (dir - Vec3::Y * 0.065).normalize();
    cue.translation = state.anchor - axis * (table.ball_radius_m - advance.unwrap_or_default());
    let side = Vec3::Y.cross(axis).normalize();
    cue.rotation = Quat::from_mat3(&Mat3::from_cols(axis.cross(side), axis, side));
}

#[cfg(test)]
mod view_tests {
    use super::*;

    fn table() -> TableSpec {
        ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap()
    }

    #[test]
    fn rolling_pose_is_interpolated_without_extrapolating_past_a_cushion_or_pocket() {
        let mut ball = BallState {
            previous_position: billiards_domain::Point::new(1.22, 0.),
            position: billiards_domain::Point::new(1.24, 0.),
            previous_rotation: Quat::IDENTITY.to_array(),
            previous_velocity: billiards_domain::Point::new(4.8, 0.),
            rotation: Quat::from_rotation_z(-0.70).to_array(),
            velocity: billiards_domain::Point::new(-2.9, 0.),
            angular_velocity: [0.; 3],
            pocketed: false,
        };
        let (p, q) = sample_pose(&ball, 0.83, 0.5);
        assert!(p.abs_diff_eq(Vec3::new(1.23, 0.83, 0.), 1e-6));
        assert!(q.abs_diff_eq(Quat::from_rotation_z(-0.35), 1e-6));
        ball.pocketed = true;
        assert_eq!(sample_pose(&ball, 0.83, 0.1), sample_pose(&ball, 0.83, 1.0));
    }

    #[test]
    fn follow_through_uses_speed_and_cannot_push_through_a_checked_ball() {
        assert_eq!(follow_through(0., 4.5), Some(0.));
        let hard = follow_through(0.12, 4.5).unwrap();
        assert!(hard > follow_through(0.12, 1.0).unwrap());
        assert!(follow_through(0.40, 4.5).unwrap() < 0.);
        assert!(follow_through(0.50, 4.5).is_none());
        let mut sim = SimState::default();
        sim.balls.insert(
            "cue".into(),
            BallState {
                previous_position: billiards_domain::Point::new(0.012, 0.),
                position: billiards_domain::Point::new(0.014, 0.),
                previous_rotation: Quat::IDENTITY.to_array(),
                previous_velocity: billiards_domain::Point::default(),
                rotation: Quat::IDENTITY.to_array(),
                velocity: billiards_domain::Point::default(),
                angular_velocity: [0.; 3],
                pocketed: false,
            },
        );
        let stop = limit_advance(hard, Vec3::ZERO, Vec3::X, table().ball_radius_m, &sim);
        assert!((0.0..=0.012).contains(&stop));
        assert_eq!(
            limit_advance(hard, Vec3::ZERO, Vec3::NEG_X, table().ball_radius_m, &sim),
            hard
        );
    }

    fn clip_from_world(
        table: &TableSpec,
        ball: Vec3,
        controls: &Controls,
        viewport: Vec2,
        zoom: f32,
    ) -> Mat4 {
        let mut projection = view_projection(table, controls.overview, zoom);
        projection.update(viewport.x, viewport.y);
        projection.get_clip_from_view()
            * view_pose(table, ball, controls, zoom).to_matrix().inverse()
    }

    #[test]
    fn default_address_frames_the_ball_and_far_rail() {
        let table = table();
        let mut controls = Controls::default();
        let viewport = Vec2::new(1920.0, 1080.0);
        let ball = Vec3::new(
            -table.length_m / 4.0,
            table.height_m + table.ball_radius_m,
            0.0,
        );
        let clip = clip_from_world(&table, ball, &controls, viewport, 1.0);
        let center = clip.project_point3(ball);
        let edge = clip.project_point3(ball + Vec3::Z * table.ball_radius_m);
        let ball_diameter_in_frame_heights = (edge.x - center.x).abs() * viewport.x / viewport.y;
        assert!((0.11..0.13).contains(&ball_diameter_in_frame_heights));
        assert!((-0.55..-0.1).contains(&center.y));
        for z in [-table.width_m / 2.0, table.width_m / 2.0] {
            let far = clip.project_point3(Vec3::new(table.length_m / 2.0, ball.y, z));
            assert!(far.x.abs() < 1.0 && (center.y..1.0).contains(&far.y));
        }
        for distance in [0.55, 2.60] {
            controls.distance = distance;
            for zoom in [1.0, 1.5, 2.0] {
                let frame = clip_from_world(&table, ball, &controls, viewport, zoom);
                assert!((frame.project_point3(ball).y - center.y).abs() < 1e-5);
                assert!(frame.project_point3(ball - Vec3::Y * table.ball_radius_m).y > -1.0);
            }
        }
    }

    #[test]
    fn zoom_changes_scale_in_both_directions_and_restores_the_original_framing() {
        let mut state = ViewState::default();
        let table = table();
        let controls = Controls::default();
        let viewport = Vec2::new(1920.0, 1080.0);
        let frame = |zoom| clip_from_world(&table, Vec3::ZERO, &controls, viewport, zoom);
        let edge = Vec3::Z * table.ball_radius_m;
        let normal = frame(1.0);
        for (mode, expected) in [(Zoom::Wide, 0.5_f32), (Zoom::Close, 2.0)] {
            let halfway = state.advance_zoom(mode, 0.08);
            assert!(halfway > expected.min(1.0) && halfway < expected.max(1.0));
            let zoomed = frame(state.advance_zoom(mode, 0.08));
            let scale = zoomed.project_point3(edge).x / normal.project_point3(edge).x;
            assert!((scale - expected).abs() < 0.02);
            assert_eq!(state.advance_zoom(Zoom::Normal, 0.08), halfway);
            assert_eq!(frame(state.advance_zoom(Zoom::Normal, 0.08)), normal);
        }
    }

    #[test]
    fn wide_view_shows_both_side_rails_at_the_cue_ball() {
        let table = table();
        let controls = Controls::default();
        let viewport = Vec2::new(1920.0, 1080.0);
        let normal = clip_from_world(&table, Vec3::ZERO, &controls, viewport, 1.0);
        let wide = clip_from_world(&table, Vec3::ZERO, &controls, viewport, 0.5);
        for z in [-table.width_m / 2.0, table.width_m / 2.0] {
            let rail = Vec3::Z * z;
            assert!(normal.project_point3(rail).x.abs() > 1.0);
            assert!(wide.project_point3(rail).truncate().abs().max_element() < 1.0);
        }
    }

    #[test]
    fn overview_fits_the_outer_rails_at_one_scale_on_both_axes() {
        let mut table = table();
        let mut controls = Controls::default();
        controls.overview = true;
        for length in [table.length_m, 3.1] {
            table.length_m = length;
            let outer = surface::outer_rail_size(&table);
            for (w, h) in [
                (1920.0, 1080.0),
                (1024.0, 768.0),
                (3440.0, 1440.0),
                (720.0, 1280.0),
            ] {
                let viewport = Vec2::new(w, h);
                let clip = clip_from_world(&table, Vec3::ZERO, &controls, viewport, 1.0);
                let corner = Vec3::new(outer.x / 2.0, table.height_m, -outer.y / 2.0);
                let top_right = clip.project_point3(corner).truncate();
                let bottom_left = clip
                    .project_point3(Vec3::new(-corner.x, corner.y, -corner.z))
                    .truncate();
                assert!(top_right.max_element() < 1.0 && bottom_left.min_element() > -1.0);
                let coverage = (top_right - bottom_left) * 0.5;
                assert!(
                    coverage.min_element() > 0.0 && (0.85..0.91).contains(&coverage.max_element())
                );
                let px_per_m = coverage * viewport / outer;
                assert!((px_per_m.x / px_per_m.y - 1.0).abs() < 1e-5);
                let at_ball_height = clip.project_point3(corner + Vec3::Y * table.ball_radius_m);
                assert!((at_ball_height.truncate() - top_right).length() < 1e-5);
            }
        }
    }
}

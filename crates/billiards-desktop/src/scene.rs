use std::{collections::BTreeMap, io, path::Path};

use bevy::{camera::ScalingMode, ecs::system::SystemParam, light::NotShadowCaster, prelude::*};
use billiards_domain::{BallRole, CUE_SLOPE, CueTipOffset, TableSpec};
use billiards_game::{Session, SessionPhase};
use billiards_sim::SimState;
use serde::Deserialize;

use crate::{
    controls::Controls,
    occlusion::ContactPatches,
    replay::Replay,
    settings::{CueKind, Settings},
    shaders::{BaizeMaterial, ResinBallMaterial},
    surface::{self, Palette},
    table_light::TableLight,
};

#[derive(Component)]
pub struct BallVisual {
    id: String,
    initial: Quat,
    pub(crate) number: usize,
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
    (mut baize_materials, mut ball_materials): (
        ResMut<Assets<BaizeMaterial>>,
        ResMut<Assets<ResinBallMaterial>>,
    ),
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<bevy::render::storage::ShaderBuffer>>,
) {
    let scene = TableLight::new(&mut buffers);
    let palette = Palette::new(
        &server,
        &mut materials,
        &mut baize_materials,
        &mut ball_materials,
        images.add(crate::ball_set::numbers()),
        scene.0.clone(),
    );
    commands.insert_resource(scene);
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
    let parent = commands
        .spawn((
            Name::new("Billiard table"),
            Transform::default(),
            Visibility::Inherited,
        ))
        .id();
    surface::build_surface(&mut commands, &mut meshes, &palette, parent, table);
    if let Some(skin) = art.skins.0.get(&table.id) {
        let scale = Vec3::new(table.length_m, table.height_m, table.width_m)
            / Vec3::from_array(skin.reference_m);
        commands.spawn((
            ChildOf(parent),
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
    for ball in &setup.practice.balls {
        let number = crate::ball_set::number(ball.role, &ball.id, ordinal);
        ordinal += usize::from(ball.role == BallRole::Object);
        let material = palette.balls[number].clone();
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
        commands.spawn((
            ChildOf(parent),
            BallVisual {
                id: ball.id.clone(),
                initial,
                number,
            },
            Mesh3d(sphere.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(start),
        ));
    }
    *practice = Some((session.practice_index(), parent));
}

/// Render at a constant offset of one fixed tick. Sampling both ends of the
/// step avoids extrapolating the cue ball through a cushion on a fast rebound.
pub fn update_balls(
    session: Res<Session>,
    controls: Res<Controls>,
    sim: Res<SimState>,
    replay: Res<Replay>,
    fixed: Res<Time<Fixed>>,
    mut balls: Query<(&BallVisual, &mut Transform, &mut Visibility)>,
) {
    let table = &session.setup().table;
    let alpha = if sim.moving {
        fixed.overstep_fraction()
    } else {
        1.
    };
    for (visual, mut transform, mut visible) in &mut balls {
        let pose = if session.reset_pending() {
            // A re-rack can change both the positions and the active set
            // before the first physics tick. Keep all meshes for replay.
            session
                .setup()
                .practice
                .balls
                .iter()
                .find(|b| b.id == visual.id)
                .map(|b| {
                    (
                        Vec3::new(
                            b.position.x,
                            table.height_m + table.ball_radius_m,
                            b.position.z,
                        ),
                        visual.initial,
                    )
                })
        } else if let Some((clip, player)) = replay.active() {
            clip.pose(&visual.id, player.time).map(|pose| {
                (
                    pose.position + Vec3::Y * table.height_m,
                    pose.rotation * visual.initial,
                )
            })
        } else if let Some(at) = controls.preview(&visual.id) {
            let rotation = sim
                .balls
                .get(&visual.id)
                .map_or(Quat::IDENTITY, |b| Quat::from_array(b.rotation));
            Some((
                Vec3::new(at.x, table.height_m + table.ball_radius_m, at.z),
                rotation * visual.initial,
            ))
        } else {
            sim.poses(&visual.id).map(|[a, b]| {
                let pose = a.interpolate(b, alpha);
                (
                    pose.position + Vec3::Y * table.height_m,
                    pose.rotation * visual.initial,
                )
            })
        };
        if let Some((position, rotation)) = pose {
            transform.translation = position;
            transform.rotation = rotation;
            visible.set_if_neq(Visibility::Visible);
        } else {
            visible.set_if_neq(Visibility::Hidden);
        }
    }
}

const NEAR_M: f32 = 0.035;

#[derive(Clone, Copy, PartialEq)]
enum Lens {
    Overview,
    Cue { fov: f32, near: f32 },
}

fn view_projection(table: &TableSpec, lens: Lens) -> Projection {
    const FAR_M: f32 = 22.0;
    // Use Bevy's general matrix path for both of its stock lenses. This shares
    // the mesh and depth pipelines across the two views. With separate lens
    // specializations, the first O during a shot could show just the balls
    // while the orthographic cloth and room shaders were still compiling.
    if let Lens::Cue { fov, near } = lens {
        Projection::custom(PerspectiveProjection {
            fov,
            near,
            far: FAR_M,
            ..default()
        })
    } else {
        // Fit the timber, not just the playing bed. AutoMin adds space on the
        // non-limiting axis when the viewport changes, without stretching it.
        // Leave room for both the two-line status cards and the rack buttons.
        const TOP: f32 = 0.078;
        const BOTTOM: f32 = 0.071;
        let frame = surface::outer_rail_size(table) / Vec2::new(0.90, 1.0 - TOP - BOTTOM);
        Projection::custom(OrthographicProjection {
            viewport_origin: Vec2::new(0.5, (1.0 - TOP + BOTTOM) * 0.5),
            scaling_mode: ScalingMode::AutoMin {
                min_width: frame.x,
                min_height: frame.y,
            },
            near: NEAR_M,
            far: FAR_M,
            ..OrthographicProjection::default_3d()
        })
    }
}

fn camera_view(table: &TableSpec, anchor: Vec3, controls: &Controls) -> (Transform, Lens) {
    if controls.overview {
        let pose = Transform::from_xyz(0.0, table.height_m + 2.0, 0.0)
            .looking_to(Vec3::NEG_Y, Vec3::NEG_Z);
        return (pose, Lens::Overview);
    }
    // Below 1x, back away along the line to the cue ball with a normal
    // lens (about 43° horizontal at 16:9). Above 1x, magnify from the
    // same position so distant targets grow along with the cue ball.
    const NORMAL_FOV: f32 = 25.0_f32.to_radians();
    let distance = controls.distance / controls.zoom.min(1.0);
    let tan_half_fov = (NORMAL_FOV * 0.5).tan() / controls.zoom.max(1.0);
    let fov = 2.0 * tan_half_fov.atan();
    let direction = controls.direction();
    let (rise, run) = controls.elevation.sin_cos();
    let eye = anchor + (Vec3::Y * rise - direction * run) * distance;
    // Keep the full break stroke in the default frame without moving the
    // camera during the backswing or when switching between cues.
    let below_center = (controls.elevation * 0.85).min(0.47) * controls.zoom.min(1.0);
    let offset = (below_center * tan_half_fov).atan();
    let (s, c) = (controls.elevation - offset).sin_cos();
    let forward = direction * c - Vec3::Y * s;
    let pose = Transform::from_translation(eye).looking_to(forward, Vec3::Y);

    // At maximum pullback the eye can pass through a wall. Clip the room
    // behind the player, leaving space for the full backswing and all rails
    // even when aiming out from the opposite end of the table.
    let center_depth = (Vec3::Y * anchor.y - eye).dot(forward);
    let table_radius = surface::outer_rail_size(table).length() * 0.5 + table.ball_radius_m;
    let near = (distance - 2.0)
        .min(center_depth - table_radius)
        .max(NEAR_M);
    (pose, Lens::Cue { fov, near })
}

type PlayerCamera = (With<Camera3d>, Without<Cue>);

#[derive(Default)]
pub struct ViewState {
    anchor: Vec3,
    projection: Option<(u64, Lens)>,
    strike_time: Option<f64>,
}

// The cue coasts a short distance past its original point of contact, then
// returns towards the bridge. This animation never applies a second impulse.
fn follow_through(elapsed: f32, speed: f32) -> Option<f32> {
    if elapsed >= 0.48 {
        return None;
    }
    // The stick keeps about 0.45 times the ball speed after a centre
    // strike (cue/ball mass ratio ~3.4). Brake it to rest over the follow
    // through, shortening the braking time a little for faster strokes.
    let braking_time = 0.12 / (1. + 0.035 * speed);
    let release = (elapsed / braking_time).clamp(0., 1.);
    let pull = ((elapsed - 0.18) / 0.30).clamp(0., 1.);
    let reach = 0.5 * (0.45 * speed) * braking_time;
    Some(reach * release * (2. - release) - 0.62 * pull * pull * (3. - 2. * pull))
}

struct CueLine {
    axis: Vec3,
    /// Offset from the original ball centre to the centre of the rounded
    /// chalk cap at contact. The cue model's origin is the apex of that cap.
    crown: Vec3,
    radius: f32,
    kind: CueKind,
}

impl CueLine {
    fn new(dir: Vec3, radius: f32, tip: CueTipOffset, kind: CueKind) -> Self {
        let axis = (dir - Vec3::Y * CUE_SLOPE).normalize();
        let right = dir.cross(Vec3::Y);
        let up = right.cross(axis);
        let depth = (1. - tip.side * tip.side - tip.height * tip.height).sqrt();
        let normal = right * tip.side + up * tip.height - axis * depth;
        Self {
            axis,
            crown: normal * (radius + kind.crown_radius()),
            radius,
            kind,
        }
    }

    fn apex(&self, advance: f32) -> Vec3 {
        self.crown + self.axis * (self.kind.crown_radius() + advance)
    }

    /// Sweep the rounded tip down its actual offset line, testing both ends
    /// of the rendered interpolation interval. A draw can push the limit back
    /// past zero before the player starts withdrawing the cue.
    fn limit_advance(&self, advance: f32, anchor: Vec3, sim: &SimState, cue_id: &str) -> f32 {
        let centers = sim
            .balls
            .iter()
            .filter(|(_, b)| !b.pocketed)
            .flat_map(|(id, state)| {
                [state.previous_position, state.position].map(|at| {
                    (
                        id == cue_id,
                        Vec3::new(at.x - anchor.x, 0., at.z - anchor.z),
                    )
                })
            });
        self.limit(advance, centers)
    }

    fn limit(&self, advance: f32, centers: impl Iterator<Item = (bool, Vec3)>) -> f32 {
        let clearance = self.radius + self.apex(0.).y - self.kind.tip_mm() * 0.0005;
        let mut limit = advance.min(clearance / -self.axis.y);
        let reach = self.radius + self.kind.crown_radius();
        for (cue, center) in centers {
            if !cue && center.dot(self.axis) < 0. {
                continue;
            }
            let delta = center - self.crown;
            let along = delta.dot(self.axis);
            let depth_sq = reach * reach - (delta - self.axis * along).length_squared();
            if depth_sq > 0. {
                limit = limit.min(along - depth_sq.sqrt());
            }
        }
        limit
    }
}

pub fn update_view(
    session: Res<Session>,
    (controls, settings): (Res<Controls>, Res<Settings>),
    (replay, sim): (Res<Replay>, Res<SimState>),
    time: Res<Time>,
    camera: Single<(&mut Transform, &mut Projection, &Camera), PlayerCamera>,
    cue: Single<(&mut Transform, &mut Visibility), With<Cue>>,
    mut state: Local<ViewState>,
) {
    let setup = session.setup();
    let table = &setup.table;
    let cue_ball = setup.practice.cue_ball();
    let pos = controls.preview(&cue_ball.id).unwrap_or_else(|| {
        sim.balls
            .get(&cue_ball.id)
            .filter(|_| !session.reset_pending())
            .map_or(cue_ball.position, |ball| ball.position)
    });
    let ball = Vec3::new(pos.x, table.height_m + table.ball_radius_m, pos.z);
    let ready = session.phase() == SessionPhase::Ready;
    if ready || state.anchor == Vec3::ZERO {
        state.anchor = ball;
    }
    let (mut camera, mut projection, viewport) = camera.into_inner();
    let free_camera = replay
        .active()
        .map(|(_, player)| &player.camera)
        .or(controls.observer.as_ref());
    let (pose, lens) = if let Some(view) = free_camera {
        (
            view.pose(),
            Lens::Cue {
                fov: view.fov(
                    viewport
                        .logical_viewport_size()
                        .map_or(16. / 9., |s| s.x / s.y.max(1.)),
                ),
                near: 0.008,
            },
        )
    } else {
        camera_view(table, state.anchor, &controls)
    };
    *camera = pose;
    let view = (session.generation(), lens);
    if state.projection != Some(view) {
        *projection = view_projection(table, lens);
        state.projection = Some(view);
    }
    let (mut cue, mut visible) = cue.into_inner();
    let moving = session.phase() == SessionPhase::InMotion;
    let tip = if moving {
        controls.last_shot.map(|shot| shot.tip).unwrap_or_default()
    } else {
        controls.tip()
    };
    let mut anchor = state.anchor;
    let mut line = CueLine::new(
        controls.direction(),
        table.ball_radius_m,
        tip,
        settings.cue(),
    );
    let advance = if let Some((clip, player)) = replay.active() {
        let shot = clip.shot;
        anchor = clip.anchor;
        let dir = Vec3::new(shot.direction.x, 0., shot.direction.z);
        line = CueLine::new(dir, table.ball_radius_m, shot.tip, clip.cue);
        let elapsed = (player.time - clip.strike_time()) as f32;
        if elapsed < 0. {
            Some(-clip.cue_gap(player.time))
        } else {
            follow_through(elapsed, shot.speed_mps).map(|s| {
                let centers = clip
                    .centers(player.time)
                    .map(|(id, p)| (id == cue_ball.id, p + Vec3::Y * table.height_m - anchor));
                line.limit(s, centers)
            })
        }
    } else if moving {
        let now = time.elapsed_secs_f64();
        let elapsed = (now - *state.strike_time.get_or_insert(now)) as f32;
        controls
            .last_shot
            .and_then(|shot| follow_through(elapsed, shot.speed_mps))
            .map(|s| line.limit_advance(s, state.anchor, &sim, &cue_ball.id))
    } else {
        state.strike_time = None;
        ready.then(|| -0.009 - controls.withdrawal().unwrap_or(0.0))
    };
    *visible = if advance.is_some()
        && (replay.player.is_some() || (!controls.overhead() && controls.placement.is_none()))
    {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    let axis = line.axis;
    cue.translation = anchor + line.apex(advance.unwrap_or_default());
    let side = Vec3::Y.cross(axis).normalize();
    cue.rotation = Quat::from_mat3(&Mat3::from_cols(axis.cross(side), axis, side));
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use billiards_sim::BallState;

    fn table() -> TableSpec {
        ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap()
    }

    #[test]
    fn the_rounded_crown_is_tangent_to_the_same_selected_point_for_every_cue() {
        let radius = table().ball_radius_m;
        for kind in CueKind::ALL {
            for dir in [Vec3::X, Vec3::Z, Vec3::new(-0.8, 0., -0.6)] {
                let right = dir.cross(Vec3::Y);
                for (side, height) in [(0., 0.), (0.3, 0.4), (-0.4, -0.3), (0., -0.5)] {
                    let line = CueLine::new(dir, radius, CueTipOffset { side, height }, kind);
                    let normal = line.crown.normalize();
                    let contact = normal * radius;
                    assert!((normal.dot(right) - side).abs() < 1e-6);
                    assert!((normal.dot(right.cross(line.axis)) - height).abs() < 1e-6);
                    assert!((line.crown.distance(contact) - kind.crown_radius()).abs() < 1e-6);
                    assert!(line.apex(-0.009).length() > radius);
                    assert!(
                        (line.apex(-0.08) - line.apex(0.)).abs_diff_eq(-line.axis * 0.08, 1e-6)
                    );
                    // The entire chalk rim clears the cloth, even on a low power draw.
                    let advance =
                        line.limit_advance(0.105, Vec3::ZERO, &SimState::default(), "cue");
                    assert!(radius + line.apex(advance).y >= kind.tip_mm() * 0.0005 - 1e-6);
                }
            }
        }
    }

    #[test]
    fn follow_through_uses_speed_and_cannot_push_through_a_checked_ball() {
        assert_eq!(follow_through(0., 4.5), Some(0.));
        let hard = follow_through(0.12, 4.5).unwrap();
        assert!(hard > follow_through(0.12, 1.0).unwrap());
        let power_break = follow_through(0.12, 12.).unwrap();
        assert!(power_break > 1.8 * hard && power_break < 0.25);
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
        let line = CueLine::new(
            Vec3::X,
            table().ball_radius_m,
            CueTipOffset::CENTER,
            CueKind::Chinese,
        );
        let stop = line.limit_advance(hard, Vec3::ZERO, &sim, "cue");
        assert!((0.011..=0.0121).contains(&stop));
        let away = CueLine::new(
            Vec3::NEG_X,
            table().ball_radius_m,
            CueTipOffset::CENTER,
            CueKind::Chinese,
        );
        assert_eq!(away.limit_advance(hard, Vec3::ZERO, &sim, "other"), hard);
        assert!(away.limit_advance(hard, Vec3::ZERO, &sim, "cue") < 0.);
        for kind in CueKind::ALL {
            let line = CueLine::new(
                Vec3::X,
                table().ball_radius_m,
                CueTipOffset {
                    side: 0.3,
                    height: -0.4,
                },
                kind,
            );
            let stop = line.limit_advance(hard, Vec3::ZERO, &sim, "cue");
            let distance = (line.crown + line.axis * stop).distance(Vec3::X * 0.012);
            assert!((distance - line.radius - kind.crown_radius()).abs() < 1e-6);
        }
    }

    fn clip_from_world(table: &TableSpec, ball: Vec3, controls: &Controls, viewport: Vec2) -> Mat4 {
        let (pose, lens) = camera_view(table, ball, controls);
        let mut projection = view_projection(table, lens);
        projection.update(viewport.x, viewport.y);
        projection.get_clip_from_view() * pose.to_matrix().inverse()
    }

    #[test]
    fn switching_views_reuses_the_pipeline_with_distinct_lens_matrices() {
        let table = table();
        let (_, lens) = camera_view(&table, Vec3::ZERO, &Controls::default());
        let mut cue = view_projection(&table, lens);
        let mut overhead = view_projection(&table, Lens::Overview);
        assert!(matches!(cue, Projection::Custom(_)));
        assert!(matches!(overhead, Projection::Custom(_)));
        for size in [Vec2::new(1920., 991.), Vec2::new(1920., 1080.)] {
            cue.update(size.x, size.y);
            overhead.update(size.x, size.y);
            assert!(cue.is_perspective());
            assert!(!overhead.is_perspective());
            for lens in [&cue, &overhead] {
                let projection = lens.get_clip_from_view();
                let sample = Vec3::new(0.63, -0.44, -2.0);
                let screen = projection.project_point3(sample);
                let point = projection.inverse().project_point3(screen);
                assert!(point.abs_diff_eq(sample, 0.00001));
            }
        }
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
        let clip = clip_from_world(&table, ball, &controls, viewport);
        let center = clip.project_point3(ball);
        let edge = clip.project_point3(ball + Vec3::Z * table.ball_radius_m);
        let ball_diameter_in_frame_heights = (edge.x - center.x).abs() * viewport.x / viewport.y;
        assert!((0.11..0.13).contains(&ball_diameter_in_frame_heights));
        assert!((-0.55..-0.1).contains(&center.y));
        for kind in CueKind::ALL {
            let line = CueLine::new(Vec3::X, table.ball_radius_m, CueTipOffset::CENTER, kind);
            let pulled = line.apex(-0.009 - kind.backswing_m());
            let tip = clip.project_point3(ball + pulled);
            assert!((-0.93..center.y).contains(&tip.y), "{kind:?} {tip:?}");
        }
        for z in [-table.width_m / 2.0, table.width_m / 2.0] {
            let far = clip.project_point3(Vec3::new(table.length_m / 2.0, ball.y, z));
            assert!(far.x.abs() < 1.0 && (center.y..1.0).contains(&far.y));
        }
        for distance in [0.70, 2.60] {
            controls.distance = distance;
            for zoom in [1.0, 1.5, 2.0] {
                controls.zoom = zoom;
                let frame = clip_from_world(&table, ball, &controls, viewport);
                assert!((frame.project_point3(ball).y - center.y).abs() < 1e-5);
                assert!(frame.project_point3(ball - Vec3::Y * table.ball_radius_m).y > -0.87);
            }
        }
    }

    #[test]
    fn drag_zoom_scales_the_cue_ball_continuously_in_both_directions() {
        let table = table();
        let mut controls = Controls::default();
        let viewport = Vec2::new(1920.0, 1080.0);
        let edge = Vec3::Z * table.ball_radius_m;
        let normal = clip_from_world(&table, Vec3::ZERO, &controls, viewport);
        for expected in [0.5, 0.68, 0.95, 1.0, 1.21, 1.61, 2.0] {
            controls.zoom = expected;
            let zoomed = clip_from_world(&table, Vec3::ZERO, &controls, viewport);
            let scale = zoomed.project_point3(edge).x / normal.project_point3(edge).x;
            assert!((scale - expected).abs() < 0.02);
        }
    }

    #[test]
    fn zooming_out_moves_the_eye_without_widening_the_lens() {
        let table = table();
        let mut controls = Controls::default();
        let ball = Vec3::new(-0.64, table.height_m + table.ball_radius_m, 0.0);
        for elevation in [0.12, controls.elevation, 0.65, 1.12] {
            controls.elevation = elevation;
            controls.yaw = -0.42;
            controls.zoom = 1.0;
            let (normal, lens) = camera_view(&table, ball, &controls);
            let projection = view_projection(&table, lens).get_clip_from_view();
            let vertical_fov = 2.0 * projection.y_axis.y.recip().atan();
            assert!((vertical_fov.to_degrees() - 25.0).abs() < 1e-4);
            for zoom in [0.5, 0.7, 0.99] {
                controls.zoom = zoom;
                let (pose, lens) = camera_view(&table, ball, &controls);
                let pulled_back = view_projection(&table, lens).get_clip_from_view();
                assert_eq!(pulled_back.y_axis, projection.y_axis);
                let expected = ball + (normal.translation - ball) / zoom;
                assert!(pose.translation.abs_diff_eq(expected, 1e-5));
            }
        }
    }

    #[test]
    fn maximum_pullback_clips_nearby_walls_but_keeps_the_table() {
        let table = table();
        let mut controls = Controls::default();
        controls.zoom = 0.5;
        controls.distance = 2.60;
        controls.elevation = 0.12;
        let ball = Vec3::new(1.16, table.height_m + table.ball_radius_m, 0.53);
        let half = surface::outer_rail_size(&table) * 0.5;
        let side = std::f32::consts::FRAC_PI_2;
        for yaw in [0.43, side, -side, std::f32::consts::PI] {
            controls.yaw = yaw;
            let (pose, lens) = camera_view(&table, ball, &controls);
            let Lens::Cue { near, .. } = lens else {
                panic!()
            };
            let start = pose.translation + pose.forward() * near;
            assert!(start.x.abs() < 4.0 && start.z.abs() < 3.5);
            for x in [-half.x, half.x] {
                for z in [-half.y, half.y] {
                    let rail = Vec3::new(x, ball.y + table.ball_radius_m, z);
                    assert!((rail - start).dot(*pose.forward()) > 0.0);
                }
            }
        }
    }

    #[test]
    fn pulling_back_shows_both_side_rails_at_the_cue_ball() {
        let table = table();
        let mut controls = Controls::default();
        let viewport = Vec2::new(1920.0, 1080.0);
        let normal = clip_from_world(&table, Vec3::ZERO, &controls, viewport);
        controls.zoom = 0.5;
        let pulled_back = clip_from_world(&table, Vec3::ZERO, &controls, viewport);
        for z in [-table.width_m / 2.0, table.width_m / 2.0] {
            let rail = Vec3::Z * z;
            assert!(normal.project_point3(rail).x.abs() > 1.0);
            assert!(
                pulled_back
                    .project_point3(rail)
                    .truncate()
                    .abs()
                    .max_element()
                    < 1.0
            );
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
                let clip = clip_from_world(&table, Vec3::ZERO, &controls, viewport);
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

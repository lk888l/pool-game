//! Fixed-step billiard dynamics. All physics coordinates and velocities use SI units.
#[cfg(test)]
mod calibration;
mod cloth;
mod cluster;
mod contacts;
mod cue;
mod cushion;
mod flight;
mod material;
pub mod pocket;
pub mod prediction;

pub use cloth::{NAP_SETTLE_GAIN, NAP_SETTLE_MPS};
pub use cue::launch_velocity;
use flight::{Departure, Landing, Step};
pub use flight::{GRAVITY, MIN_HOP_M, Support};
use pocket::{BallPose, PocketPath, ReturnedBall};

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;
use billiards_domain::{
    BallId, BallRole, BallSpec, ClothSpec, FactKind, Pocket, Point, Setup, ShotCommand, ShotFact,
    TableGeometry, TableSpec,
};

pub const HZ: f64 = 240.0;
const DT: f32 = 1.0 / HZ as f32;
// Effective contact height above the centre, in radii. Calibrated against
// the change of both roll axes and sidespin on an oblique two-rail shot.
const NOSE_LIFT: f32 = 0.15;

#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Submit commands here, before the current fixed step starts.
    Input,
    /// Initial velocities are ready and the contact interval has not yet begun.
    BeforeContact,
    /// Read completed poses before rules can re-spot a scratched cue ball.
    Snapshot,
    /// Consume the complete snapshot and facts for this fixed step here.
    Output,
}

#[derive(Clone, Debug)]
pub struct BallState {
    pub position: Point,
    /// Pose at the start of this fixed tick, for display between snapshots.
    pub previous_position: Point,
    pub previous_rotation: [f32; 4],
    pub previous_velocity: Point,
    pub velocity: Point,
    /// Clearance under the ball, in metres above the cloth.
    pub height: f32,
    pub previous_height: f32,
    pub vertical_speed: f32,
    pub previous_vertical_speed: f32,
    pub support: Support,
    pub angular_velocity: [f32; 3],
    pub rotation: [f32; 4],
    pub pocketed: bool,
    pub out_of_bounds: bool,
}

impl BallState {
    pub fn removed(&self) -> bool {
        self.pocketed || self.out_of_bounds
    }

    pub fn speed(&self) -> f32 {
        self.velocity.length().hypot(self.vertical_speed)
    }

    // A draw shot can momentarily have no translation but still have rolling
    // spin. Only stationary side spin is safe to ignore for the remaining path.
    fn stationary(&self) -> bool {
        let [x, spin, z] = self.angular_velocity;
        // Rapier rotates through the local inertia frame. A pure vertical
        // spin can come back with a few ulps on the two horizontal axes.
        self.support == Support::Cloth
            && self.vertical_speed == 0.
            && self.velocity == Point::default()
            && x.hypot(z) <= 32. * f32::EPSILON * spin.abs()
    }

    fn at_rest(position: Point, rotation: [f32; 4]) -> Self {
        Self {
            position,
            previous_position: position,
            rotation,
            previous_rotation: rotation,
            previous_velocity: Point::default(),
            velocity: Point::default(),
            height: 0.,
            previous_height: 0.,
            vertical_speed: 0.,
            previous_vertical_speed: 0.,
            support: Support::Cloth,
            angular_velocity: [0.0; 3],
            pocketed: false,
            out_of_bounds: false,
        }
    }
}

/// Physical contact data for audio, playback and calibration. Rule facts are
/// intentionally separate: landing isn't a bank and lift isn't a foul.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImpactKind {
    Lift,
    Ball(BallId),
    Cushion,
    Jaw,
    PocketLip,
    /// Contact with the back lining after the ball has cleared the jaws.
    PocketLining,
    /// First landing on the inclined wires below the net.
    ReturnRail,
    Bed,
    RailTop,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Impact {
    pub tick: u64,
    pub time_in_tick: f32,
    pub ball: BallId,
    pub kind: ImpactKind,
    pub position: Vec3,
    pub incoming: Vec3,
    pub outgoing: Vec3,
    /// Integrated normal impulse in newton seconds.
    pub impulse_ns: f32,
}

impl Impact {
    /// A contact can finish in a later tick than another one that started
    /// after it. The replay binary search requires absolute start-time order.
    pub fn append_ordered(log: &mut Vec<Self>, completed: &[Self]) {
        for hit in completed {
            let i = log.partition_point(|prev| !prev.order(hit).is_gt());
            log.insert(i, hit.clone());
        }
    }

    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.tick
            .cmp(&other.tick)
            .then(self.time_in_tick.total_cmp(&other.time_in_tick))
            .then(self.ball.cmp(&other.ball))
            .then(self.kind.cmp(&other.kind))
    }

    pub fn time_secs(&self) -> f64 {
        self.tick.saturating_sub(1) as f64 / HZ + self.time_in_tick as f64
    }
}

/// A stationary table including any balls parked on the return wires.
/// Calibration and the next strike are supplied separately at restore time.
#[derive(Clone, Debug)]
pub struct RestingLayout {
    table: TableSpec,
    balls: BTreeMap<BallId, BallState>,
    returns: Vec<ReturnedBall>,
}

impl RestingLayout {
    /// The table and all ball IDs must agree. A scratch needs re-spotting
    /// before the layout can be used as the starting point of another shot.
    pub fn matches(&self, setup: &Setup) -> bool {
        let specs = &setup.practice.balls;
        self.table == setup.table
            && self.balls.len() == specs.len()
            && specs.iter().all(|spec| self.balls.contains_key(&spec.id))
            && specs
                .iter()
                .any(|spec| spec.role == BallRole::Cue && !self.balls[&spec.id].removed())
    }
}

#[derive(Resource, Default)]
pub struct SimState {
    pub balls: BTreeMap<BallId, BallState>,
    /// Ordered by entry. Parked object balls stay on the rails until retrieved.
    pub returns: Vec<ReturnedBall>,
    paths: Vec<PocketPath>,
    /// Cleared at the next fixed step. Ticks are relative to the current shot.
    pub facts: Vec<ShotFact>,
    /// Contacts completed this step, stamped with the time of first touch.
    pub impacts: Vec<Impact>,
    /// Normal and tangential energy stored in balls and cushions at the boundary.
    pub compression_j: f64,
    pub moving: bool,
    // The cloth can become still while balls are still travelling beneath it.
    cloth_moving: bool,
    tick: u64,
    bed: Option<(TableGeometry, TableSpec)>,
    placed: BTreeSet<BallId>,
    skip_spin: bool,
}

impl SimState {
    /// Include committed placements even before the next fixed tick has
    /// synchronized their bodies. A ball still rolling in the tray is moving.
    pub fn resting_layout(&self) -> Option<RestingLayout> {
        let (_, table) = self.bed.as_ref()?;
        if self.moving || self.returning() {
            return None;
        }
        let mut balls = self.balls.clone();
        for ball in balls.values_mut() {
            // The final step can still have a nonzero incoming velocity.
            *ball = BallState {
                height: ball.height,
                previous_height: ball.height,
                support: ball.support,
                pocketed: ball.pocketed,
                out_of_bounds: ball.out_of_bounds,
                ..BallState::at_rest(ball.position, ball.rotation)
            };
        }
        Some(RestingLayout {
            table: table.clone(),
            balls,
            returns: self.returns.iter().map(ReturnedBall::at_rest).collect(),
        })
    }

    /// Hertz compression and recoverable tangential strain in active contacts.
    pub fn elastic_energy_j(&self) -> f64 {
        self.compression_j
    }

    /// Energy of live balls above the slate in joules. Does not include
    /// balls already handed to the pocket, where they lose potential energy.
    pub fn mechanical_energy_j(&self, table: &TableSpec) -> f64 {
        let mass = table.ball_mass_kg as f64;
        let r = table.ball_radius_m as f64;
        self.compression_j
            + self
                .balls
                .values()
                .filter(|b| !b.removed())
                .map(|b| {
                    let spin = Vec3::from_array(b.angular_velocity)
                        .as_dvec3()
                        .length_squared();
                    let linear = (b.velocity.x as f64).powi(2)
                        + (b.velocity.z as f64).powi(2)
                        + (b.vertical_speed as f64).powi(2);
                    mass * (0.5 * linear + 0.2 * r * r * spin + GRAVITY as f64 * b.height as f64)
                })
                .sum::<f64>()
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn returning(&self) -> bool {
        self.returns.iter().any(|ball| !ball.parked())
    }

    /// The same opening, bag and wire path used to capture this ball.
    pub fn return_path(&self, id: &str) -> Option<PocketPath> {
        let ball = self.returns.iter().find(|b| b.id == id)?;
        self.paths.get(ball.pocket).copied()
    }

    /// Both live rendering and the shot recorder read these same two poses.
    pub fn poses(&self, id: &str) -> Option<[BallPose; 2]> {
        let ball = self.balls.get(id)?;
        if ball.out_of_bounds {
            return None;
        }
        if ball.pocketed {
            let returned = self.returns.iter().find(|b| b.id == id)?;
            return Some([returned.previous, returned.pose]);
        }
        let r = self.bed.as_ref()?.1.ball_radius_m;
        let pose = |p: Point, h: f32, q| BallPose {
            position: Vec3::new(p.x, r + h, p.z),
            rotation: Quat::from_array(q),
        };
        Some([
            pose(
                ball.previous_position,
                ball.previous_height,
                ball.previous_rotation,
            ),
            pose(ball.position, ball.height, ball.rotation),
        ])
    }

    /// A zero instantaneous linear velocity can also be the turning point of a
    /// draw shot. Require both horizontal components of spin to be gone too.
    pub fn only_spinning(&self) -> bool {
        self.moving
            && self.compression_j == 0.
            && !self.returning()
            && self
                .balls
                .values()
                .all(|ball| ball.removed() || ball.stationary())
    }

    pub fn request_skip_spin(&mut self) -> bool {
        if !self.only_spinning() || self.skip_spin {
            return false;
        }
        self.skip_spin = true;
        true
    }

    fn fits(&self, at: Point, mut occupied: impl Iterator<Item = Point>) -> bool {
        let Some((geometry, table)) = &self.bed else {
            return false;
        };
        let radius = table.ball_radius_m;
        occupied.all(|other| (at - other).length() >= 2.0 * radius)
            && geometry.supports_ball(at, radius)
    }

    pub fn can_place(&self, id: &str, at: Point) -> bool {
        !self.moving
            && self.balls.contains_key(id)
            && self.fits(
                at,
                self.balls.iter().filter_map(|(other, ball)| {
                    (other != id && !ball.removed()).then_some(ball.position)
                }),
            )
    }

    /// Commit a placement immediately so both the renderer and subsequent edits see it.
    /// The next fixed tick synchronizes only the edited bodies before accepting a strike.
    pub fn place_ball(&mut self, id: &str, at: Point) -> bool {
        if !self.can_place(id, at) {
            return false;
        }
        let ball = self.balls.get_mut(id).unwrap();
        *ball = BallState::at_rest(at, ball.rotation);
        self.returns.retain(|b| b.id != id);
        self.placed.insert(id.to_owned());
        true
    }

    /// Only the cue and the newly chosen spots occupy the bed while planning.
    /// Old target positions must not leave gaps in the new distribution.
    pub fn place_object_balls(
        &mut self,
        cue: &str,
        candidates: impl IntoIterator<Item = Point>,
    ) -> bool {
        let Some(white) = self.balls.get(cue) else {
            return false;
        };
        if self.moving || white.removed() || self.balls.len() < 2 {
            return false;
        }
        let mut spots = vec![white.position];
        for at in candidates {
            if self.fits(at, spots.iter().copied()) {
                spots.push(at);
                if spots.len() == self.balls.len() {
                    break;
                }
            }
        }
        if spots.len() != self.balls.len() {
            return false;
        }
        let objects = self.balls.iter_mut().filter(|(id, _)| id.as_str() != cue);
        self.returns.retain(|b| b.id == cue);
        for ((id, ball), at) in objects.zip(spots.into_iter().skip(1)) {
            *ball = BallState::at_rest(at, ball.rotation);
            self.placed.insert(id.clone());
        }
        true
    }
}

#[derive(Resource, Default)]
pub struct SimControl {
    setup: Option<Setup>,
    layout: Option<RestingLayout>,
    shot: Option<ShotCommand>,
    cloth: Option<ClothSpec>,
}

impl SimControl {
    pub fn reset(&mut self, setup: Setup) {
        *self = Self {
            setup: Some(setup),
            ..default()
        };
    }

    /// Rebuild a saved layout on the next fixed step. Reject a mismatched
    /// table or ball set without cancelling any commands already queued.
    pub fn restore(&mut self, setup: Setup, layout: RestingLayout) -> bool {
        if !layout.matches(&setup) {
            return false;
        }
        self.reset(setup);
        self.layout = Some(layout);
        true
    }

    /// Swap calibration at the next shot boundary, preserving all ball poses.
    pub fn set_cloth(&mut self, cloth: ClothSpec) {
        self.cloth = Some(cloth);
    }

    pub fn strike(&mut self, shot: ShotCommand) {
        self.shot = Some(shot);
    }
}

#[derive(Resource)]
struct ActiveTable {
    cushions: Vec<cushion::Cushion>,
    inner_slate: [f64; 2],
    setup: Setup,
}

impl ActiveTable {
    fn new(setup: Setup, geometry: &TableGeometry) -> Self {
        let spec = &setup.table;
        let cushions = geometry
            .rails
            .iter()
            .map(|rail| cushion::Cushion::new(rail, spec.ball_radius_m))
            .collect();
        // Find an inner rectangle that cannot intersect any edge of the
        // slate, including its rounded pocket cutouts. This avoids walking
        // the entire polygon at 200–400 kHz under a straight cushion.
        let x = spec.length_m * 0.5;
        let z = spec.width_m * 0.5;
        let edge = &geometry.bed_outline;
        let mut inset = 0_f32;
        for (a, b) in edge.iter().zip(edge.iter().cycle().skip(1)) {
            let closest = |p: f32, q: f32| 0_f32.clamp(p.min(q), p.max(q)).abs();
            inset = inset.max((x - closest(a.x, b.x)).min(z - closest(a.z, b.z)));
        }
        inset += 1e-6;
        let inner_slate = [(x - inset) as f64, (z - inset) as f64];
        Self {
            cushions,
            inner_slate,
            setup,
        }
    }
}

#[derive(Component)]
struct SimEntity;

#[derive(Component)]
#[require(ImpactState)]
struct Ball {
    id: BallId,
    cue: bool,
}

#[derive(Component, Default)]
struct ImpactState {
    initial: Velocity,
    start: Transform,
    end_support: Support,
    landing: Option<Landing>,
    departure: Option<Departure>,
    sliding: bool,
    // Keep sub-micron positions while a compliant contact crosses a tick.
    residual: bevy::math::DVec3,
    lifting: bool,
}

pub struct SimulationPlugin;

impl Plugin for SimulationPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<TransformPlugin>() {
            app.add_plugins(TransformPlugin);
        }
        // Keep the Rapier shapes and backend synchronization for spatial
        // queries. Only one system may advance balls or apply contact forces.
        let context = RapierContextInitialization::InitializeDefaultRapierContext {
            integration_parameters: IntegrationParameters::default(),
            rapier_configuration: RapierConfiguration {
                simulation_mode: SimulationMode::CollisionOnly,
                gravity: Vec3::ZERO,
                ..RapierConfiguration::new(1.0)
            },
            broad_phase_optimization_strategy: default(),
        };
        app.init_resource::<SimControl>()
            .init_resource::<SimState>()
            .init_resource::<contacts::Solver>()
            .insert_resource(Time::<Fixed>::from_hz(HZ))
            .insert_resource(TimestepMode::Fixed {
                dt: DT,
                substeps: 1,
            })
            .add_plugins(
                RapierPhysicsPlugin::<NoUserData>::default()
                    .with_custom_initialization(context)
                    .in_fixed_schedule(),
            )
            .configure_sets(
                FixedUpdate,
                SimSet::Snapshot
                    .after(PhysicsSet::Writeback)
                    .before(SimSet::Output),
            )
            .add_systems(
                FixedUpdate,
                (reset, apply_placements, strike)
                    .chain()
                    .after(SimSet::Input)
                    .before(SimSet::BeforeContact),
            )
            .add_systems(
                FixedUpdate,
                (contacts::resolve, publish)
                    .chain()
                    .after(SimSet::BeforeContact)
                    .before(PhysicsSet::SyncBackend),
            );
    }
}

fn point(v: Vec3) -> Point {
    Point { x: v.x, z: v.z }
}

fn reset(
    mut commands: Commands,
    mut control: ResMut<SimControl>,
    mut state: ResMut<SimState>,
    old: Query<Entity, With<SimEntity>>,
) {
    state.facts.clear();
    state.impacts.clear();
    let Some(setup) = control.setup.take() else {
        return;
    };
    for entity in &old {
        commands.entity(entity).despawn();
    }
    *state = SimState::default();
    // Pay the cost of constructing the restitution lookup table at reset,
    // never during the first strike.
    material::prepare();
    let geometry = setup.table.geometry();
    let active = ActiveTable::new(setup, &geometry);
    let setup = &active.setup;
    for rail in &active.cushions {
        commands.spawn((
            SimEntity,
            RigidBody::Fixed,
            Transform::IDENTITY,
            rail.shape.clone(),
        ));
    }
    state.paths = geometry
        .pockets
        .iter()
        .map(|p| PocketPath::new(&setup.table, p))
        .collect();
    state.bed = Some((geometry, setup.table.clone()));
    if let Some(layout) = control.layout.take() {
        state.balls = layout.balls;
        state.returns = layout.returns;
    }
    for spec in &setup.practice.balls {
        let pose = state
            .balls
            .entry(spec.id.clone())
            .or_insert_with(|| BallState::at_rest(spec.position, Quat::IDENTITY.to_array()));
        if !pose.removed() {
            spawn_ball(&mut commands, setup, spec, pose);
        }
    }
    commands.insert_resource(active);
}

fn spawn_ball(commands: &mut Commands, setup: &Setup, spec: &BallSpec, pose: &BallState) {
    let radius = setup.table.ball_radius_m;
    let p = pose.position;
    commands.spawn((
        SimEntity,
        Ball {
            id: spec.id.clone(),
            cue: spec.role == BallRole::Cue,
        },
        Transform::from_xyz(p.x, radius, p.z).with_rotation(Quat::from_array(pose.rotation)),
        RigidBody::Dynamic,
        Collider::ball(radius),
        ColliderMassProperties::Mass(setup.table.ball_mass_kg),
        Velocity::zero(),
    ));
}

fn apply_placements(
    mut commands: Commands,
    table: Option<Res<ActiveTable>>,
    mut state: ResMut<SimState>,
    balls: Query<(Entity, &Ball)>,
) {
    let Some(table) = table else { return };
    if state.placed.is_empty() {
        return;
    }
    // A pocketed ball no longer has a body. Replace live bodies too, so cached
    // contacts and residual spin cannot follow a ball to its new position.
    for (entity, ball) in &balls {
        if state.placed.contains(&ball.id) {
            commands.entity(entity).despawn();
        }
    }
    for spec in &table.setup.practice.balls {
        if state.placed.contains(&spec.id) {
            spawn_ball(&mut commands, &table.setup, spec, &state.balls[&spec.id]);
        }
    }
    state.placed.clear();
}

fn strike(
    mut control: ResMut<SimControl>,
    mut state: ResMut<SimState>,
    table: Option<ResMut<ActiveTable>>,
    mut balls: Query<(&Ball, &mut Velocity)>,
) {
    if let (Some(shot), Some(mut table)) = (control.shot.take(), table) {
        if !state.moving
            && let Some(cloth) = control.cloth.take()
            && cloth.id == table.setup.cloth.id
            && cloth.validate().is_ok()
        {
            table.setup.cloth = cloth;
        }
        if !state.moving
            && let Some(initial) =
                launch_velocity(shot, table.setup.table.ball_radius_m, &table.setup.cloth)
            && let Some((_, mut velocity)) = balls.iter_mut().find(|(ball, _)| ball.cue)
        {
            *velocity = initial;
            state.moving = true;
            state.cloth_moving = true;
            state.tick = 0;
        }
    }
    if std::mem::take(&mut state.skip_spin) && state.only_spinning() {
        for (_, mut velocity) in &mut balls {
            velocity.angular = Vec3::ZERO;
        }
    }
    if state.moving {
        state.tick += 1;
    }
}

fn ball_contact(a: &str, b: &str) -> FactKind {
    FactKind::BallContact {
        first: a.min(b).to_owned(),
        second: a.max(b).to_owned(),
    }
}

/// Test the outward crossing of the finite capture chord, including fast shots whose
/// endpoint is already beyond the pocket. The rail jaws decide whether the ball reaches it.
fn crosses(from: Point, to: Point, pocket: &Pocket) -> bool {
    let [a, b] = pocket.capture;
    let start = (from - a).dot(pocket.outward);
    let end = (to - a).dot(pocket.outward);
    if start > 0.0 || end < 0.0 || end <= start {
        return false;
    }
    let hit = from + (to - from) * (-start / (end - start));
    let chord = b - a;
    let along = (hit - a).dot(chord);
    (0.0..=chord.dot(chord)).contains(&along)
}

fn publish(
    mut commands: Commands,
    mut solver: ResMut<contacts::Solver>,
    mut balls: Query<(
        Entity,
        &Ball,
        &mut ImpactState,
        &mut Transform,
        &mut Velocity,
    )>,
    table: Option<Res<ActiveTable>>,
    mut state: ResMut<SimState>,
) {
    let Some(table) = table else { return };
    let setup = &table.setup;
    let state = &mut *state;
    let Some((geometry, _)) = &state.bed else {
        return;
    };
    let r = setup.table.ball_radius_m;
    let tick = state.tick;
    let mass = setup.table.ball_mass_kg;
    if state.moving {
        pocket::advance(
            &mut state.returns,
            &state.paths,
            tick,
            mass,
            &mut state.impacts,
        );
        // Keep the actual orientation when dragging a parked ball back out
        // of the tray. Do not add its travel below the table to shot metrics.
        for returned in &state.returns {
            let entry = state.balls.get_mut(&returned.id).unwrap();
            entry.previous_rotation = returned.previous.rotation.to_array();
            entry.rotation = returned.pose.rotation.to_array();
        }
    }
    let contact_count = state.facts.len();
    let mut any_moving = false;
    for (entity, ball, mut impact, mut transform, mut velocity) in &mut balls {
        for other in &mut state.returns {
            let before = velocity.linear;
            if other.pose.position.y > -r
                && let Some(impulse) = other.meet_near_mouth(
                    &state.paths[other.pocket],
                    &mut transform.translation,
                    &mut velocity.linear,
                )
            {
                if impact.end_support != Support::Air {
                    if flight::rises(velocity.linear.y) {
                        impact.departure = Some(Departure {
                            at: DT,
                            p: transform.translation,
                            velocity: velocity.linear,
                        });
                        impact.end_support = Support::Air;
                    } else {
                        velocity.linear.y = 0.;
                    }
                }
                if impulse > 0.045 {
                    state.facts.push(ShotFact {
                        tick,
                        kind: ball_contact(&ball.id, &other.id),
                    });
                    state.impacts.push(Impact {
                        tick,
                        time_in_tick: DT,
                        ball: ball.id.clone(),
                        kind: ImpactKind::Ball(other.id.clone()),
                        position: transform.translation,
                        incoming: before,
                        outgoing: velocity.linear,
                        impulse_ns: impulse * setup.table.ball_mass_kg,
                    });
                }
            }
        }
        let entry = state
            .balls
            .get_mut(&ball.id)
            .expect("active ball has a snapshot");
        entry.previous_position = entry.position;
        entry.previous_height = entry.height;
        entry.previous_vertical_speed = entry.vertical_speed;
        entry.previous_rotation = entry.rotation;
        entry.previous_velocity = entry.velocity;
        // Rapier still drains mass events while idle, but its writeback can
        // re-normalize a quaternion. Keep the exact settled or edited pose.
        if !state.cloth_moving {
            continue;
        }
        let mut end = Step::new(*transform, *velocity, impact.end_support);
        end.check_edge(setup, geometry);
        let rim = state.paths.iter().enumerate().find_map(|(i, path)| {
            (end.support == Support::Air)
                .then(|| path.rim(impact.start.translation, &mut end))
                .flatten()
                .map(|commit| (i, commit))
        });
        if let Some((
            _,
            pocket::RimContact::Rebound {
                at,
                p,
                before,
                after,
            },
        )) = &rim
        {
            state.impacts.push(Impact {
                tick,
                time_in_tick: *at,
                ball: ball.id.clone(),
                kind: ImpactKind::PocketLip,
                position: *p,
                incoming: *before,
                outgoing: *after,
                impulse_ns: before.distance(*after) * setup.table.ball_mass_kg,
            });
        }
        *transform = end.pose;
        *velocity = end.v;
        impact.end_support = end.support;
        entry.position = point(transform.translation);
        entry.height = transform.translation.y - r;
        entry.vertical_speed = velocity.linear.y;
        if let Some(landing) = impact.landing {
            state
                .impacts
                .push(landing.impact(tick, &ball.id, setup.table.ball_mass_kg));
        }
        let launch = tick == 1 && ball.cue && impact.initial.linear.y > 0.;
        let departure = if launch {
            Some(Departure {
                at: 0.,
                p: impact.start.translation,
                velocity: impact.initial.linear,
            })
        } else {
            impact.departure
        };
        if let Some(lift) = departure {
            state.impacts.push(Impact {
                tick,
                time_in_tick: lift.at,
                ball: ball.id.clone(),
                kind: ImpactKind::Lift,
                position: lift.p,
                incoming: if launch {
                    Vec3::ZERO
                } else {
                    impact.initial.linear
                },
                outgoing: lift.velocity,
                impulse_ns: 0.,
            });
        }
        entry.support = end.support;
        entry.rotation = transform.rotation.to_array();
        entry.velocity = point(velocity.linear);
        entry.angular_velocity = velocity.angular.to_array();
        let pocket = if let Some((i, pocket::RimContact::Capture)) = rim {
            Some(i)
        } else if entry.support == Support::Cloth {
            geometry.pockets.iter().enumerate().position(|(i, p)| {
                state.paths[i].captures(entry, geometry)
                    || crosses(entry.previous_position, entry.position, p)
            })
        } else if entry.height <= 0. && entry.vertical_speed <= 0. {
            flight::opening(geometry, entry.position)
        } else {
            None
        };
        if let Some(index) = pocket {
            let pocket = &geometry.pockets[index];
            let (returned, lining) =
                ReturnedBall::enter(ball.id.clone(), index, entry, &state.paths[index]);
            if let Some(contact) = lining {
                state.impacts.push(contact.impact(&ball.id, tick, DT, mass));
            }
            entry.position = point(returned.pose.position);
            entry.rotation = returned.pose.rotation.to_array();
            pocket::receive(&mut state.returns, returned);
            entry.pocketed = true;
            entry.velocity = point(Vec3::ZERO);
            entry.vertical_speed = 0.;
            entry.angular_velocity = [0.0; 3];
            commands.entity(entity).despawn();
            state.facts.push(ShotFact {
                tick,
                kind: FactKind::Pocketed {
                    ball: ball.id.clone(),
                    pocket: pocket.id.clone(),
                },
            });
        } else if flight::beyond(transform.translation, &setup.table)
            || entry.height < -r
            || (entry.support == Support::RailTop && velocity.linear == Vec3::ZERO)
        {
            entry.out_of_bounds = true;
            entry.velocity = Point::default();
            entry.vertical_speed = 0.;
            entry.angular_velocity = [0.; 3];
            commands.entity(entity).despawn();
            state.facts.push(ShotFact {
                tick,
                kind: FactKind::OutOfBounds {
                    ball: ball.id.clone(),
                },
            });
        } else {
            any_moving |= entry.support == Support::Air
                || velocity.linear != Vec3::ZERO
                || velocity.angular != Vec3::ZERO;
        }
    }
    // The solver already placed contacts in true onset order. Only
    // the end-of-tick observations depend on ECS iteration order.
    state.facts[contact_count..].sort_by(|a, b| fact_key(&a.kind).cmp(&fact_key(&b.kind)));
    // A rule fact identifies a pair per tick. The impact stream retains
    // every separate episode including a second kiss within that tick.
    for i in (1..state.facts.len()).rev() {
        if state.facts[..i].contains(&state.facts[i]) {
            state.facts.remove(i);
        }
    }
    // A capture or an out-of-bounds removal can interrupt compression.
    solver.finish_removed(state, &table);
    state.impacts.sort_by(Impact::order);
    any_moving |= solver.in_contact();
    state.cloth_moving = any_moving;
    any_moving |= state.returning();
    if state.moving && !any_moving {
        state.facts.push(ShotFact {
            tick,
            kind: FactKind::Settled,
        });
    }
    state.moving = any_moving;
}

fn fact_key(kind: &FactKind) -> (u8, &str, &str) {
    match kind {
        FactKind::BallContact { first, second } => (0, first, second),
        FactKind::RailContact { ball, rail } => (1, ball, rail),
        FactKind::Pocketed { ball, pocket } => (2, ball, pocket),
        FactKind::OutOfBounds { ball } => (3, ball, ""),
        FactKind::Settled => (4, "", ""),
    }
}

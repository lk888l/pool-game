//! Fixed-step billiard dynamics. All physics coordinates and velocities use SI units.
mod cloth;
mod cluster;
mod contacts;
mod cue;
mod cushion;
mod flight;
pub mod pocket;

pub use cue::launch_velocity;
use flight::{Departure, Landing, Step};
pub use flight::{GRAVITY, MIN_HOP_M, Support};
use pocket::{BallPose, PocketPath, ReturnedBall};

use std::collections::{BTreeMap, BTreeSet};

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_rapier3d::{prelude::*, rapier::geometry::is_bouncy};
use billiards_domain::{
    BallFriction, BallId, BallRole, BallSpec, ClothSpec, FactKind, Pocket, Point, RailId, Setup,
    ShotCommand, ShotFact, TableGeometry, TableSpec,
};

pub const HZ: f64 = 240.0;
const SUBSTEPS: usize = 8;
const DT: f32 = 1.0 / HZ as f32;
// Effective contact height above the centre, in radii. Calibrated against
// the change of both roll axes and sidespin on an oblique two-rail shot.
const NOSE_LIFT: f32 = 0.15;

#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Submit commands here, before the current fixed step starts.
    Input,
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
    pub impacts: Vec<Impact>,
    /// Elastic energy remaining in compressed balls across a tick boundary.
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
            && !self.returning()
            && self.balls.values().all(|ball| {
                let [x, spin, z] = ball.angular_velocity;
                // Rapier rotates through the local inertia frame. A pure vertical
                // spin can come back with a few ulps on the two horizontal axes.
                ball.removed()
                    || (ball.support == Support::Cloth
                        && ball.vertical_speed == 0.
                        && ball.velocity == Point::default()
                        && x.hypot(z) <= 32. * f32::EPSILON * spin.abs())
            })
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
    setup: Setup,
}

#[derive(Component)]
struct SimEntity;

#[derive(Component)]
#[require(ImpactState)]
struct Ball {
    id: BallId,
    cue: bool,
}

#[derive(Component)]
struct Rail(RailId, usize);

#[derive(Component, Default)]
struct ImpactState {
    incoming: Velocity,
    /// Actual velocity at the beginning of an airborne sweep (including gravity).
    initial: Velocity,
    support: Support,
    end_support: Support,
    landing: Option<Landing>,
    departure: Option<Departure>,
    /// End of the exact free trajectory. Any impulse invalidates it.
    free_end: Option<Step>,
    start: Transform,
    sliding: bool,
    /// The compliant sphere solver owns this body's pose and contacts this tick.
    coupled: bool,
    corrected: bool,
}

impl ImpactState {
    fn sample(&self, t: f32, setup: &Setup, geometry: &TableGeometry) -> Step {
        if self.support == Support::Air {
            let mut step = Step::new(self.start, self.initial, self.support);
            step.air(setup, geometry, t.max(0.), 0.);
            step
        } else {
            let mut pose = self.start;
            pose.translation += self.incoming.linear * t;
            pose.rotation =
                (Quat::from_scaled_axis(self.incoming.angular * t) * pose.rotation).normalize();
            Step::new(pose, self.incoming, self.support)
        }
    }

    fn finish(&mut self, step: Step, pose: &mut Transform, velocity: &mut Velocity) {
        self.free_end = None;
        self.end_support = step.support;
        self.landing = step.landing;
        self.departure = step.departure;
        *pose = step.pose;
        *velocity = step.v;
    }
}

#[derive(SystemParam)]
struct ContactHooks<'w, 's> {
    table: Option<Res<'w, ActiveTable>>,
    balls: Query<'w, 's, (), With<Ball>>,
    rails: Query<'w, 's, (), With<Rail>>,
}

/// Recover the line of centres at first touch, not the line at the nearest
/// discrete sample (which can be millimetres late on a fast, thin cut).
/// Solve |separation - approach*t| = diameter for the approaching root.
fn sphere_touch(separation: Vec3, approach: Vec3, diameter: f32) -> Option<(f32, Vec3)> {
    let closing = separation.dot(approach);
    let gap = separation.length_squared() - diameter * diameter;
    let disc = closing * closing - approach.length_squared() * gap;
    if closing <= 0.0 || disc < 0.0 {
        return None;
    }
    let t = gap / (closing + disc.sqrt());
    Some((t, (separation - approach * t).normalize()))
}

fn ball_restitution(cloth: &ClothSpec, closing: f32) -> f32 {
    cloth.ball_restitution - cloth.impact_loss_fraction(closing) * cloth.ball_restitution_drop
}

fn ball_grip(cloth: &ClothSpec, slip: f32) -> f32 {
    match cloth.ball_friction {
        BallFriction::Frictionless => 0.0,
        BallFriction::Alciatore => {
            cloth.ball_friction_scale * (0.009951 + 0.108 * (-1.088 * slip).exp())
        }
    }
}

impl BevyPhysicsHooks for ContactHooks<'_, '_> {
    fn modify_solver_contacts(&self, mut contact: ContactModificationContextView) {
        let (Some(table), Some(mut normal), Some(a), Some(b), Some(hit), Some(manifold)) = (
            &self.table,
            contact.normal(),
            contact.raw.rigid_body1,
            contact.raw.rigid_body2,
            contact.solver_contacts().and_then(|hits| hits.first()),
            contact.manifold(),
        ) else {
            return;
        };
        let bodies = contact.raw.bodies;
        let (one, two) = (contact.collider1(), contact.collider2());
        let cloth = &table.setup.cloth;
        let (ball_one, ball_two) = (self.balls.contains(one), self.balls.contains(two));
        let fresh = manifold.points[hit.contact_indices()[0] as usize]
            .data
            .impulse
            == 0.0;
        let approach = bodies[a].linvel() - bodies[b].linvel();
        let (e, mu) = if ball_one && ball_two {
            let radius = table.setup.table.ball_radius_m;
            let (p, q) = (bodies[a].translation(), bodies[b].translation());
            let (mut point_a, mut point_b) = (hit.anchor1, hit.anchor2);
            if fresh
                && let Some((t, at_touch)) = sphere_touch(q - p, approach, 2.0 * radius)
                && t.abs() <= DT / SUBSTEPS as f32 + 1e-6
            {
                normal = at_touch;
                // Evaluate the two surface velocities at first touch. Rapier
                // freezes a shared midpoint for its solve (see contacts::resolve).
                point_a = p + radius * normal;
                point_b = q - radius * normal;
                contact.set_normal(normal);
                if let Some(hit) = contact
                    .solver_contacts_mut()
                    .and_then(|hits| hits.first_mut())
                {
                    hit.anchor1 = point_a;
                    hit.anchor2 = point_b;
                }
            }
            let relative =
                bodies[a].velocity_at_point(point_a) - bodies[b].velocity_at_point(point_b);
            let mu = ball_grip(cloth, relative.reject_from_normalized(normal).length());
            (ball_restitution(cloth, approach.dot(normal)), mu)
        } else if (ball_one && self.rails.contains(two)) || (ball_two && self.rails.contains(one)) {
            let loss = cloth.impact_loss_fraction(approach.dot(normal));
            // The contact mesh already has the true three-dimensional shoulder.
            // A simultaneous ball/rail contact uses its own normal and anchors.
            (
                cloth.rail_restitution - loss * cloth.rail_restitution_drop,
                cloth.rail_friction,
            )
        } else {
            return;
        };
        // Rapier 0.36 solves friction during compression, then restitution.
        // Bound sliding by the full impact impulse for both rubber and resin.
        // Static grip is still limited by the contact solver itself.
        let rebound = if approach.dot(normal) > 0.0 {
            is_bouncy(e, fresh) * e
        } else {
            0.0
        };
        contact.set_restitution(e);
        contact.set_friction(mu * (1.0 + rebound));
    }
}

pub struct SimulationPlugin;

impl Plugin for SimulationPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<TransformPlugin>() {
            app.add_plugins(TransformPlugin);
        }
        // Rapier's metre-scale prediction margin is large relative to a pool ball.
        // Millimetre-scale contact tolerances resolve the actual line of centres on cuts.
        let context = RapierContextInitialization::InitializeDefaultRapierContext {
            integration_parameters: IntegrationParameters {
                normalized_allowed_linear_error: 0.00005,
                normalized_prediction_distance: 0.00020,
                normalized_contact_recycle_distance: 0.00050,
                ..default()
            },
            rapier_configuration: RapierConfiguration {
                gravity: Vec3::ZERO,
                ..RapierConfiguration::new(1.0)
            },
            broad_phase_optimization_strategy: default(),
        };
        app.init_resource::<SimControl>()
            .init_resource::<SimState>()
            .insert_resource(Time::<Fixed>::from_hz(HZ))
            .insert_resource(TimestepMode::Fixed {
                dt: DT,
                // Resolve thin cuts at full power within each 240 Hz cloth/command tick.
                substeps: SUBSTEPS,
            })
            .add_plugins(
                RapierPhysicsPlugin::<ContactHooks>::default()
                    .with_custom_initialization(context)
                    .in_fixed_schedule(),
            )
            .configure_sets(
                FixedUpdate,
                PhysicsSet::StepSimulation.run_if(|state: Res<SimState>| state.cloth_moving),
            )
            .configure_sets(FixedUpdate, SimSet::Snapshot.before(SimSet::Output))
            .add_systems(
                FixedUpdate,
                (reset, apply_placements, strike, evolve_on_cloth)
                    .chain()
                    .after(SimSet::Input)
                    .before(PhysicsSet::SyncBackend),
            )
            .add_systems(
                FixedUpdate,
                remember_incoming
                    .after(PhysicsSet::SyncBackend)
                    .before(PhysicsSet::StepSimulation),
            )
            .add_systems(
                FixedUpdate,
                (
                    cluster::resolve,
                    contacts::resolve,
                    apply_rail_roll,
                    publish,
                )
                    .chain()
                    .after(PhysicsSet::Writeback)
                    .before(SimSet::Snapshot),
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
    state.compression_j = 0.;
    let Some(setup) = control.setup.take() else {
        return;
    };
    for entity in &old {
        commands.entity(entity).despawn();
    }
    *state = SimState::default();
    let radius = setup.table.ball_radius_m;
    let geometry = setup.table.geometry();
    for (index, rail) in geometry.rails.iter().enumerate() {
        commands.spawn((
            SimEntity,
            Rail(rail.id.clone(), index),
            RigidBody::Fixed,
            Transform::IDENTITY,
            cushion::shape(rail, radius),
            Friction {
                coefficient: setup.cloth.rail_friction,
                combine_rule: CoefficientCombineRule::Max,
            },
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
            spawn_ball(&mut commands, &setup, spec, pose);
        }
    }
    commands.insert_resource(ActiveTable { setup });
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
        Ccd::enabled(),
        Sleeping::disabled(),
        ActiveHooks::MODIFY_SOLVER_CONTACTS,
        Friction::new(0.0),
        Restitution::coefficient(setup.cloth.ball_restitution),
        ActiveEvents::CONTACT_FORCE_EVENTS,
        ContactForceEventThreshold(0.0),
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

fn evolve_on_cloth(
    table: Option<Res<ActiveTable>>,
    state: Res<SimState>,
    mut balls: Query<(&mut Velocity, &Transform, &mut ImpactState)>,
) {
    let Some(table) = table else { return };
    let Some((geometry, _)) = &state.bed else {
        return;
    };
    if state.cloth_moving {
        for (mut velocity, pose, mut impact) in &mut balls {
            impact.support = if velocity.linear.y != 0. {
                Support::Air
            } else {
                impact.end_support
            };
            impact.initial = *velocity;
            let mut step = Step::new(*pose, *velocity, impact.support);
            let mean = if impact.support == Support::Air {
                step.air(&table.setup, geometry, DT, 0.);
                impact.sliding = false;
                let mut mean = *velocity;
                if step.landing.is_some() {
                    mean.linear = (step.pose.translation - pose.translation) / DT;
                } else {
                    mean.linear.y -= 0.5 * GRAVITY * DT;
                }
                mean
            } else {
                let after_rail = state.tick > 1 && impact.sliding;
                let (mean, sliding) = step.supported(&table.setup, DT, after_rail);
                impact.sliding = after_rail && sliding;
                mean
            };
            impact.free_end = Some(step);
            impact.incoming = mean;
            impact.end_support = impact.support;
            impact.landing = None;
            impact.departure = None;
            *velocity = mean;
        }
    }
}

// Sample after cloth traction, so only the solver's change is attributed to impact.
fn remember_incoming(
    state: Res<SimState>,
    mut balls: Query<(&Velocity, &Transform, &mut ImpactState)>,
) {
    if state.cloth_moving {
        for (velocity, pose, mut impact) in &mut balls {
            // A host can seed an impact directly during backend sync.
            if impact.incoming != *velocity {
                impact.free_end = None;
                impact.initial = *velocity;
                if velocity.linear.y != 0.
                    || pose.translation.y > state.bed.as_ref().unwrap().1.ball_radius_m + 1e-6
                {
                    impact.support = Support::Air;
                } else {
                    impact.support = Support::Cloth;
                }
                impact.end_support = impact.support;
            }
            impact.incoming = *velocity;
            impact.start = *pose;
            impact.coupled = false;
            impact.corrected = false;
        }
    }
}

fn ball_contact(a: &str, b: &str) -> FactKind {
    FactKind::BallContact {
        first: a.min(b).to_owned(),
        second: a.max(b).to_owned(),
    }
}

fn apply_rail_roll(
    table: Option<Res<ActiveTable>>,
    mut events: MessageReader<ContactForceEvent>,
    mut balls: Query<(&mut ImpactState, &mut Velocity), With<Ball>>,
) {
    let Some(table) = table else { return };
    let scale = table.setup.cloth.rail_roll_loss_scale;
    if scale == 1.0 {
        events.clear();
        return;
    }
    // Apply the optional adjustment once per ball. Use the strongest contact
    // at rounded jaws. A simultaneous ball impact rules out rescaling the
    // combined spin change and ends any earlier rebound slide.
    let mut impacts = BTreeMap::new();
    for event in events.read().filter(|e| e.started) {
        let (a, b) = (event.collider1, event.collider2);
        let ball = match (balls.contains(a), balls.contains(b)) {
            (true, true) => {
                impacts.insert(a, None);
                impacts.insert(b, None);
                continue;
            }
            (true, false) => a,
            (false, true) => b,
            _ => continue,
        };
        let strongest = impacts.entry(ball).or_insert(Some(event));
        if strongest.is_some_and(|hit| hit.max_force_magnitude < event.max_force_magnitude) {
            *strongest = Some(event);
        }
    }
    for (ball, impact) in impacts {
        let Ok((mut roll, mut velocity)) = balls.get_mut(ball) else {
            continue;
        };
        if roll.coupled {
            continue;
        }
        roll.sliding = impact.is_some();
        let Some(hit) = impact else { continue };
        if table.setup.cloth.rail_friction == 0.0 {
            continue;
        }
        // Roll into the rail is about its tangent. Preserve the other two
        // components, which together describe the along-rail friction torque.
        let axis = Vec3::Y.cross(hit.max_force_direction).normalize_or_zero();
        let incoming = roll.incoming.angular.dot(axis);
        let outgoing = velocity.angular.dot(axis);
        let loss = incoming - outgoing;
        if incoming * loss > 0.0 {
            // A gripping contact may already have crossed zero. Extra damping
            // must not amplify that reversal, even at the highest setting.
            let limit = incoming.abs().max(loss.abs());
            let scaled = (scale * loss.abs()).min(limit).copysign(loss);
            velocity.angular += axis * (loss - scaled);
        }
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
    if state.moving {
        pocket::advance(&mut state.returns, &state.paths);
        // Keep the actual orientation when dragging a parked ball back out
        // of the tray. Do not add its travel below the table to shot metrics.
        for returned in &state.returns {
            let entry = state.balls.get_mut(&returned.id).unwrap();
            entry.previous_rotation = returned.previous.rotation.to_array();
            entry.rotation = returned.pose.rotation.to_array();
        }
    }
    let tick = state.tick;
    let mut any_moving = false;
    for (entity, ball, mut impact, mut transform, mut velocity) in &mut balls {
        if state.cloth_moving
            && let Some(end) = impact.free_end
        {
            // Restore the endpoint after sweeping at the mean velocity. Use
            // one displacement so float rounding in Rapier's small substeps
            // cannot swallow the last few micrometres of a slow roll.
            impact.finish(end, &mut transform, &mut velocity);
        }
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
                    impact.incoming.linear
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
            let returned = ReturnedBall::enter(ball.id.clone(), index, entry, &state.paths[index]);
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
    // Stable ordering also covers simultaneous independent contacts reported by Rapier.
    state
        .facts
        .sort_by(|a, b| fact_key(&a.kind).cmp(&fact_key(&b.kind)));
    // A pair may generate impulses on several internal contact substeps.
    state.facts.dedup();
    state.impacts.sort_by(|a, b| {
        a.time_in_tick
            .total_cmp(&b.time_in_tick)
            .then(a.ball.cmp(&b.ball))
            .then(a.kind.cmp(&b.kind))
    });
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

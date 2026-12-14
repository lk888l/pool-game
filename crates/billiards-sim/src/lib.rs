//! Fixed-step billiard dynamics. All physics coordinates and velocities use SI units.
mod cloth;
mod cluster;
mod cue;
mod cushion;
pub mod pocket;

use pocket::{BallPose, PocketPath, ReturnedBall};

use std::collections::{BTreeMap, BTreeSet};

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_rapier3d::{prelude::*, rapier::geometry::is_bouncy};
use billiards_domain::{
    BallFriction, BallId, BallRole, BallSpec, ClothSpec, FactKind, Pocket, Point, RailId, Setup,
    ShotCommand, ShotFact, TableGeometry,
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
    pub angular_velocity: [f32; 3],
    pub rotation: [f32; 4],
    pub pocketed: bool,
}

impl BallState {
    fn at_rest(position: Point, rotation: [f32; 4]) -> Self {
        Self {
            position,
            previous_position: position,
            rotation,
            previous_rotation: rotation,
            previous_velocity: Point::default(),
            velocity: Point::default(),
            angular_velocity: [0.0; 3],
            pocketed: false,
        }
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
    pub moving: bool,
    // The cloth can become still while balls are still travelling beneath it.
    cloth_moving: bool,
    tick: u64,
    bed: Option<(TableGeometry, f32)>,
    placed: BTreeSet<BallId>,
    skip_spin: bool,
}

impl SimState {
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
        if ball.pocketed {
            let returned = self.returns.iter().find(|b| b.id == id)?;
            return Some([returned.previous, returned.pose]);
        }
        let r = self.bed.as_ref()?.1;
        let pose = |p: Point, q| BallPose {
            position: Vec3::new(p.x, r, p.z),
            rotation: Quat::from_array(q),
        };
        Some([
            pose(ball.previous_position, ball.previous_rotation),
            pose(ball.position, ball.rotation),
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
                ball.pocketed
                    || (ball.velocity == Point::default()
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
        let Some((geometry, radius)) = &self.bed else {
            return false;
        };
        occupied.all(|other| (at - other).length() >= 2.0 * radius)
            && geometry.supports_ball(at, *radius)
    }

    pub fn can_place(&self, id: &str, at: Point) -> bool {
        !self.moving
            && self.balls.contains_key(id)
            && self.fits(
                at,
                self.balls.iter().filter_map(|(other, ball)| {
                    (other != id && !ball.pocketed).then_some(ball.position)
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
        if self.moving || white.pocketed || self.balls.len() < 2 {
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
    shot: Option<ShotCommand>,
    cloth: Option<ClothSpec>,
}

impl SimControl {
    pub fn reset(&mut self, setup: Setup) {
        self.setup = Some(setup);
        self.shot = None;
        self.cloth = None;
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
struct Rail(RailId);

#[derive(Component, Default)]
struct ImpactState {
    incoming: Velocity,
    /// End of the exact free trajectory. Any impulse invalidates it.
    free_end: Option<Velocity>,
    start: Transform,
    sliding: bool,
    /// The compliant sphere solver owns this body's pose and contacts this tick.
    coupled: bool,
}

impl ImpactState {
    /// Integrate the two constant-velocity intervals either side of a single
    /// impulse. This keeps the rendered pose and the next tick's contact
    /// geometry consistent with the corrected velocities.
    fn pose_after(&self, at: f32, outgoing: &Velocity) -> Transform {
        let remaining = DT - at;
        Transform {
            translation: self.start.translation
                + self.incoming.linear * at
                + outgoing.linear * remaining,
            rotation: (Quat::from_scaled_axis(outgoing.angular * remaining)
                * Quat::from_scaled_axis(self.incoming.angular * at)
                * self.start.rotation)
                .normalize(),
            ..self.start
        }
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
                // freezes a shared midpoint for its solve (see resolve_isolated_pairs).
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
            // Keep the collision outline in the bed plane. At the elevated nose
            // the same along-rail force changes both sidespin and rolling spin.
            // Aim the normal through the centre so a smooth rail adds no torque.
            let sign = if ball_one { 1.0 } else { -1.0 };
            let center = bodies[if ball_one { a } else { b }].translation();
            let horizontal = (1.0 - NOSE_LIFT * NOSE_LIFT).sqrt();
            normal = normal * horizontal + Vec3::Y * (sign * NOSE_LIFT);
            let nose = center + normal * (sign * table.setup.table.ball_radius_m);
            contact.set_normal(normal);
            if let Some(hits) = contact.solver_contacts_mut() {
                for hit in hits {
                    // Rapier measures the lever arm to the midpoint. Keep the
                    // horizontal gap and the contact point independent of depth.
                    hit.dist *= horizontal;
                    let offset = normal * (0.5 * hit.dist);
                    hit.anchor1 = nose - offset;
                    hit.anchor2 = nose + offset;
                }
            }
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
                    collect_contacts,
                    resolve_isolated_pairs,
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
    let Some(setup) = control.setup.take() else {
        return;
    };
    for entity in &old {
        commands.entity(entity).despawn();
    }
    *state = SimState::default();
    let radius = setup.table.ball_radius_m;
    let geometry = setup.table.geometry();
    for rail in &geometry.rails {
        // Detect contact at the visible outline. Only the solver lifts the nose.
        let vertices = rail
            .face
            .iter()
            .map(|p| Vec3::new(p.x, radius, p.z))
            .collect();
        commands.spawn((
            SimEntity,
            Rail(rail.id.clone()),
            RigidBody::Fixed,
            Transform::IDENTITY,
            Collider::polyline(vertices, None),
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
    state.bed = Some((geometry, radius));
    for spec in &setup.practice.balls {
        let pose = BallState::at_rest(spec.position, Quat::IDENTITY.to_array());
        spawn_ball(&mut commands, &setup, spec, &pose);
        state.balls.insert(spec.id.clone(), pose);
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
        LockedAxes::TRANSLATION_LOCKED_Y,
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
            && let Some(initial) = cue::launch(
                shot,
                table.setup.table.ball_radius_m,
                table.setup.cloth.max_speed_mps,
            )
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
    mut balls: Query<(&mut Velocity, &mut ImpactState)>,
) {
    let Some(table) = table else { return };
    if state.cloth_moving {
        for (mut velocity, mut roll) in &mut balls {
            let after_rail = state.tick > 1 && roll.sliding;
            let (mean, sliding) = cloth::advance(
                &mut velocity,
                table.setup.table.ball_radius_m,
                &table.setup.cloth,
                DT,
                after_rail,
            );
            roll.sliding = after_rail && sliding;
            roll.free_end = Some(*velocity);
            roll.incoming = mean;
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
            }
            impact.incoming = *velocity;
            impact.start = *pose;
            impact.coupled = false;
        }
    }
}

fn ball_contact(a: &str, b: &str) -> FactKind {
    FactKind::BallContact {
        first: a.min(b).to_owned(),
        second: a.max(b).to_owned(),
    }
}

fn collect_contacts(
    mut events: MessageReader<ContactForceEvent>,
    mut balls: Query<(&Ball, &mut ImpactState)>,
    rails: Query<&Rail>,
    mut state: ResMut<SimState>,
) {
    let tick = state.tick;
    for event in events.read() {
        let (a, b) = (event.collider1, event.collider2);
        for id in [a, b] {
            if let Ok((_, mut impact)) = balls.get_mut(id)
                && !impact.coupled
            {
                impact.free_end = None;
            }
        }
        if !event.started {
            continue;
        }
        let kind = match (balls.get(a), balls.get(b), rails.get(a), rails.get(b)) {
            (Ok((one, x)), Ok((two, y)), _, _) if !x.coupled && !y.coupled => {
                ball_contact(&one.id, &two.id)
            }
            (Ok((ball, _)), _, _, Ok(rail)) | (_, Ok((ball, _)), Ok(rail), _) => {
                FactKind::RailContact {
                    ball: ball.id.clone(),
                    rail: rail.0.clone(),
                }
            }
            _ => continue,
        };
        state.facts.push(ShotFact { tick, kind });
    }
}

/// Rapier 0.36 uses a single midpoint for both lever arms. On a cut, the
/// sampled centres can already be past the true contact normal. Even a smooth
/// collision then generates torque, and side spin leaks into normal speed.
/// Reconstruct the first-touch time and impulse for a single ball pair or
/// cushion. Multiple contacts still require a coupled solve.
fn resolve_isolated_pairs(
    table: Option<Res<ActiveTable>>,
    state: Res<SimState>,
    rails: Query<&Rail>,
    mut events: MessageReader<ContactForceEvent>,
    mut balls: Query<(&ImpactState, &mut Velocity, &mut Transform)>,
) {
    let Some(table) = table else { return };
    let mut single = BTreeMap::new();
    for hit in events.read() {
        for id in [hit.collider1, hit.collider2] {
            if balls.contains(id) {
                single
                    .entry(id)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(hit));
            }
        }
    }
    let radius = table.setup.table.ball_radius_m;
    for (&id, hit) in &single {
        let Some(hit) = hit else { continue };
        if !hit.started {
            continue;
        }
        let other = if id == hit.collider1 {
            hit.collider2
        } else {
            hit.collider1
        };
        if let Ok(rail) = rails.get(other) {
            if let Some((geometry, _)) = &state.bed
                && let Some(profile) = geometry.rails.iter().find(|r| r.id == rail.0)
                && let Ok((impact, mut velocity, mut pose)) = balls.get_mut(id)
                && let Some((out, end)) =
                    cushion::rebound(impact, &profile.face, radius, &table.setup.cloth)
            {
                *velocity = out;
                *pose = end;
            }
            continue;
        }
        if id != hit.collider1 || !matches!(single.get(&hit.collider2), Some(Some(_))) {
            continue;
        }
        let Ok([(one, mut va, mut pose_a), (two, mut vb, mut pose_b)]) =
            balls.get_many_mut([id, hit.collider2])
        else {
            continue;
        };
        if one.coupled || two.coupled {
            continue;
        }
        let (a, b) = (one.incoming, two.incoming);
        let approach = a.linear - b.linear;
        let separation = two.start.translation - one.start.translation;
        let Some((at, n)) = sphere_touch(separation, approach, 2. * radius) else {
            continue;
        };
        let closing = approach.dot(n);
        if closing <= 0.0 {
            continue;
        }
        let normal_speed = 0.5 * closing * (1. + ball_restitution(&table.setup.cloth, closing));
        let relative = approach + (a.angular + b.angular).cross(n * radius);
        let slip = relative.reject_from_normalized(n);
        let limit = normal_speed * ball_grip(&table.setup.cloth, slip.length());
        // For equal solid spheres, J/m removes 7 J/m of relative surface
        // speed. Grip can stop slip but must never drive it past zero.
        let tangent = (slip / 7.0).clamp_length_max(limit);
        let delta = n * normal_speed + tangent.with_y(0.);
        let spin = tangent.cross(n) * (2.5 / radius);
        va.linear = a.linear - delta;
        vb.linear = b.linear + delta;
        va.angular = a.angular + spin;
        vb.angular = b.angular + spin;
        if (-DT / SUBSTEPS as f32..=DT).contains(&at) {
            *pose_a = one.pose_after(at, &va);
            *pose_b = two.pose_after(at, &vb);
        }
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
    mut balls: Query<(Entity, &Ball, &ImpactState, &mut Transform, &mut Velocity)>,
    mut state: ResMut<SimState>,
) {
    let state = &mut *state;
    let Some((geometry, r)) = &state.bed else {
        return;
    };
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
    for (entity, ball, impact, mut transform, mut velocity) in &mut balls {
        if state.cloth_moving
            && let Some(end) = impact.free_end
        {
            // Restore the endpoint after sweeping at the mean velocity. Use
            // one displacement so float rounding in Rapier's small substeps
            // cannot swallow the last few micrometres of a slow roll.
            *transform = impact.pose_after(DT, &end);
            *velocity = end;
        }
        for other in &mut state.returns {
            if other.pose.position.y > -*r
                && other.pose.position.distance_squared(transform.translation) < (2. * *r).powi(2)
                && other.meet_on_cloth(
                    &state.paths[other.pocket],
                    &mut transform.translation,
                    &mut velocity.linear,
                )
            {
                state.facts.push(ShotFact {
                    tick,
                    kind: ball_contact(&ball.id, &other.id),
                });
            }
        }
        let entry = state
            .balls
            .get_mut(&ball.id)
            .expect("active ball has a snapshot");
        entry.previous_position = entry.position;
        entry.previous_rotation = entry.rotation;
        entry.previous_velocity = entry.velocity;
        // Rapier still drains mass events while idle, but its writeback can
        // re-normalize a quaternion. Keep the exact settled or edited pose.
        if !state.moving {
            continue;
        }
        entry.position = point(transform.translation);
        entry.rotation = transform.rotation.to_array();
        entry.velocity = point(velocity.linear);
        entry.angular_velocity = velocity.angular.to_array();
        let pocket = geometry.pockets.iter().enumerate().find(|(i, p)| {
            state.paths[*i].captures(entry, geometry)
                || crosses(entry.previous_position, entry.position, p)
        });
        if let Some((index, pocket)) = pocket {
            // Preserve the exact velocity and spin before retiring the planar
            // body. The shot report continues to measure just the cloth path.
            pocket::receive(
                &mut state.returns,
                ReturnedBall::enter(ball.id.clone(), index, entry, *r),
            );
            entry.pocketed = true;
            entry.velocity = point(Vec3::ZERO);
            entry.angular_velocity = [0.0; 3];
            commands.entity(entity).despawn();
            state.facts.push(ShotFact {
                tick,
                kind: FactKind::Pocketed {
                    ball: ball.id.clone(),
                    pocket: pocket.id.clone(),
                },
            });
        } else {
            any_moving |= velocity.linear != Vec3::ZERO || velocity.angular != Vec3::ZERO;
        }
    }
    // Stable ordering also covers simultaneous independent contacts reported by Rapier.
    state
        .facts
        .sort_by(|a, b| fact_key(&a.kind).cmp(&fact_key(&b.kind)));
    // A pair may generate impulses on several internal contact substeps.
    state.facts.dedup();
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
        FactKind::Settled => (3, "", ""),
    }
}

//! Fixed-step billiard dynamics. All physics coordinates and velocities use SI units.
mod cloth;

use std::collections::BTreeMap;

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_rapier3d::{prelude::*, rapier::geometry::is_bouncy};
use billiards_domain::{
    BallFriction, BallId, BallRole, ClothSpec, FactKind, Pocket, Point, RailId, Setup, ShotCommand,
    ShotFact, TableGeometry,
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

#[derive(Resource, Default)]
pub struct SimState {
    pub balls: BTreeMap<BallId, BallState>,
    /// Cleared at the next fixed step. Ticks are relative to the current shot.
    pub facts: Vec<ShotFact>,
    pub moving: bool,
    tick: u64,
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
    geometry: TableGeometry,
}

#[derive(Component)]
struct SimEntity;

#[derive(Component)]
#[require(RailRoll)]
struct Ball {
    id: BallId,
    cue: bool,
}

#[derive(Component)]
struct Rail(RailId);

#[derive(Component, Default)]
struct RailRoll {
    incoming: Vec3,
    sliding: bool,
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
/// Only adjust a new contact within one substep, never an existing cluster.
fn impact_normal(separation: Vec3, approach: Vec3, diameter: f32) -> Option<Vec3> {
    let closing = separation.dot(approach);
    let gap = separation.length_squared() - diameter * diameter;
    let disc = closing * closing - approach.length_squared() * gap;
    if closing <= 0.0 || disc < 0.0 {
        return None;
    }
    let t = gap / (closing + disc.sqrt());
    (t.abs() <= DT / SUBSTEPS as f32 + 1e-6).then(|| (separation - approach * t).normalize())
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
            if fresh && let Some(at_touch) = impact_normal(q - p, approach, 2.0 * radius) {
                normal = at_touch;
                // Keep the lever arms radial. Rotating only the normal would
                // introduce a spurious torque even on frictionless collisions.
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
            let loss = cloth.impact_loss_fraction(approach.dot(normal));
            let mu = match cloth.ball_friction {
                BallFriction::Frictionless => 0.0,
                BallFriction::Alciatore => {
                    // TP A-14 uses the relative *surface* speed, including both spins.
                    let relative =
                        bodies[a].velocity_at_point(point_a) - bodies[b].velocity_at_point(point_b);
                    let slip = (relative - normal * relative.dot(normal)).length();
                    cloth.ball_friction_scale * (0.009951 + 0.108 * (-1.088 * slip).exp())
                }
            };
            (
                cloth.ball_restitution - loss * cloth.ball_restitution_drop,
                mu,
            )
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
                PhysicsSet::StepSimulation.run_if(|state: Res<SimState>| state.moving),
            )
            .add_systems(
                FixedUpdate,
                (reset, strike, evolve_on_cloth)
                    .chain()
                    .after(SimSet::Input)
                    .before(PhysicsSet::SyncBackend),
            )
            .add_systems(
                FixedUpdate,
                remember_incoming_roll
                    .after(PhysicsSet::SyncBackend)
                    .before(PhysicsSet::StepSimulation),
            )
            .add_systems(
                FixedUpdate,
                (collect_contacts, apply_rail_roll, publish)
                    .chain()
                    .after(PhysicsSet::Writeback)
                    .before(SimSet::Output),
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
    for spec in &setup.practice.balls {
        let p = spec.position;
        commands.spawn((
            SimEntity,
            Ball {
                id: spec.id.clone(),
                cue: spec.role == BallRole::Cue,
            },
            Transform::from_xyz(p.x, radius, p.z),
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
        state.balls.insert(
            spec.id.clone(),
            BallState {
                position: p,
                previous_position: p,
                previous_rotation: Quat::IDENTITY.to_array(),
                previous_velocity: Point::default(),
                velocity: point(Vec3::ZERO),
                angular_velocity: [0.0; 3],
                rotation: Quat::IDENTITY.to_array(),
                pocketed: false,
            },
        );
    }
    commands.insert_resource(ActiveTable { setup, geometry });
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
        let direction = Vec3::new(shot.direction.x, 0.0, shot.direction.z).try_normalize();
        if !state.moving
            && shot.speed_mps.is_finite()
            && shot.speed_mps > 0.0
            && let Some(direction) = direction
            && let Some((_, mut velocity)) = balls.iter_mut().find(|(ball, _)| ball.cue)
        {
            velocity.linear = direction * shot.speed_mps.min(table.setup.cloth.max_speed_mps);
            velocity.angular = Vec3::ZERO;
            state.moving = true;
            state.tick = 0;
        }
    }
    if state.moving {
        state.tick += 1;
    }
}

fn evolve_on_cloth(
    table: Option<Res<ActiveTable>>,
    state: Res<SimState>,
    mut balls: Query<(&mut Velocity, &mut RailRoll)>,
) {
    let Some(table) = table else { return };
    if state.moving {
        for (mut velocity, mut roll) in &mut balls {
            let after_rail = state.tick > 1 && roll.sliding;
            let sliding = cloth::advance(
                &mut velocity,
                table.setup.table.ball_radius_m,
                &table.setup.cloth,
                DT,
                after_rail,
            );
            roll.sliding = after_rail && sliding;
        }
    }
}

// Sample after cloth traction, so only the solver's change is attributed to impact.
fn remember_incoming_roll(
    table: Option<Res<ActiveTable>>,
    state: Res<SimState>,
    mut balls: Query<(&Velocity, &mut RailRoll)>,
) {
    let Some(table) = table else { return };
    let cloth = &table.setup.cloth;
    if state.moving && cloth.rail_roll_loss_scale != 1.0 && cloth.rail_friction > 0.0 {
        for (velocity, mut roll) in &mut balls {
            roll.incoming = velocity.angular;
        }
    }
}

fn collect_contacts(
    mut events: MessageReader<ContactForceEvent>,
    balls: Query<&Ball>,
    rails: Query<&Rail>,
    mut state: ResMut<SimState>,
) {
    let tick = state.tick;
    for event in events.read().filter(|e| e.started) {
        let (a, b) = (event.collider1, event.collider2);
        let kind = match (balls.get(a), balls.get(b), rails.get(a), rails.get(b)) {
            (Ok(one), Ok(two), _, _) => {
                let (first, second) = if one.id <= two.id {
                    (one, two)
                } else {
                    (two, one)
                };
                FactKind::BallContact {
                    first: first.id.clone(),
                    second: second.id.clone(),
                }
            }
            (Ok(ball), _, _, Ok(rail)) | (_, Ok(ball), Ok(rail), _) => FactKind::RailContact {
                ball: ball.id.clone(),
                rail: rail.0.clone(),
            },
            _ => continue,
        };
        state.facts.push(ShotFact { tick, kind });
    }
}

fn apply_rail_roll(
    table: Option<Res<ActiveTable>>,
    mut events: MessageReader<ContactForceEvent>,
    mut balls: Query<(&mut RailRoll, &mut Velocity), With<Ball>>,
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
        roll.sliding = impact.is_some();
        let Some(hit) = impact else { continue };
        if table.setup.cloth.rail_friction == 0.0 {
            continue;
        }
        // Roll into the rail is about its tangent. Preserve the other two
        // components, which together describe the along-rail friction torque.
        let axis = Vec3::Y.cross(hit.max_force_direction).normalize_or_zero();
        let incoming = roll.incoming.dot(axis);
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
    table: Option<Res<ActiveTable>>,
    balls: Query<(Entity, &Ball, &Transform, &Velocity)>,
    mut state: ResMut<SimState>,
) {
    let Some(table) = table else { return };
    let tick = state.tick;
    let mut any_moving = false;
    for (entity, ball, transform, velocity) in &balls {
        let entry = state
            .balls
            .get_mut(&ball.id)
            .expect("active ball has a snapshot");
        entry.previous_position = entry.position;
        entry.previous_rotation = entry.rotation;
        entry.previous_velocity = entry.velocity;
        entry.position = point(transform.translation);
        entry.rotation = transform.rotation.to_array();
        entry.velocity = point(velocity.linear);
        entry.angular_velocity = velocity.angular.to_array();
        let pocket = table
            .geometry
            .pockets
            .iter()
            .find(|p| crosses(entry.previous_position, entry.position, p));
        if let Some(pocket) = pocket {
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

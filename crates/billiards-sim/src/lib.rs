//! Fixed-step billiard dynamics. All physics coordinates and velocities use SI units.
mod cloth;

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;
use billiards_domain::{
    BallId, BallRole, FactKind, Pocket, Point, RailId, Setup, ShotCommand, ShotFact, TableGeometry,
};

pub const HZ: f64 = 240.0;
const DT: f32 = 1.0 / HZ as f32;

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
}

impl SimControl {
    pub fn reset(&mut self, setup: Setup) {
        self.setup = Some(setup);
        self.shot = None;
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
struct Ball {
    id: BallId,
    cue: bool,
}

#[derive(Component)]
struct Rail(RailId);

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
                substeps: 8,
            })
            .add_plugins(
                RapierPhysicsPlugin::<NoUserData>::default()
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
                (collect_contacts, publish)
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
        // With ball centers fixed at y = R, the nose profile is the complete contact surface.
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
            Friction::new(0.0),
            Restitution {
                coefficient: setup.cloth.rail_restitution,
                combine_rule: if setup.cloth.rail_restitution <= setup.cloth.ball_restitution {
                    CoefficientCombineRule::Min
                } else {
                    CoefficientCombineRule::Max
                },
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
            Friction::new(0.0),
            Restitution::coefficient(setup.cloth.ball_restitution),
            ActiveEvents::CONTACT_FORCE_EVENTS,
            ContactForceEventThreshold(0.0),
        ));
        state.balls.insert(
            spec.id.clone(),
            BallState {
                position: p,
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
    table: Option<Res<ActiveTable>>,
    mut balls: Query<(&Ball, &mut Velocity)>,
) {
    if let (Some(shot), Some(table)) = (control.shot.take(), table) {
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
    mut balls: Query<&mut Velocity, With<Ball>>,
) {
    let Some(table) = table else { return };
    if state.moving {
        for mut velocity in &mut balls {
            cloth::advance(
                &mut velocity,
                table.setup.table.ball_radius_m,
                &table.setup.cloth,
                DT,
            );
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
        let previous = entry.position;
        entry.position = point(transform.translation);
        entry.rotation = transform.rotation.to_array();
        entry.velocity = point(velocity.linear);
        entry.angular_velocity = velocity.angular.to_array();
        let pocket = table
            .geometry
            .pockets
            .iter()
            .find(|p| crosses(previous, entry.position, p));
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

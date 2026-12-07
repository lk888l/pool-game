//! A fixed-step billiards session shared by interactive and headless applications.

use std::sync::Arc;

use bevy::prelude::*;
use billiards_domain::{BallRole, Catalog, FactKind, Setup, ShotCommand, ShotFact};
use billiards_sim::{SimControl, SimSet, SimState, SimulationPlugin};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPhase {
    Ready,
    InMotion,
    AwaitReset,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShotReport {
    pub command: ShotCommand,
    /// In fixed-step order. Ticks are relative to this shot.
    pub facts: Vec<ShotFact>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ruling {
    Continue,
    AwaitReset,
}

/// Own match-specific state here. Physics IDs remain valid independently of Bevy entities.
pub trait RuleSet: Send + Sync + 'static {
    fn reset(&mut self, _setup: &Setup) {}
    fn adjudicate(&mut self, setup: &Setup, report: &ShotReport) -> Ruling;
}

#[derive(Clone, Copy, Default)]
pub struct TrainingRules;

impl RuleSet for TrainingRules {
    fn adjudicate(&mut self, _setup: &Setup, report: &ShotReport) -> Ruling {
        if report
            .facts
            .iter()
            .any(|f| matches!(f.kind, FactKind::Pocketed { .. }))
        {
            Ruling::AwaitReset
        } else {
            Ruling::Continue
        }
    }
}

#[derive(Resource)]
pub struct Session {
    catalog: Arc<Catalog>,
    index: usize,
    setup: Setup,
    phase: SessionPhase,
    last_report: Option<ShotReport>,
    /// Changes when a new layout is requested, including a reset of the same layout.
    generation: u64,
    reset_pending: bool,
    queued_shot: Option<ShotCommand>,
    active_shot: Option<ShotReport>,
}

impl Session {
    fn new(catalog: Arc<Catalog>) -> Self {
        Self {
            setup: catalog.setup(0).expect("validated catalog has a practice"),
            catalog,
            index: 0,
            phase: SessionPhase::Ready,
            last_report: None,
            generation: 0,
            reset_pending: true,
            queued_shot: None,
            active_shot: None,
        }
    }

    pub fn practice_index(&self) -> usize {
        self.index
    }

    pub fn practice_count(&self) -> usize {
        self.catalog.practice_count()
    }

    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    pub fn phase(&self) -> SessionPhase {
        self.phase
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn last_report(&self) -> Option<&ShotReport> {
        self.last_report.as_ref()
    }

    /// Queue exactly one physical shot. Invalid or out-of-turn input has no effect.
    pub fn shoot(&mut self, mut command: ShotCommand) -> bool {
        if self.phase != SessionPhase::Ready
            || !command.speed_mps.is_finite()
            || command.speed_mps <= 0.0
            || command.speed_mps > self.setup.cloth.max_speed_mps
        {
            return false;
        }
        let length = command.direction.x.hypot(command.direction.z);
        if !length.is_finite() || length <= f32::EPSILON {
            return false;
        }
        command.direction.x /= length;
        command.direction.z /= length;
        self.queued_shot = Some(command);
        self.phase = SessionPhase::InMotion;
        true
    }

    /// Restore the selected practice, cancelling in-flight and unconsumed commands.
    pub fn reset(&mut self) {
        self.reset_pending = true;
        self.queued_shot = None;
        self.active_shot = None;
        self.last_report = None;
        self.phase = SessionPhase::Ready;
        self.generation += 1;
    }

    pub fn select(&mut self, index: usize) -> bool {
        let Some(setup) = self.catalog.setup(index) else {
            return false;
        };
        self.index = index;
        self.setup = setup;
        self.reset();
        true
    }
}

/// Adds the simulation and game session to a host with Bevy's time plugin.
pub struct GamePlugin<R = TrainingRules> {
    catalog: Arc<Catalog>,
    rules: R,
}

impl GamePlugin<TrainingRules> {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            catalog: Arc::new(catalog),
            rules: TrainingRules,
        }
    }
}

impl<R> GamePlugin<R> {
    pub fn with_rules<T: RuleSet + Clone>(self, rules: T) -> GamePlugin<T> {
        GamePlugin {
            catalog: self.catalog,
            rules,
        }
    }
}

#[derive(Resource)]
struct Rules<R: RuleSet>(R);

impl<R: RuleSet + Clone> Plugin for GamePlugin<R> {
    fn build(&self, app: &mut App) {
        app.add_plugins(SimulationPlugin)
            .insert_resource(Session::new(Arc::clone(&self.catalog)))
            .insert_resource(Rules(self.rules.clone()))
            .add_systems(FixedUpdate, submit::<R>.in_set(SimSet::Input))
            .add_systems(FixedUpdate, collect::<R>.in_set(SimSet::Output));
    }
}

fn submit<R: RuleSet>(
    mut session: ResMut<Session>,
    mut control: ResMut<SimControl>,
    mut rules: ResMut<Rules<R>>,
) {
    if std::mem::take(&mut session.reset_pending) {
        rules.0.reset(&session.setup);
        control.reset(session.setup.clone());
    }
    if let Some(command) = session.queued_shot.take() {
        session.active_shot = Some(ShotReport {
            command,
            facts: Vec::new(),
        });
        control.strike(command);
    }
}

fn collect<R: RuleSet>(
    mut session: ResMut<Session>,
    sim: Res<SimState>,
    mut rules: ResMut<Rules<R>>,
) {
    let Some(report) = &mut session.active_shot else {
        return;
    };
    report.facts.extend_from_slice(&sim.facts);
    if sim
        .facts
        .iter()
        .any(|f| matches!(f.kind, FactKind::Settled))
    {
        let report = session.active_shot.take().unwrap();
        let ruling = rules.0.adjudicate(&session.setup, &report);
        // A cue ball must be on the bed before any rule may grant another stroke.
        let cue_available = session
            .setup
            .practice
            .balls
            .iter()
            .filter(|b| b.role == BallRole::Cue)
            .any(|b| sim.balls.get(&b.id).is_some_and(|state| !state.pocketed));
        session.phase = if ruling == Ruling::Continue && cue_available {
            SessionPhase::Ready
        } else {
            SessionPhase::AwaitReset
        };
        session.last_report = Some(report);
    }
}

//! A fixed-step billiards session shared by interactive and headless applications.

mod rack;
pub use rack::Rack;
use rack::{RackBuilder, RackState};

use std::sync::Arc;

use bevy::prelude::*;
use billiards_domain::{
    Catalog, ClothSpec, FactKind, Point, PracticeSpec, Setup, ShotCommand, ShotFact, TableSpec,
};
use billiards_sim::{
    Impact, ImpactKind, RestingLayout, SimControl, SimSet, SimState, SimulationPlugin,
};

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
    pub impacts: Vec<Impact>,
    /// Translational speed immediately after the first slate reaction.
    pub launch_speed_mps: f32,
    /// Maximum sampled clearance under the cue ball, in metres.
    pub cue_peak_m: f32,
    /// Sum of 3D tick-to-tick displacements, excluding pocket descent.
    pub cue_path_m: f32,
    /// Total speeds bracketing the cue ball's first cushion contact. Includes
    /// motion along the rail, so their ratio is not the normal restitution.
    pub first_cue_rail_mps: Option<[f32; 2]>,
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
    fn adjudicate(&mut self, _setup: &Setup, _report: &ShotReport) -> Ruling {
        Ruling::Continue
    }
}

#[derive(Clone)]
enum Layout {
    Opening,
    Saved(Box<RestingLayout>),
}

/// A practice and its actual resting poses. Table calibration and match
/// adjudication are deliberately outside the scope of a practice snapshot.
pub struct PracticeSnapshot {
    catalog: Arc<Catalog>,
    index: usize,
    practice: PracticeSpec,
    rack: RackState,
    layout: Layout,
}

#[derive(Resource)]
pub struct Session {
    catalog: Arc<Catalog>,
    index: usize,
    setup: Setup,
    rack: RackState,
    racks: RackBuilder,
    phase: SessionPhase,
    last_report: Option<ShotReport>,
    /// Changes when a new layout is requested, including a reset of the same layout.
    generation: u64,
    pending_layout: Option<Layout>,
    queued_shot: Option<(ShotCommand, u32)>,
    active_shot: Option<ShotReport>,
}

impl Session {
    fn new(catalog: Arc<Catalog>, seed: u64) -> Self {
        let mut setup = catalog.setup(0).expect("validated catalog has a practice");
        let mut racks = RackBuilder::new(seed);
        Self {
            rack: racks.opening(&mut setup),
            racks,
            setup,
            catalog,
            index: 0,
            phase: SessionPhase::Ready,
            last_report: None,
            generation: 0,
            pending_layout: Some(Layout::Opening),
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

    /// The selected ball set survives manual edits and shuffles. Custom drills
    /// without a full set keep their own identities and have no rack menu.
    pub fn current_rack(&self) -> Option<Rack> {
        self.rack.selected
    }

    /// A stationary template survives cue placement and the opening stroke.
    pub fn rack_template(&self) -> Option<Rack> {
        self.rack.paper.filter(|_| !self.rack.removed)
    }

    /// Rebuild the actual set of bodies, including the cue and any potted
    /// balls. Omitted numbers are out of play, never marked as pocketed.
    pub fn rerack(&mut self, rack: Rack) -> bool {
        if self.rack.selected.is_none() || self.phase != SessionPhase::Ready || self.reset_pending()
        {
            return false;
        }
        let Some(state) = self.racks.arrange(rack, &mut self.setup) else {
            return false;
        };
        self.rack = state;
        self.reset();
        true
    }

    /// The catalog remains the source of defaults even after interactive tuning.
    pub fn original_cloth(&self) -> ClothSpec {
        self.catalog
            .setup(self.index)
            .expect("active practice")
            .cloth
    }

    /// Keep the current layout, orientation and report. The simulator receives
    /// the calibration with the next command, never halfway through a shot.
    pub fn set_cloth(&mut self, cloth: ClothSpec) -> bool {
        if self.phase == SessionPhase::InMotion
            || cloth.id != self.setup.cloth.id
            || cloth.validate().is_err()
        {
            return false;
        }
        self.setup.cloth = cloth;
        true
    }

    pub fn phase(&self) -> SessionPhase {
        self.phase
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Until the next fixed tick, the published poses still belong to the old layout.
    pub fn reset_pending(&self) -> bool {
        self.pending_layout.is_some()
    }

    /// Capture the layout a shot would use now, including a rack requested
    /// on a frame that hasn't run a fixed step yet.
    pub fn practice_snapshot(&self, sim: &SimState) -> Option<PracticeSnapshot> {
        if self.phase != SessionPhase::Ready {
            return None;
        }
        let layout = match &self.pending_layout {
            Some(pending) => pending.clone(),
            None => Layout::Saved(Box::new(
                sim.resting_layout()
                    .filter(|layout| layout.matches(&self.setup))?,
            )),
        };
        Some(PracticeSnapshot {
            catalog: Arc::clone(&self.catalog),
            index: self.index,
            practice: self.setup.practice.clone(),
            rack: self.rack,
            layout,
        })
    }

    /// Start a fresh practice at the saved positions on the next fixed tick.
    /// Like reracking, this resets any state owned by the host's rules.
    pub fn restore_practice(&mut self, snapshot: &PracticeSnapshot) -> bool {
        if self.phase != SessionPhase::Ready || !Arc::ptr_eq(&self.catalog, &snapshot.catalog) {
            return false;
        }
        if self.index != snapshot.index {
            self.index = snapshot.index;
            self.setup = self.catalog.setup(self.index).expect("saved practice");
        }
        self.setup.practice.clone_from(&snapshot.practice);
        self.reset();
        self.rack = snapshot.rack;
        self.pending_layout = Some(snapshot.layout.clone());
        true
    }

    pub fn last_report(&self) -> Option<&ShotReport> {
        self.last_report.as_ref()
    }

    /// The report under construction, including the actual launch speed.
    /// Complete facts for the current step are available after SimSet::Output.
    pub fn active_report(&self) -> Option<&ShotReport> {
        self.active_shot.as_ref()
    }

    /// The normalized strike consumed at the start of this fixed step.
    pub fn active_command(&self) -> Option<ShotCommand> {
        self.active_report().map(|report| report.command)
    }

    /// Edits are only allowed between strokes on the currently published table.
    pub fn place_ball(&mut self, sim: &mut SimState, id: &str, at: Point) -> bool {
        if self.phase != SessionPhase::Ready || self.reset_pending() {
            return false;
        }
        let moved = sim
            .balls
            .get(id)
            .is_some_and(|b| b.removed() || b.position != at);
        if !sim.place_ball(id, at) {
            return false;
        }
        if moved && id != self.setup.practice.cue_ball().id {
            self.rack.removed = true;
        }
        true
    }

    /// Scatter every target, including pocketed balls, around the stationary cue.
    pub fn shuffle_objects(&mut self, sim: &mut SimState) -> bool {
        if self.phase != SessionPhase::Ready || self.reset_pending() {
            return false;
        }
        let table = &self.setup.table;
        let diameter = 2.0 * table.ball_radius_m;
        let length = table.length_m - diameter;
        let width = table.width_m - diameter;
        let practice = &self.setup.practice;
        // Bound sampling for unusually crowded custom tables. The simulation
        // accepts a complete layout or keeps the previous one intact.
        let candidates = (0..64 * practice.balls.len()).map(|_| {
            Point::new(
                (fastrand::f32() - 0.5) * length,
                (fastrand::f32() - 0.5) * width,
            )
        });
        let changed = sim.place_object_balls(&practice.cue_ball().id, candidates);
        self.rack.removed |= changed;
        changed
    }

    /// Queue exactly one physical shot. Invalid or out-of-turn input has no effect.
    pub fn shoot(&mut self, command: ShotCommand) -> bool {
        self.shoot_after_ticks(command, 0)
    }

    /// Reserve this shot now, skipping `ticks` fixed updates before launch.
    /// The report and simulator clocks still start at the actual strike.
    pub fn shoot_after_ticks(&mut self, command: ShotCommand, ticks: u32) -> bool {
        self.queue_shot(command, ticks).is_some()
    }

    /// Return the exact normalized command so the cue can follow it even
    /// before the first fixed step publishes the active shot.
    pub fn queue_shot(&mut self, mut command: ShotCommand, ticks: u32) -> Option<ShotCommand> {
        if self.phase != SessionPhase::Ready
            || !command.is_valid()
            || command.speed_mps > self.setup.cloth.max_speed_mps
        {
            return None;
        }
        let length = command.direction.length();
        command.direction.x /= length;
        command.direction.z /= length;
        self.queued_shot = Some((command, ticks));
        self.phase = SessionPhase::InMotion;
        Some(command)
    }

    /// Finish a shot which no longer has any translation or rolling spin.
    /// The usual fixed step will publish Settled and adjudicate the shot.
    pub fn skip_spin(&self, sim: &mut SimState) -> bool {
        self.active_shot.is_some() && sim.request_skip_spin()
    }

    /// Restore the selected practice, cancelling in-flight and unconsumed commands.
    pub fn reset(&mut self) {
        self.rack.removed = false;
        self.pending_layout = Some(Layout::Opening);
        self.queued_shot = None;
        self.active_shot = None;
        self.last_report = None;
        self.phase = SessionPhase::Ready;
        self.generation += 1;
    }

    pub fn select(&mut self, index: usize) -> bool {
        let Some(mut setup) = self.catalog.setup(index) else {
            return false;
        };
        self.index = index;
        self.rack = self.racks.opening(&mut setup);
        self.setup = setup;
        self.reset();
        true
    }
}

/// Adds the simulation and game session to a host with Bevy's time plugin.
pub struct GamePlugin<R = TrainingRules> {
    catalog: Arc<Catalog>,
    rack_seed: u64,
    rules: R,
}

impl GamePlugin<TrainingRules> {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            catalog: Arc::new(catalog),
            rack_seed: fastrand::u64(..),
            rules: TrainingRules,
        }
    }
}

impl<R> GamePlugin<R> {
    /// Reproduce an opening sequence without affecting manual shuffles.
    pub fn with_rack_seed(mut self, seed: u64) -> Self {
        self.rack_seed = seed;
        self
    }

    pub fn with_rules<T: RuleSet + Clone>(self, rules: T) -> GamePlugin<T> {
        GamePlugin {
            catalog: self.catalog,
            rack_seed: self.rack_seed,
            rules,
        }
    }
}

#[derive(Resource)]
struct Rules<R: RuleSet>(R);

impl<R: RuleSet + Clone> Plugin for GamePlugin<R> {
    fn build(&self, app: &mut App) {
        app.add_plugins(SimulationPlugin)
            .insert_resource(Session::new(Arc::clone(&self.catalog), self.rack_seed))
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
    if let Some(layout) = session.pending_layout.take() {
        rules.0.reset(&session.setup);
        match layout {
            Layout::Opening => control.reset(session.setup.clone()),
            Layout::Saved(saved) => {
                assert!(
                    control.restore(session.setup.clone(), *saved),
                    "snapshot validated against its own practice"
                );
            }
        }
    }
    if let Some((_, ticks)) = &mut session.queued_shot
        && *ticks > 0
    {
        *ticks -= 1;
        return;
    }
    if let Some((command, _)) = session.queued_shot.take() {
        session.active_shot = Some(ShotReport {
            command,
            facts: Vec::new(),
            impacts: Vec::new(),
            launch_speed_mps: billiards_sim::launch_velocity(
                command,
                session.setup.table.ball_radius_m,
                &session.setup.cloth,
            )
            .expect("accepted shot")
            .linear
            .length(),
            cue_peak_m: 0.,
            cue_path_m: 0.,
            first_cue_rail_mps: None,
        });
        control.set_cloth(session.setup.cloth.clone());
        control.strike(command);
    }
}

/// Search outwards only after all the other balls have finished moving.
fn respot_cue(sim: &mut SimState, table: &TableSpec, id: &str) -> bool {
    if sim.place_ball(id, Point::default()) {
        return true;
    }
    let step = table.ball_radius_m * 0.5;
    let limit = (table.length_m.hypot(table.width_m) * 0.5 / step).ceil() as usize;
    for ring in 1..=limit {
        let radius = ring as f32 * step;
        let samples = 8 * ring;
        for i in 0..samples {
            let angle = std::f32::consts::TAU * i as f32 / samples as f32;
            if sim.place_ball(id, Point::new(angle.cos(), angle.sin()) * radius) {
                return true;
            }
        }
    }
    false
}

fn collect<R: RuleSet>(
    mut session: ResMut<Session>,
    mut sim: ResMut<SimState>,
    mut rules: ResMut<Rules<R>>,
) {
    let session = &mut *session;
    let Some(report) = &mut session.active_shot else {
        return;
    };
    let cue = session.setup.practice.cue_ball();
    if let Some(pose) = sim.balls.get(&cue.id) {
        report.cue_peak_m = report.cue_peak_m.max(pose.height);
        let just_removed = sim.facts.iter().any(|event| {
            matches!(&event.kind, FactKind::Pocketed { ball, .. } | FactKind::OutOfBounds { ball }
                if *ball == cue.id)
        });
        if !pose.removed() || just_removed {
            let ground = (pose.position - pose.previous_position).length();
            report.cue_path_m += ground.hypot(pose.height - pose.previous_height);
        }
    }
    report.facts.extend_from_slice(&sim.facts);
    Impact::append_ordered(&mut report.impacts, &sim.impacts);
    let cue_rail = |hit: &Impact| {
        hit.ball == cue.id && matches!(hit.kind, ImpactKind::Cushion | ImpactKind::Jaw)
    };
    if sim.impacts.iter().any(cue_rail) {
        // In a pocket the second facing can unload before the first.
        report.first_cue_rail_mps = report
            .impacts
            .iter()
            .find(|h| cue_rail(h))
            .map(|hit| [hit.incoming.length(), hit.outgoing.length()]);
    }
    if sim
        .facts
        .iter()
        .any(|f| matches!(f.kind, FactKind::Settled))
    {
        let report = session.active_shot.take().unwrap();
        session.rack.removed = true;
        let ruling = rules.0.adjudicate(&session.setup, &report);
        // Record the actual pocket first. Re-spotting is outside the measured shot.
        session.phase = if ruling == Ruling::Continue
            && (!sim.balls[&cue.id].removed()
                || respot_cue(&mut sim, &session.setup.table, &cue.id))
        {
            SessionPhase::Ready
        } else {
            SessionPhase::AwaitReset
        };
        session.last_report = Some(report);
    }
}

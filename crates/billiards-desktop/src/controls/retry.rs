//! A playable address needs the physical table as well as the player's
//! uncorrected aim. A replay frame contains only the visible poses.
use super::{Controls, CueAim, QuickBreak, Replay, Session, SessionPhase, Settings};
use crate::settings::CueKind;
use bevy::prelude::*;
use billiards_game::PracticeSnapshot;
use billiards_sim::SimState;

struct Address {
    table: PracticeSnapshot,
    aim: CueAim,
    yaw: f32,
    elevation: f32,
    distance: f32,
    zoom: f32,
    cue: CueKind,
    borrowed: bool,
}

#[derive(Resource, Default)]
pub(super) struct Retry {
    pending: Option<(u64, Address)>,
    last: Option<Address>,
    pub requested: bool,
}

impl Retry {
    /// Called only for a shot accepted by the session, before the break cue
    /// is consumed and E/B reset for the following shot.
    pub fn prepare(
        &mut self,
        table: Option<PracticeSnapshot>,
        controls: &Controls,
        settings: &Settings,
        generation: u64,
    ) {
        self.pending = table.map(|table| {
            let address = Address {
                table,
                aim: controls.requested(),
                yaw: controls.yaw,
                elevation: controls.elevation,
                distance: controls.distance,
                zoom: controls.zoom,
                cue: settings.cue(),
                borrowed: settings.quick_break == QuickBreak::Armed,
            };
            (generation, address)
        });
    }

    pub fn request(&mut self) -> bool {
        self.requested = self.last.is_some();
        self.requested
    }
}

/// Commit on the same tick as the report, even if a replay is on screen.
/// Resetting an unfinished shot discards only that attempt.
pub(super) fn complete(mut retry: ResMut<Retry>, session: Res<Session>) {
    if let Some((generation, _)) = &retry.pending {
        if *generation != session.generation() {
            retry.pending = None;
        } else if session.phase() != SessionPhase::InMotion {
            retry.last = retry.pending.take().map(|(_, address)| address);
        }
    }
}

/// Switch the practice and the view just before the simulator rebuilds the
/// bodies. Frames without a fixed tick never display a default rack in between.
pub(super) fn restore(
    mut retry: ResMut<Retry>,
    mut session: ResMut<Session>,
    mut controls: ResMut<Controls>,
    mut settings: ResMut<Settings>,
    mut replay: ResMut<Replay>,
    sim: Res<SimState>,
) {
    if !retry.requested {
        return;
    }
    retry.requested = false;
    let Some(saved) = &retry.last else { return };
    if sim.moving || !session.restore_practice(&saved.table) {
        return;
    }
    settings.apply_to(&mut session);
    settings.restore_cue(saved.cue, saved.borrowed);
    replay.on_rerack(session.generation());
    let mut observer = controls.observer.take();
    if let Some(view) = &mut observer {
        view.stop_motion();
    }
    *controls = Controls {
        observer,
        generation: Some(session.generation()),
        yaw: saved.yaw,
        elevation: saved.elevation,
        distance: saved.distance,
        zoom: saved.zoom,
        tip: saved.aim.tip,
        cue_angle: saved.aim.angle,
        resolved: Some(saved.aim),
        ..default()
    };
}

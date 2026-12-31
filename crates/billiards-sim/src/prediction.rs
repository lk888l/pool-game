//! Read-only shot previews. The private world runs the same fixed-step systems
//! as a real shot, without Rapier's query index, game rules or presentation.
use super::*;
use bevy::ecs::schedule::SingleThreadedExecutor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Only the cue and its first target, from impact to their next contacts.
    First,
    /// Every moving ball from the strike until it leaves play or settles.
    All,
}

/// Sampled centres in table coordinates. Y is clearance above the cloth,
/// as in BallState. There are no entries for stationary balls or return paths.
pub type Paths = BTreeMap<BallId, Vec<Vec3>>;

pub struct Predictor {
    world: World,
    step: Schedule,
}

impl Default for Predictor {
    fn default() -> Self {
        let mut world = World::new();
        world.init_resource::<SimControl>();
        world.init_resource::<SimState>();
        world.init_resource::<contacts::Solver>();
        let mut step = Schedule::default();
        step.set_executor(SingleThreadedExecutor::new());
        step.add_systems((reset, strike, contacts::resolve, publish).chain());
        Self { world, step }
    }
}

impl Predictor {
    /// Reuse the world between requests. A superseded preview may be cancelled
    /// between any two ticks, even while a contact is still loaded.
    pub fn predict(
        &mut self,
        setup: Setup,
        layout: RestingLayout,
        shot: ShotCommand,
        scope: Scope,
        cancelled: impl Fn() -> bool,
    ) -> Option<Paths> {
        let shot = shot.normalized()?;
        let radius = setup.table.ball_radius_m;
        let cue = setup.practice.cue_ball().id.clone();
        let mut tracks = BTreeMap::new();
        if scope == Scope::All {
            for (id, ball) in &layout.balls {
                if !ball.removed() {
                    tracks.insert(id.clone(), Track::new(position(ball)));
                }
            }
        }
        let mut control = self.world.resource_mut::<SimControl>();
        if !control.restore(setup, layout) {
            return None;
        }
        control.strike(shot);
        loop {
            if cancelled() {
                return None;
            }
            self.step.run(&mut self.world);
            let state = self.world.resource::<SimState>();
            let solver = self.world.resource::<contacts::Solver>();
            for contacts::Touch { first, second } in solver.touches() {
                if tracks.is_empty() {
                    let Some(other) = second else { continue };
                    if first.0 == cue || other.0 == cue {
                        for (id, p) in [first, other] {
                            tracks.insert(id.to_owned(), Track::new(p - Vec3::Y * radius));
                        }
                    }
                    continue;
                }
                for (id, p) in [Some(first), second].into_iter().flatten() {
                    if let Some(track) = tracks.get_mut(id) {
                        track.sample(p - Vec3::Y * radius, scope == Scope::First);
                    }
                }
            }
            for (id, track) in &mut tracks {
                if !track.done {
                    let ball = &state.balls[id];
                    let stopped =
                        scope == Scope::First && !solver.in_contact() && ball.stationary();
                    track.sample(position(ball), ball.removed() || stopped);
                }
            }
            if !state.cloth_moving
                || state.only_spinning()
                || (!tracks.is_empty() && tracks.values().all(|t| t.done))
                || (tracks.is_empty() && state.balls[&cue].removed())
            {
                break;
            }
        }
        Some(
            tracks
                .into_iter()
                .filter(|(_, t)| t.points.len() > 1)
                .map(|(id, t)| (id, t.points))
                .collect(),
        )
    }
}

fn position(ball: &BallState) -> Vec3 {
    Vec3::new(ball.position.x, ball.height, ball.position.z)
}

struct Track {
    points: Vec<Vec3>,
    done: bool,
}

impl Track {
    fn new(p: Vec3) -> Self {
        Self {
            points: vec![p],
            done: false,
        }
    }

    fn sample(&mut self, p: Vec3, done: bool) {
        if !self.done {
            if self.points.last() != Some(&p) {
                self.points.push(p);
            }
            self.done = done;
        }
    }
}

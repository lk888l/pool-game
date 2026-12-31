//! Record poses and timed impulses without re-running physics on playback.
//! Sample after physics but before adjudication can re-spot the cue ball.
use std::collections::{BTreeMap, VecDeque};

use bevy::prelude::*;
use billiards_domain::{BallId, FactKind, TableSpec};
use billiards_game::{Rack, Session};
use billiards_sim::{
    HZ, Impact, SimSet, SimState,
    pocket::{BallPose, PocketPath},
};

use crate::{
    camera::OrbitCamera,
    chalk::{Chalk, Face},
    controls::{ADDRESS_GAP_M, Observer},
    delivery::Delivery,
    impact::CueImpact,
    settings::Settings,
};

pub const TEST_CUE_SECONDS: f64 = 0.4;

#[derive(Message, Clone)]
pub struct TableImpact(pub Impact);

pub struct ReplayPlugin;

impl Plugin for ReplayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Replay>()
            .add_message::<CueImpact>()
            .add_message::<TableImpact>()
            .add_systems(FixedUpdate, record.in_set(SimSet::Snapshot));
    }
}

// Keep idle intervals compact, including long periods of residual sidespin.
// A stationary ball needs no new samples as the other fifteen travel.
#[derive(Default)]
struct Track(Vec<(u64, Option<BallPose>)>);

impl Track {
    fn push(&mut self, tick: u64, pose: Option<BallPose>) {
        if let Some(&(last, previous)) = self.0.last() {
            if pose == previous {
                return;
            }
            if tick > last + 1 {
                self.0.push((tick - 1, previous));
            }
        }
        self.0.push((tick, pose));
    }

    fn at(&self, tick: f64) -> Option<BallPose> {
        let next = self.0.partition_point(|&(n, _)| n as f64 <= tick);
        let (n, pose) = *self.0.get(next.saturating_sub(1))?;
        let Some((_, Some(b))) = self.0.get(next) else {
            return pose;
        };
        pose.map(|a| a.interpolate(*b, (tick - n as f64) as f32))
    }
}

#[derive(Clone, Copy)]
pub struct Pot {
    pub time: f64,
    pub path: PocketPath,
}

/// Keep the recent hand motion, including pauses and reversals. Limiting the
/// pre-roll keeps a long wait at address out of the recording.
#[derive(Default)]
pub struct StrokeTrace {
    // The same timestamps describe axial travel and transverse bend.
    samples: VecDeque<(f64, Vec2)>,
    elapsed: f64,
    pub delivery: Delivery,
    /// Seconds after contact, independent of the replay player's clock.
    released_at: Option<f64>,
}

impl StrokeTrace {
    const KEEP: f64 = 1.5;

    pub fn sample(&mut self, dt: f32, gap: f32, bend_m: f32) {
        if self.samples.is_empty() {
            self.samples.push_back((0., Vec2::new(ADDRESS_GAP_M, 0.)));
        }
        self.elapsed += dt as f64;
        while self.samples.len() >= 2 && self.samples[1].0 <= self.elapsed - Self::KEEP {
            self.samples.pop_front();
        }
        self.samples
            .push_back((self.elapsed, Vec2::new(gap, bend_m)));
    }

    fn at(&self, before_hit: f64) -> Vec2 {
        let t = self.elapsed - before_hit;
        let i = self.samples.partition_point(|&(at, _)| at <= t);
        let Some(&(next, b)) = self.samples.get(i) else {
            return Vec2::ZERO;
        };
        if i == 0 {
            return b;
        }
        let (prev, a) = self.samples[i - 1];
        a.lerp(b, ((t - prev) / (next - prev)) as f32)
    }
}

pub struct Clip {
    paper: Option<Rack>,
    chalk: [Face; 2],
    /// Alternate recordings on new shots, keep the same takes on replay.
    pub audio_take: u32,
    pub impact: CueImpact,
    pub launch_speed_mps: f32,
    pub contacts: Vec<Impact>,
    pub anchor: Vec3,
    /// The player's sight line can differ from the shaft when applying side spin.
    pub camera: OrbitCamera,
    pub pots: Vec<Pot>,
    hand: Option<StrokeTrace>,
    tracks: BTreeMap<BallId, Track>,
    ticks: u64,
}

impl Clip {
    pub fn elapsed(&self) -> f64 {
        self.ticks as f64 / HZ
    }

    pub fn chalk_at(&self, time: f64) -> &Face {
        &self.chalk[usize::from(time >= self.strike_time())]
    }

    pub fn rack_template(&self, time: f64) -> Option<Rack> {
        self.paper
            .filter(|_| time < self.strike_time() + self.elapsed())
    }

    pub fn delivery(&self) -> Option<&Delivery> {
        self.hand.as_ref().map(|hand| &hand.delivery)
    }

    pub fn strike_time(&self) -> f64 {
        self.hand
            .as_ref()
            .map_or(0.38, |hand| hand.elapsed.clamp(0.38, StrokeTrace::KEEP))
    }

    pub fn cue_gap(&self, time: f64) -> f32 {
        let lead = self.strike_time();
        if let Some(hand) = &self.hand {
            return hand.at(lead - time).x;
        }
        // The fixed-power T shortcut has no hand movement to record.
        const TURN: f32 = 0.65;
        let pull = (self.impact.shot.speed_mps * 0.044).clamp(0.035, self.impact.cue.backswing_m());
        let u = (time / lead).clamp(0., 1.) as f32;
        if u < TURN {
            let t = u / TURN;
            ADDRESS_GAP_M + pull * t * t * (3. - 2. * t)
        } else {
            (ADDRESS_GAP_M + pull) * (1. - ((u - TURN) / (1. - TURN)).powi(2))
        }
    }

    pub fn bend_m(&self, time: f64) -> f32 {
        let before = self.strike_time() - time;
        if before > 0. {
            self.hand.as_ref().map_or(0., |hand| hand.at(before).y)
        } else {
            self.impact.bend_m(-before)
        }
    }

    pub fn cue_release(&self) -> Option<f64> {
        self.hand
            .as_ref()
            .map_or(Some(TEST_CUE_SECONDS), |hand| hand.released_at)
    }

    pub fn duration(&self) -> f64 {
        let end = self.elapsed().max(self.cue_release().unwrap_or(0.));
        self.strike_time() + end + 0.30
    }

    fn tick_at(&self, time: f64) -> f64 {
        ((time - self.strike_time()) * HZ).clamp(0., self.ticks as f64)
    }

    pub fn pose(&self, id: &str, time: f64) -> Option<BallPose> {
        self.tracks.get(id)?.at(self.tick_at(time))
    }

    /// Re-racking can change which numbered balls are on the live table.
    pub fn positions(&self, time: f64) -> impl Iterator<Item = Vec3> {
        let tick = self.tick_at(time);
        self.tracks
            .values()
            .filter_map(move |track| track.at(tick).map(|p| p.position))
    }
}

struct PendingStroke {
    camera: OrbitCamera,
    impact: CueImpact,
    hand: Option<StrokeTrace>,
}

#[derive(Resource, Default)]
pub struct Replay {
    /// Latest live shot, including work in progress.
    pub clip: Option<Clip>,
    /// Last completed shot while recording, retained until its viewer exits.
    previous: Option<Clip>,
    pub player: Option<Player>,
    pub notice: f32,
    pending: Option<PendingStroke>,
    generation: Option<u64>,
}

fn record(
    session: Res<Session>,
    sim: Res<SimState>,
    mut settings: ResMut<Settings>,
    mut chalk: ResMut<Chalk>,
    mut replay: ResMut<Replay>,
    (mut impacts, mut sounds): (MessageWriter<CueImpact>, MessageWriter<TableImpact>),
    mut audio_take: Local<u32>,
) {
    replay.sync(session.generation());
    let Some(report) = session.active_report() else {
        return;
    };
    let shot = report.command;
    let tick = sim.tick();
    let setup = session.setup();
    let replaying = replay.player.is_some();
    if tick == 1 {
        let cue = setup.practice.cue_ball();
        let anchor =
            sim.poses(&cue.id).expect("cue at strike")[0].position + Vec3::Y * setup.table.height_m;
        let (impact, hand, camera) = if let Some(pending) = replay.pending.take() {
            // Session normalizes the direction when accepting the command.
            (
                CueImpact {
                    shot,
                    ..pending.impact
                },
                pending.hand,
                pending.camera,
            )
        } else {
            // Direct Session::shoot commands already specify ball speed.
            (
                CueImpact::new(
                    shot,
                    settings.cue(),
                    settings.profile(),
                    setup.table.ball_mass_kg,
                    1.,
                ),
                None,
                OrbitCamera::address(anchor, shot.direction.z.atan2(shot.direction.x)),
            )
        };
        settings.on_strike(impact.cue);
        if !replaying {
            impacts.write(impact);
        }
        let mut tracks = BTreeMap::new();
        for id in sim.balls.keys() {
            let mut track = Track::default();
            track.push(0, sim.poses(id).map(|poses| poses[0]));
            tracks.insert(id.clone(), track);
        }
        // R can already be playing this clip if the shot was reserved on
        // a frame without a fixed step. Move the tracks intact in either case.
        replay.previous = replay.clip.replace(Clip {
            paper: session.rack_template(),
            audio_take: *audio_take,
            // Only this live tick consumes chalk. Playback can emit the same
            // sound event repeatedly, or be showing an entirely different cue.
            chalk: chalk.strike(impact.cue, shot),
            hand,
            impact,
            launch_speed_mps: report.launch_speed_mps,
            contacts: Vec::new(),
            anchor,
            camera,
            tracks,
            pots: Vec::new(),
            ticks: 0,
        });
        *audio_take = audio_take.wrapping_add(1);
    }
    let Some(clip) = &mut replay.clip else { return };
    clip.ticks = tick;
    billiards_sim::Impact::append_ordered(&mut clip.contacts, &sim.impacts);
    if !replaying {
        sounds.write_batch(sim.impacts.iter().cloned().map(TableImpact));
    }
    for (id, track) in &mut clip.tracks {
        track.push(tick, sim.poses(id).map(|poses| poses[1]));
    }
    for fact in &sim.facts {
        if let FactKind::Pocketed { ball, .. } = &fact.kind
            && let Some(path) = sim.return_path(ball)
        {
            clip.pots.push(Pot {
                time: clip.strike_time() + tick as f64 / HZ,
                path,
            });
        }
    }
    if sim
        .facts
        .iter()
        .any(|f| matches!(f.kind, FactKind::Settled))
    {
        replay.notice = 0.;
        if !replaying {
            replay.previous = None;
        }
    }
}

impl Replay {
    pub fn prepare(&mut self, impact: CueImpact, hand: Option<StrokeTrace>, camera: OrbitCamera) {
        self.pending = Some(PendingStroke {
            impact,
            hand,
            camera,
        });
    }

    pub fn strike_camera(&self) -> Option<OrbitCamera> {
        self.pending
            .as_ref()
            .map(|p| p.camera)
            .or_else(|| self.clip.as_ref().map(|c| c.camera))
    }

    pub fn latest(&self) -> Option<(CueImpact, Option<&Delivery>)> {
        if let Some(pending) = &self.pending {
            return Some((
                pending.impact,
                pending.hand.as_ref().map(|hand| &hand.delivery),
            ));
        }
        self.clip
            .as_ref()
            .map(|clip| (clip.impact, clip.delivery()))
    }

    // Motion and S-up can arrive before the first fixed step starts recording.
    pub fn hand_mut(&mut self) -> Option<&mut StrokeTrace> {
        if let Some(pending) = &mut self.pending {
            pending.hand.as_mut()
        } else {
            self.clip.as_mut()?.hand.as_mut()
        }
    }

    pub fn release_hand(&mut self, elapsed: f64) {
        if let Some(hand) = self.hand_mut() {
            hand.released_at = Some(elapsed);
        }
    }

    /// A free-play rack changes the active subset of the same numbered set.
    /// All recorded ball IDs and the table are still valid for playback.
    pub fn on_rerack(&mut self, generation: u64) {
        *self = Self {
            clip: self.clip.take(),
            generation: Some(generation),
            ..default()
        };
    }

    pub fn sync(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            *self = Self {
                generation: Some(generation),
                ..default()
            };
        }
    }

    pub fn active(&self) -> Option<(&Clip, &Player)> {
        let clip = self.previous.as_ref().or(self.clip.as_ref())?;
        Some((clip, self.player.as_ref()?))
    }

    pub fn active_mut(&mut self) -> Option<(&Clip, &mut Player)> {
        let clip = self.previous.as_ref().or(self.clip.as_ref())?;
        Some((clip, self.player.as_mut()?))
    }

    pub fn exit(&mut self, session: &Session) {
        self.player = None;
        if session.active_report().is_none() {
            self.previous = None;
        }
    }

    pub fn request(&mut self, session: &Session) {
        // Until the first fixed step, clip still holds the completed shot.
        let completed = if session.active_report().is_some() {
            &self.previous
        } else {
            &self.clip
        };
        if let Some(clip) = completed.as_ref().filter(|_| !session.reset_pending()) {
            self.player = Some(Player::new(clip.camera.wide()));
            self.notice = 0.;
        } else {
            self.notice = 1.8;
        }
    }
}

pub struct Player {
    pub time: f64,
    pub paused: bool,
    pub speed: f64,
    pub observer: Observer,
    pot_index: Option<usize>,
    external: bool,
    played: Option<(f64, f64)>,
}

impl Player {
    fn new(camera: OrbitCamera) -> Self {
        Self {
            time: 0.,
            paused: false,
            speed: 1.,
            observer: Observer::new(camera),
            pot_index: None,
            external: false,
            played: None,
        }
    }

    pub fn controls(
        &mut self,
        clip: &Clip,
        table: &TableSpec,
        keys: &ButtonInput<KeyCode>,
        dt: f32,
    ) -> bool {
        use KeyCode::*;
        let end = clip.duration();
        let before = self.time;
        if keys.just_pressed(Space) {
            if self.time >= end {
                self.time = 0.;
                self.paused = false;
            } else {
                self.paused = !self.paused;
            }
        }
        if keys.just_pressed(Home) {
            self.time = 0.;
            self.paused = false;
        }
        if keys.just_pressed(ArrowUp) {
            self.speed = (self.speed * 2.).min(2.);
        }
        if keys.just_pressed(ArrowDown) {
            self.speed = (self.speed / 2.).max(0.125);
        }
        let seek = keys.just_pressed(ArrowRight) as i32 - keys.just_pressed(ArrowLeft) as i32;
        let step = if self.paused { 1. / 60. } else { 0.5 };
        if seek != 0 {
            self.time = (self.time + seek as f64 * step).clamp(0., end);
        } else if !self.paused {
            self.time = (self.time + dt as f64 * self.speed).min(end);
        }
        if self.time >= end {
            self.paused = true;
        }

        if keys.just_pressed(KeyO) {
            self.observer = Observer::new(OrbitCamera::table(table));
            self.pot_index = None;
        }
        let jump = !clip.pots.is_empty() && keys.any_just_pressed([KeyF, KeyX]);
        if jump {
            let i = if keys.just_pressed(KeyF) {
                self.external = false;
                self.pot_index.map_or(0, |i| (i + 1) % clip.pots.len())
            } else {
                self.external = if self.pot_index.is_some() {
                    !self.external
                } else {
                    true
                };
                self.pot_index.unwrap_or(0)
            };
            self.pot_index = Some(i);
            let pot = clip.pots[i];
            self.observer = Observer::new(OrbitCamera::pocket(table, pot.path, self.external));
            self.time = (pot.time - if self.external { 0.10 } else { 0.36 }).max(0.);
            self.speed = 0.25;
            self.paused = false;
        }
        self.played = (!jump && seek == 0 && !keys.just_pressed(Home) && self.time > before)
            .then_some((before, self.time));
        self.played.is_some() && before < clip.strike_time() && self.time >= clip.strike_time()
    }

    pub fn advancing(&self) -> bool {
        !self.paused && self.played.is_some()
    }

    /// Only the interval actually played forward this frame can make sound.
    pub fn contacts<'a>(&self, clip: &'a Clip) -> &'a [Impact] {
        let Some((from, to)) = self.played else {
            return &[];
        };
        let strike = clip.strike_time();
        let through = |t| {
            clip.contacts
                .partition_point(|e| strike + e.time_secs() <= t)
        };
        &clip.contacts[through(from)..through(to)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{settings::CueKind, surface::rail_height};
    use billiards_domain::{Point, ShotCommand};

    fn test_impact(cue: CueKind, speed: f32) -> CueImpact {
        let shot = ShotCommand::centered(Point::new(1., 0.), speed);
        CueImpact::new(shot, cue, cue.default_profile(), table().ball_mass_kg, 1.)
    }

    fn table() -> TableSpec {
        ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap()
    }

    #[test]
    fn sparse_tracks_hold_stationary_intervals_and_do_not_bridge_removals() {
        let mut track = Track::default();
        let a = BallPose {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        };
        let b = BallPose {
            position: Vec3::X,
            rotation: Quat::from_rotation_y(1.2),
        };
        for i in 0..2400 {
            track.push(i, Some(a));
        }
        track.push(2400, Some(b));
        track.push(2500, None);
        assert_eq!(track.0.len(), 5);
        assert_eq!(track.at(2399.0), Some(a));
        assert_eq!(track.at(2399.5), Some(a.interpolate(b, 0.5)));
        assert_eq!(track.at(2499.75), Some(b));
        assert_eq!(track.at(2500.), None);
    }

    #[test]
    fn wide_preset_leaves_room_for_the_hud_above_and_below_all_six_pockets() {
        let table = table();
        let camera = OrbitCamera::table(&table);
        let crown = table.height_m + rail_height(table.ball_radius_m);
        let view = camera.pose().compute_affine().inverse();
        for aspect in [4. / 3., 16. / 10., 16. / 9., 21. / 9.] {
            let scale = (camera.fov(aspect) * 0.5).tan();
            for x in [-1.41, 0., 1.41] {
                for z in [-0.77, 0.77] {
                    let p = view.transform_point3(Vec3::new(x, crown, z));
                    let screen = p.xy() / Vec2::new(aspect, 1.) / (-p.z * scale);
                    assert!(
                        screen.x.abs() < 0.93 && screen.y.abs() < 0.81,
                        "{aspect}: {screen}"
                    );
                }
            }
        }
    }

    #[test]
    fn exterior_preset_includes_the_binding_and_the_full_run_of_both_wires() {
        let table = table();
        for pocket in &table.geometry().pockets {
            let path = PocketPath::new(&table, pocket);
            let camera = OrbitCamera::pocket(&table, path, true);
            let view = camera.pose().compute_affine().inverse();
            for aspect in [4. / 3., 16. / 10., 16. / 9., 21. / 9.] {
                let scale = (camera.fov(aspect) * 0.5).tan();
                let check = |point: Vec3| {
                    let p = view.transform_point3(point + Vec3::Y * table.height_m);
                    let screen = p.xy() / Vec2::new(aspect, 1.) / (-p.z * scale);
                    assert!(
                        p.z < 0. && screen.x.abs() < 0.94 && (-0.83..0.96).contains(&screen.y),
                        "{point} at {aspect}: {screen}"
                    );
                };
                check(
                    path.center + path.outward * 0.08 + Vec3::Y * rail_height(table.ball_radius_m),
                );
                for i in 0..=32 {
                    let s = path.rail_length() * i as f32 / 32.;
                    for wire in path.wires(s) {
                        check(wire - Vec3::Y * path.wire_radius());
                    }
                }
            }
        }
    }

    #[test]
    fn test_shot_backswing_is_continuous_and_ends_at_contact() {
        for (cue, speed) in [
            (CueKind::Chinese, 2.),
            (CueKind::Chinese, 4.5),
            (CueKind::Break, 11.),
        ] {
            let clip = Clip {
                paper: None,
                audio_take: 0,
                chalk: default(),
                impact: test_impact(cue, speed),
                contacts: Vec::new(),
                launch_speed_mps: speed,
                anchor: Vec3::ZERO,
                camera: OrbitCamera::address(Vec3::ZERO, 0.),
                pots: Vec::new(),
                tracks: BTreeMap::new(),
                hand: None,
                ticks: 1,
            };
            let hit = clip.strike_time();
            let turn = 0.65 * hit;
            let peak = clip.cue_gap(turn);
            assert_eq!(clip.cue_gap(0.), 0.009);
            assert!((peak - (0.009 + 0.044 * speed)).abs() < 1e-6);
            for at in [turn - 0.00001, turn + 0.00001] {
                assert!((clip.cue_gap(at) - peak).abs() < 1e-6);
            }
            assert_eq!(clip.cue_gap(hit), 0.);
        }
    }

    #[test]
    fn seek_and_speed_controls_keep_the_chosen_camera_and_cycle_pots() {
        use KeyCode::*;
        let table = table();
        let pots = table
            .geometry()
            .pockets
            .iter()
            .enumerate()
            .map(|(i, p)| Pot {
                path: PocketPath::new(&table, p),
                time: 1. + i as f64,
            })
            .collect();
        let clip = Clip {
            paper: None,
            audio_take: 0,
            chalk: default(),
            impact: test_impact(CueKind::default(), 2.),
            contacts: Vec::new(),
            launch_speed_mps: 2.,
            anchor: Vec3::ZERO,
            camera: OrbitCamera::address(Vec3::ZERO, 0.),
            pots,
            tracks: BTreeMap::new(),
            hand: None,
            ticks: 1800,
        };
        let mut p = Player::new(clip.camera);
        let press = |player: &mut Player, key| {
            let mut keys = ButtonInput::default();
            keys.press(key);
            player.controls(&clip, &table, &keys, 0.);
        };
        for i in 0..7 {
            press(&mut p, KeyF);
            assert_eq!(p.pot_index, Some(i % 6));
            assert_eq!(p.time, clip.pots[i % 6].time - 0.36);
            assert!(p.observer.camera.pose().translation.y > table.height_m);
            press(&mut p, KeyX);
            assert!(p.observer.camera.pose().translation.y < table.height_m);
            assert_eq!(p.time, clip.pots[i % 6].time - 0.10);
        }
        let camera = p.observer.camera.pose();
        press(&mut p, Space);
        let t = p.time;
        press(&mut p, ArrowLeft);
        assert!(p.paused && (p.time - t + 1. / 60.).abs() < 1e-7);
        for _ in 0..8 {
            press(&mut p, ArrowDown);
        }
        assert_eq!(p.speed, 0.125);
        for _ in 0..8 {
            press(&mut p, ArrowUp);
        }
        assert_eq!(p.speed, 2.);
        press(&mut p, Space);
        for _ in 0..20 {
            press(&mut p, ArrowRight);
        }
        assert!(p.paused && p.time == clip.duration());
        press(&mut p, Space);
        assert!(!p.paused && p.time == 0.);
        assert_eq!(p.observer.camera.pose(), camera);
        press(&mut p, KeyO);
        assert_eq!(p.observer.camera.pose(), OrbitCamera::table(&table).pose());
    }
}

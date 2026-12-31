mod observer;
mod placement;
mod retry;
mod stroke;

pub use observer::Observer;
use observer::ShotView;
pub use placement::{Placement, TableInput};
pub(crate) use stroke::{ADDRESS_GAP_M, preview_speeds};
use stroke::{Stroke, StrokeEvents, StrokeFrame};

use crate::camera::{
    self, DEFAULT_DISTANCE, DEFAULT_ELEVATION, DEFAULT_ZOOM, OrbitCamera, ShotCamera,
};
use crate::chalk::Chalk;
use crate::cue::clearance::{Clearance, CueAim};
use crate::impact::CueImpact;
use crate::replay::{Replay, TEST_CUE_SECONDS, TableImpact};
use crate::settings::{Aim, CueKind, Settings};
use bevy::{
    app::{RunFixedMainLoop, RunFixedMainLoopSystems},
    ecs::system::SystemParam,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseMotion, MouseScrollUnit},
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow, WindowEvent},
};
use billiards_domain::{
    CueTipOffset, DEFAULT_ELEVATION_RAD, MAX_ELEVATION_RAD, Point, Setup, ShotCommand, TableSpec,
};
use billiards_game::{Session, SessionPhase};
use billiards_sim::{SimSet, SimState, prediction::Scope};

pub struct ControlsPlugin;

impl Plugin for ControlsPlugin {
    fn build(&self, app: &mut App) {
        // Consume the frame's input once, after UI focus and before the first
        // available physics tick. This also works on frames with no fixed step.
        app.init_resource::<Controls>()
            .init_resource::<crate::tables::TableCatalog>()
            .init_resource::<crate::panel::table_picker::Picker>()
            .init_resource::<Chalk>()
            .init_resource::<Clearance>()
            .init_resource::<retry::Retry>()
            .add_systems(FixedUpdate, retry::restore.before(SimSet::Input))
            .add_systems(FixedUpdate, retry::complete.after(SimSet::Output))
            .add_message::<WindowEvent>()
            .add_message::<MouseMotion>()
            .add_systems(
                RunFixedMainLoop,
                (crate::panel::input, read_input)
                    .chain()
                    .in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop)
                    .run_if(crate::hud::warmup::ready),
            )
            .add_systems(
                RunFixedMainLoop,
                (follow_shot, refresh_aim.run_if(crate::hud::warmup::ready))
                    .chain()
                    .in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
            );
    }
}

/// Integrate a first-order velocity filter over the real frame interval.
/// Unapplied displacement stays in the caller's units, so splitting
/// a movement into more frames changes neither travel nor the filter duration.
#[derive(Default)]
struct AimFilter {
    pending: Vec2,
}

impl AimFilter {
    fn advance(&mut self, delta: Vec2, dt: f32, aim: Aim, fine: bool) -> Vec2 {
        let scale = if fine {
            Vec2::new(aim.yaw_mrad * aim.fine_scale, 0.0)
        } else {
            Vec2::new(aim.yaw_mrad, aim.pitch_mrad)
        };
        self.smooth(delta * scale * 0.001, dt, aim.smoothing_ms)
    }

    fn smooth(&mut self, travel: Vec2, dt: f32, smoothing_ms: f32) -> Vec2 {
        if smoothing_ms <= 0.0 || dt <= 0.0 {
            self.pending = Vec2::ZERO;
            return travel;
        }
        let ratio = 1000.0 * dt / smoothing_ms;
        let decay = (-ratio).exp();
        let next = self.pending * decay + travel * (-(-ratio).exp_m1() / ratio);
        let applied = self.pending + travel - next;
        self.pending = next;
        applied
    }
}

struct TipEdit {
    target: Vec2,
    filter: AimFilter,
}

impl TipEdit {
    fn new(tip: CueTipOffset) -> Self {
        Self {
            target: Vec2::new(tip.side, tip.height),
            filter: default(),
        }
    }

    fn advance(&mut self, delta: Vec2, dt: f32, aim: Aim, fine: bool) {
        let gain = CueTipOffset::MAX_RADIUS / 160. * if fine { aim.fine_scale } else { 1. };
        let travel = Vec2::new(delta.x, -delta.y) * gain;
        let target = (self.target + travel).clamp_length_max(CueTipOffset::MAX_RADIUS);
        // Only the distance inside the playable circle enters the filter. No
        // stored overshoot has to be unwound when reversing from the rim.
        self.filter
            .smooth(target - self.target, dt, aim.smoothing_ms);
        // A fast flick must not leave the displayed contact several millimetres
        // behind the value committed on release (at most 0.45 mm on a 57 mm ball).
        self.filter.pending = self.filter.pending.clamp_length_max(1. / 64.);
        self.target = target;
    }

    fn preview(&self) -> CueTipOffset {
        let pos = self.target - self.filter.pending;
        CueTipOffset {
            side: pos.x,
            height: pos.y,
        }
    }
}

/// B is shared with the one-shot break shortcut. Keep the confirmed angle
/// unchanged until release, and consume a drag even at a mechanical stop.
struct ElevationEdit {
    started: f64,
    angle: f32,
    pending: Vec2,
    dragged: bool,
}

impl ElevationEdit {
    fn new(started: f64, angle: f32) -> Self {
        Self {
            started,
            angle,
            pending: Vec2::ZERO,
            dragged: false,
        }
    }

    fn advance(&mut self, delta: Vec2, reset: bool, scale: f32, now: f64) {
        if reset {
            self.dragged = true;
            self.angle = DEFAULT_ELEVATION_RAD;
            self.pending = Vec2::ZERO;
            return;
        }
        self.pending += delta;
        if self.tap(now) && self.pending.length_squared() <= 16. {
            return;
        }
        self.dragged = true;
        self.angle = (self.angle - self.pending.y * 0.2_f32.to_radians() * scale)
            .clamp(DEFAULT_ELEVATION_RAD, MAX_ELEVATION_RAD);
        self.pending = Vec2::ZERO;
    }

    fn tap(&self, now: f64) -> bool {
        !self.dragged && now - self.started <= 0.200
    }
}

/// The shot owns the cue origin until release, even if a soft
/// shot has already settled or the cue ball has been re-spotted.
#[derive(Clone, Copy)]
pub struct FollowThrough {
    pub anchor: Vec3,
    start: f64,
    metres_per_count: Option<f64>,
}

impl FollowThrough {
    pub fn elapsed(self, now: f64) -> f64 {
        (now - self.start).max(0.)
    }

    fn track(self, frame: &StrokeFrame, phase: f64, clock: &Time<Virtual>, replay: &mut Replay) {
        let (Some(hand), Some(gain)) = (replay.hand_mut(), self.metres_per_count) else {
            return;
        };
        let dt = clock.delta_secs_f64();
        let start = clock.elapsed_secs_f64() - dt - self.start;
        frame.after(phase, |lo, hi, dy| {
            hand.delivery
                .push(start + lo * dt, start + hi * dt, -dy as f64 * gain);
        });
    }
}

#[derive(Resource)]
pub struct Controls {
    pub yaw: f32,
    pub elevation: f32,
    pub distance: f32,
    /// Magnification chosen by dragging. W only overrides the live view.
    pub zoom: f32,
    pub zooming: bool,
    pub wide_held: bool,
    shot_camera: Option<ShotView>,
    pub placement: Option<Placement>,
    pub overview: bool,
    /// Session-only. Never written to the player's saved preferences.
    pub guide: Option<Scope>,
    /// The visible rack page is independent of the layout on the cloth.
    pub practice_racks: bool,
    calibrating: bool,
    pub observer: Option<Observer>,
    pub engaged: bool,
    pub help: bool,
    pub fine: bool,
    filter: AimFilter,
    pub last_shot: Option<ShotCommand>,
    pub retry_notice: f32,
    pub chalk_notice: Option<(CueKind, f64)>,
    pub finish: Option<FollowThrough>,
    tip: CueTipOffset,
    tip_edit: Option<TipEdit>,
    cue_angle: f32,
    elevation_edit: Option<ElevationEdit>,
    /// The attainable contact, locked throughout an S gesture. Never
    /// accumulate corrections into the player's E/B settings above.
    resolved: Option<CueAim>,
    generation: Option<u64>,
    stroke: Option<Stroke>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            elevation: DEFAULT_ELEVATION,
            distance: DEFAULT_DISTANCE,
            zoom: DEFAULT_ZOOM,
            zooming: false,
            wide_held: false,
            shot_camera: None,
            placement: None,
            overview: false,
            guide: None,
            practice_racks: false,
            calibrating: false,
            observer: None,
            engaged: true,
            help: false,
            fine: false,
            filter: AimFilter::default(),
            last_shot: None,
            retry_notice: 0.,
            chalk_notice: None,
            finish: None,
            tip: CueTipOffset::CENTER,
            tip_edit: None,
            cue_angle: DEFAULT_ELEVATION_RAD,
            elevation_edit: None,
            resolved: Some(CueAim {
                tip: CueTipOffset::CENTER,
                angle: DEFAULT_ELEVATION_RAD,
            }),
            generation: None,
            stroke: None,
        }
    }
}

impl Controls {
    /// Player's sight line, also used for camera-relative ball placement.
    pub fn direction(&self) -> Vec3 {
        camera::direction(self.yaw)
    }

    fn aim_zoom(&self) -> f32 {
        if self.wide_held {
            camera::MIN_ZOOM
        } else {
            self.zoom
        }
    }

    pub fn camera(&self, focus: Vec3) -> OrbitCamera {
        OrbitCamera::cue(
            focus,
            self.yaw,
            self.elevation,
            self.distance,
            self.aim_zoom(),
        )
    }

    pub fn live_camera(&self, focus: Vec3) -> OrbitCamera {
        self.shot_camera
            .as_ref()
            .map_or_else(|| self.camera(focus), ShotView::camera)
    }

    pub fn wide_shot(&self) -> bool {
        matches!(self.shot_camera, Some(ShotView::Wide { .. }))
    }

    pub fn observation(&self) -> Option<&Observer> {
        self.observer.as_ref().filter(|_| !self.calibrating)
    }

    pub fn shaft_direction(&self, radius: f32, settings: &Settings) -> Vec3 {
        // Clearance can raise the tip or the butt but always preserves side.
        // Read the current edit even when resolving and striking in one frame.
        crate::cue::shaft_direction(
            self.direction(),
            radius,
            self.requested().tip.side,
            settings.cue(),
            settings.side_spin_mode(),
        )
    }

    fn delivered_speed(&self, center: f32, table: &TableSpec, cue: CueKind) -> f32 {
        center
            * self
                .tip()
                .speed_factor_for_cue(table.ball_mass_kg, cue.mass_kg())
    }

    fn shot_command(
        &self,
        table: &TableSpec,
        settings: &Settings,
        chalk: &Chalk,
        speed_mps: f32,
    ) -> ShotCommand {
        let dir = self.shaft_direction(table.ball_radius_m, settings);
        let tip = self.tip();
        ShotCommand {
            direction: Point::new(dir.x, dir.z),
            speed_mps,
            elevation_rad: self.cue_angle(),
            tip,
            tip_grip: chalk.face(settings.cue()).grip(tip),
            squirt_scale: settings.aim().squirt_scale,
        }
    }

    pub fn guide_shot(&self, setup: &Setup, settings: &Settings, chalk: &Chalk) -> ShotCommand {
        let center = 0.5 * settings.speed_limit(setup.cloth.max_speed_mps);
        let speed = self.delivered_speed(center, &setup.table, settings.cue());
        self.shot_command(&setup.table, settings, chalk, speed)
    }

    pub fn active_guide(
        &self,
        session: &Session,
        sim: &SimState,
        settings: &Settings,
        replay: &Replay,
    ) -> Option<Scope> {
        self.guide.filter(|_| {
            self.engaged
                && session.phase() == SessionPhase::Ready
                && !session.reset_pending()
                && !sim.moving
                && self.placement.is_none()
                && self.observer.is_none()
                && self.finish.is_none()
                && !self.blocked()
                && settings.draft.is_none()
                && replay.player.is_none()
        })
    }

    pub fn overhead(&self) -> bool {
        self.overview && !self.calibrating && self.observer.is_none()
    }

    pub fn withdrawal(&self) -> Option<f32> {
        self.stroke.as_ref().map(Stroke::withdrawal)
    }

    pub fn cue_gap(&self) -> f32 {
        self.stroke.as_ref().map_or(ADDRESS_GAP_M, Stroke::gap)
    }

    pub fn bend_m(&self) -> f32 {
        self.stroke.as_ref().map_or(0., |s| s.pressure.bend_m)
    }

    pub fn cue_origin(&self, session: &Session, sim: &SimState) -> Vec3 {
        let setup = session.setup();
        let cue = setup.practice.cue_ball();
        let pos = self.preview(&cue.id).unwrap_or_else(|| {
            sim.balls
                .get(&cue.id)
                .filter(|_| !session.reset_pending())
                .map_or(cue.position, |ball| ball.position)
        });
        Vec3::new(
            pos.x,
            setup.table.height_m + setup.table.ball_radius_m,
            pos.z,
        )
    }

    pub fn holding_cue(&self) -> bool {
        self.finish
            .is_some_and(|finish| finish.metres_per_count.is_some())
    }

    /// The stroke on screen can still be using the previous cue, even after
    /// the next cue has been selected for play.
    pub fn live_impact(&self, session: &Session, replay: &Replay) -> Option<CueImpact> {
        if self.finish.is_some() || session.phase() == SessionPhase::InMotion {
            replay.latest().map(|(impact, _)| impact)
        } else {
            None
        }
    }

    pub fn can_chalk(&self, session: &Session) -> bool {
        self.engaged
            && self.observer.is_none()
            && self.stroke.is_none()
            && !self.holding_cue()
            // An accepted shot may still be waiting for its first fixed tick.
            && (session.phase() == SessionPhase::Ready || session.active_report().is_some())
    }

    fn release_cue(&mut self, replay: &mut Replay, now: f64) {
        if let Some(finish) = self.finish.take()
            && finish.metres_per_count.is_some()
        {
            replay.release_hand(finish.elapsed(now));
        }
    }

    fn requested(&self) -> CueAim {
        CueAim {
            tip: self.tip_edit.as_ref().map_or(self.tip, TipEdit::preview),
            angle: self
                .elevation_edit
                .as_ref()
                .map_or(self.cue_angle, |e| e.angle),
        }
    }

    fn resolve_aim(
        &mut self,
        clearance: &mut Clearance,
        session: &Session,
        sim: &SimState,
        settings: &Settings,
    ) {
        self.resolved = clearance.resolve(
            session,
            sim,
            self.cue_origin(session, sim),
            self.shaft_direction(session.setup().table.ball_radius_m, settings),
            settings.cue(),
            self.requested(),
        );
    }

    pub fn blocked(&self) -> bool {
        self.resolved.is_none()
    }

    pub fn auto_adjusted(&self) -> bool {
        self.resolved.is_some_and(|aim| aim != self.requested())
    }

    pub fn tip(&self) -> CueTipOffset {
        self.resolved.unwrap_or_else(|| self.requested()).tip
    }

    pub fn cue_angle(&self) -> f32 {
        self.resolved.unwrap_or_else(|| self.requested()).angle
    }

    pub fn adjusting_angle(&self) -> bool {
        self.elevation_edit.is_some()
    }

    pub fn adjusting_tip(&self) -> bool {
        self.tip_edit.is_some()
    }

    pub fn preview(&self, id: &str) -> Option<Point> {
        self.placement.as_ref().filter(|p| p.id == id)?.preview
    }

    fn stop_aiming(&mut self) {
        self.stroke = None;
        self.tip_edit = None;
        self.elevation_edit = None;
        self.resolved = Some(self.requested());
        self.zooming = false;
        self.fine = false;
        self.filter = AimFilter::default();
    }

    fn dry_run(&mut self, settings: &mut Settings, frame: &StrokeFrame, pressed: bool, dt: f32) {
        let Some(cal) = settings.calibration.as_mut() else {
            return;
        };
        let draft = settings.draft.as_mut().unwrap();
        if !cal.waiting_for_release {
            if pressed && self.stroke.is_none() {
                self.stroke = Some(default());
                cal.retry = false;
            }
            if let Some(stroke) = self.stroke.as_mut()
                && let Some(hit) = frame.drive(stroke, dt, draft.cue, draft.aim)
            {
                cal.record(hit.counts_per_sec, hit.drive_time);
            }
        }
        if frame.released {
            if self.stroke.take().is_some() && !cal.waiting_for_release {
                cal.retry = true;
            }
            cal.waiting_for_release = false;
            if let Some(median) = cal.median() {
                draft.aim.natural_cps = median;
                draft.calibrated = true;
                settings.calibration = None;
                self.calibrating = false;
            }
        }
    }

    fn align(&mut self, session: &Session) {
        let aim = session.setup().practice.aim;
        self.yaw = aim.z.atan2(aim.x);
        self.elevation = DEFAULT_ELEVATION;
        self.distance = DEFAULT_DISTANCE;
        self.wide_held = false;
        self.stop_aiming();
        self.placement = None;
        self.last_shot = None;
        self.shot_camera = None;
        self.retry_notice = 0.;
        self.finish = None;
        self.tip = CueTipOffset::CENTER;
        self.cue_angle = DEFAULT_ELEVATION_RAD;
        self.resolved = Some(self.requested());
        self.generation = Some(session.generation());
    }
}

#[derive(SystemParam)]
pub struct Pointer<'w> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    wheel: Res<'w, AccumulatedMouseScroll>,
}

impl Pointer<'_> {
    fn scroll_lines(&self) -> f32 {
        match self.wheel.unit {
            MouseScrollUnit::Line => self.wheel.delta.y,
            MouseScrollUnit::Pixel => self.wheel.delta.y / 100.,
        }
    }
}

#[derive(SystemParam)]
struct InputTime<'w> {
    real: Res<'w, Time<Real>>,
    clock: Res<'w, Time<Virtual>>,
    fixed: Res<'w, Time<Fixed>>,
}

/// Choose the displayed start of the shot. A pose interpolated between
/// fixed snapshots shows tick one's origin at the *end* of that tick.
fn strike_tick(clock: &Time<Virtual>, fixed: &Time<Fixed>, phase: f64) -> (u32, f64) {
    let frame = clock.delta_secs_f64();
    let h = fixed.timestep().as_secs_f64();
    let offset = fixed.overstep().as_secs_f64();
    let available = (fixed.overstep() + clock.delta()).as_nanos() / fixed.timestep().as_nanos();
    let nearest = ((offset + frame * phase) / h).round() as u32;
    let tick = nearest.clamp(1, (available as u32).max(1));
    (
        tick - 1,
        (fixed.elapsed() + fixed.timestep() * tick).as_secs_f64(),
    )
}

/// Sample the same interval as the rendered balls. Keep this view current
/// behind O, V and replay without touching their independent cameras.
fn follow_shot(
    mut controls: ResMut<Controls>,
    session: Res<Session>,
    sim: Res<SimState>,
    time: Res<Time<Virtual>>,
    fixed: Res<Time<Fixed>>,
    camera: Single<&Camera, With<Camera3d>>,
) {
    let dt = time.delta_secs().min(0.05);
    let zoom = controls.aim_zoom();
    // A very soft shot can settle while the player still holds S.
    let restore = session.phase() == SessionPhase::Ready && controls.finish.is_none();
    let Some(shot) = &mut controls.shot_camera else {
        return;
    };
    if let ShotView::Follow(camera) = shot
        && camera.sync_zoom(zoom)
    {
        return;
    }
    if restore {
        let address = controls.camera(controls.cue_origin(&session, &sim));
        controls
            .shot_camera
            .take_if(|shot| shot.restore(address, dt));
        return;
    }
    let ShotView::Follow(shot) = shot else {
        return;
    };
    let id = &session.setup().practice.cue_ball().id;
    // Do not follow a scratch into the bag or along the return wires.
    if session.active_report().is_some()
        && sim.balls.get(id).is_some_and(|b| !b.removed())
        && let Some([a, b]) = sim.poses(id)
    {
        let pos = a.position.lerp(b.position, fixed.overstep_fraction());
        let aspect = camera
            .logical_viewport_size()
            .filter(|s| s.min_element() > 0.)
            .map_or(16. / 9., |s| s.x / s.y);
        shot.follow(pos.xz(), aspect, dt);
    }
}

/// Include changes from the last physics tick (settling, spotting a scratch)
/// and every input path, even edits which returned before ordinary aiming.
fn refresh_aim(
    mut controls: ResMut<Controls>,
    mut clearance: ResMut<Clearance>,
    session: Res<Session>,
    sim: Res<SimState>,
    settings: Res<Settings>,
    replay: Res<Replay>,
) {
    if session.phase() == SessionPhase::Ready
        && controls.finish.is_none()
        && controls.stroke.is_none()
        && controls.placement.is_none()
        && replay.player.is_none()
    {
        controls.resolve_aim(&mut clearance, &session, &sim, &settings);
    }
}

fn read_input(
    (input, mut events): (Pointer, StrokeEvents),
    mut table: TableInput,
    InputTime {
        real: time,
        clock,
        fixed,
    }: InputTime,
    window: Single<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    (mut controls, mut clearance, mut retry): (
        ResMut<Controls>,
        ResMut<Clearance>,
        ResMut<retry::Retry>,
    ),
    (mut settings, mut chalk): (ResMut<Settings>, ResMut<Chalk>),
    (mut session, mut replay, mut impacts, mut sounds): (
        ResMut<Session>,
        ResMut<Replay>,
        MessageWriter<CueImpact>,
        MessageWriter<TableImpact>,
    ),
) {
    let (window, mut cursor) = window.into_inner();
    // Only a press made in cue view can start a hold. Early exits (settings,
    // observation, focus loss, etc.) must never leave a temporary zoom behind.
    let holding_wide = std::mem::take(&mut controls.wide_held)
        && input.keys.pressed(KeyCode::KeyW)
        && !input.keys.just_released(KeyCode::KeyW);
    let stroke_frame = events.read(
        controls.stroke.is_some() || controls.holding_cue(),
        &input.keys,
        input.motion.delta.y,
    );
    let now = clock.elapsed_secs_f64();
    let release_time = now - (1. - stroke_frame.release_phase) * clock.delta_secs_f64();
    let replay = &mut *replay;
    replay.sync(session.generation());
    let dt = time.delta_secs().min(0.25);
    replay.notice = (replay.notice - dt).max(0.);
    controls.retry_notice = (controls.retry_notice - dt).max(0.);
    let configuring = settings.draft.is_some() || settings.consumed;
    controls.calibrating = settings.calibration.is_some();
    let left_click = input.buttons.just_pressed(MouseButton::Left);
    let escape = input.keys.just_pressed(KeyCode::Escape);
    let recapture = left_click && !controls.engaged;
    let cancel_edit = escape && (controls.adjusting_tip() || controls.adjusting_angle());
    let was_replaying = replay.player.is_some();
    let was_observing = controls.observer.is_some();
    if !window.focused
        || (!was_replaying
            && !configuring
            && escape
            && controls.placement.is_none()
            && !cancel_edit)
    {
        controls.engaged = false;
    } else if !configuring && left_click {
        controls.engaged = true;
    }
    let request = input.keys.just_pressed(KeyCode::KeyR);
    if controls.engaged && !configuring && !recapture {
        if !was_replaying
            && !escape
            && session.phase() == SessionPhase::Ready
            && !table.sim.moving
            && (retry.requested || input.keys.just_pressed(KeyCode::F1))
        {
            replay.notice = 0.;
            if retry.request() {
                // A soft shot may have settled while S is still held. Finish
                // the recorded gesture before returning to the saved address.
                controls.release_cue(replay, now);
                cursor.grab_mode = CursorGrabMode::Locked;
                cursor.visible = false;
                return;
            }
            controls.retry_notice = 1.8;
        }
        if was_replaying && (request || escape) {
            replay.exit(&session);
        } else if request {
            controls.retry_notice = 0.;
            replay.request(&session);
        }
    }
    retry.requested = false;
    let replaying = replay.player.is_some();
    let toggle_view = !was_replaying
        && !replaying
        && !was_observing
        && controls.engaged
        && !configuring
        && input.keys.just_pressed(KeyCode::KeyO);
    if toggle_view {
        controls.overview = !controls.overview;
        controls.practice_racks = false;
    }
    let new_setup = controls.generation != Some(session.generation());
    if new_setup {
        settings.apply_to(&mut session);
        controls.align(&session);
    }
    let observing_input = controls.engaged
        && !configuring
        && !recapture
        && !escape
        && !was_replaying
        && !replaying
        && !toggle_view
        && !new_setup;
    // A hold carried through contact is still temporary. Only a fresh W
    // press takes over tracking, and V then pans this view in place.
    let rolling_view = observing_input
        && !was_observing
        && !controls.overview
        && session.phase() == SessionPhase::InMotion;
    let start_wide = rolling_view
        && !holding_wide
        && !controls.wide_shot()
        && input.keys.just_pressed(KeyCode::KeyW);
    if start_wide && let Some(shot) = &mut controls.shot_camera {
        shot.widen();
    }
    let wide_input = rolling_view && controls.wide_shot();
    if !wide_input && let Some(ShotView::Wide { observer, .. }) = &mut controls.shot_camera {
        observer.stop_motion();
    }
    if observing_input && !was_observing && !wide_input && input.keys.just_pressed(KeyCode::KeyV) {
        controls.placement = None;
        // Observation always opens at the recorded strike, independently
        // of how far the live camera has travelled since contact.
        let view = if session.phase() == SessionPhase::InMotion || controls.finish.is_some() {
            replay.strike_camera()
        } else {
            None
        };
        let camera =
            view.unwrap_or_else(|| controls.camera(controls.cue_origin(&session, &table.sim)));
        controls.observer = Some(Observer::new(camera));
    } else if observing_input && was_observing && input.keys.just_pressed(KeyCode::KeyS) {
        // Consume the exit press, including its mouse packets, below.
        controls.observer = None;
    } else if !observing_input && let Some(observer) = controls.observer.as_mut() {
        observer.stop_motion();
    }
    let released = controls.holding_cue() && stroke_frame.released;
    if let Some(finish) = controls.finish
        && finish.metres_per_count.is_some()
        && controls.engaged
        && !configuring
        && !replaying
        && !controls.overview
        && !toggle_view
        && !was_observing
        && !wide_input
        && controls.observer.is_none()
    {
        finish.track(&stroke_frame, 0., &clock, replay);
    }
    if let Some(finish) = controls.finish
        && (released
            || !controls.engaged
            || configuring
            || replaying
            || (finish.metres_per_count.is_none()
                && (finish.elapsed(now) >= TEST_CUE_SECONDS
                    || session.phase() != SessionPhase::InMotion)))
    {
        controls.release_cue(replay, if released { release_time } else { now });
    }
    let grab = if controls.calibrating
        || (controls.engaged && (!controls.overhead() || replaying) && settings.draft.is_none())
    {
        CursorGrabMode::Locked
    } else {
        CursorGrabMode::None
    };
    let grab_changed = cursor.grab_mode != grab;
    if grab_changed {
        cursor.grab_mode = grab;
        cursor.visible = grab == CursorGrabMode::None;
    }

    // Replay owns all input until exit. Preserve the live lens, tip and aim,
    // including the unlocked overhead cursor. Never let S start a real stroke.
    if was_replaying || replaying {
        controls.stop_aiming();
        controls.placement = None;
        controls.help = replaying && controls.engaged && input.keys.pressed(KeyCode::KeyH);
        if let Some((clip, player)) = replay.active_mut() {
            if !window.focused {
                player.paused = true;
                player.observer.stop_motion();
            } else if was_replaying && controls.engaged && !recapture && !grab_changed {
                let spec = &session.setup().table;
                if player.controls(clip, spec, &input.keys, dt) {
                    impacts.write(clip.impact);
                }
                sounds.write_batch(player.contacts(clip).iter().cloned().map(TableImpact));
                player
                    .observer
                    .adjust(&input, spec, settings.aim(), time.delta_secs());
            }
        }
        return;
    }
    if controls.calibrating {
        controls.dry_run(
            &mut settings,
            &stroke_frame,
            input.keys.just_pressed(KeyCode::KeyS),
            time.delta_secs(),
        );
        return;
    }
    // The click that recaptures the mouse after Esc or focus loss only resumes input.
    if !controls.engaged || configuring || recapture || toggle_view || cancel_edit {
        controls.stop_aiming();
        controls.placement = None;
        controls.help = false;
        return;
    }
    controls.help = input.keys.pressed(KeyCode::KeyH);
    // Only a fresh S press after leaving observation can start a backswing.
    if was_observing || controls.observer.is_some() {
        controls.stop_aiming();
        controls.placement = None;
        if !grab_changed && let Some(observer) = &mut controls.observer {
            observer.adjust(
                &input,
                &session.setup().table,
                settings.aim(),
                time.delta_secs(),
            );
        }
        return;
    }
    let test_stroke = input.keys.just_pressed(KeyCode::KeyT);
    // Chalk between strokes, including while balls roll. Replaying an impact
    // or cancelling a backswing never changes the live coat.
    if input.keys.just_pressed(KeyCode::KeyG) && controls.can_chalk(&session) {
        let cue = controls
            .live_impact(&session, replay)
            .map_or_else(|| settings.cue(), |hit| hit.cue);
        chalk.refill(cue);
        controls.chalk_notice = Some((cue, time.elapsed_secs_f64() + 0.85));
    }
    if session.phase() != SessionPhase::Ready {
        controls.wide_held = holding_wide;
        if wide_input
            && !grab_changed
            && (!start_wide || input.keys.pressed(KeyCode::KeyV))
            && let Some(ShotView::Wide { observer, .. }) = &mut controls.shot_camera
        {
            observer.adjust(
                &input,
                &session.setup().table,
                settings.aim(),
                time.delta_secs(),
            );
        }
        if input.keys.just_pressed(KeyCode::Space) {
            session.skip_spin(&mut table.sim);
        }
        controls.stop_aiming();
        controls.placement = None;
        return;
    }
    if controls.holding_cue() {
        controls.wide_held = holding_wide;
        return;
    }
    // A V pan can outlast the moving balls. Its remaining mouse motion
    // belongs to the previous shot, even after the camera has returned.
    let mut ignore_motion =
        new_setup || grab_changed || released || input.keys.pressed(KeyCode::KeyV);
    // Once the player takes aim again, no residual camera movement may
    // change the sight line while adjusting the shot or placing a ball.
    if controls.shot_camera.is_some() {
        use KeyCode::*;
        if (!ignore_motion && input.motion.delta != Vec2::ZERO)
            || input.scroll_lines() != 0.
            || left_click
            || input
                .keys
                .any_just_pressed([KeyS, KeyT, KeyW, KeyM, KeyB, KeyE, KeyL])
        {
            controls.shot_camera = None;
        }
    }
    if controls.stroke.is_none()
        && controls.placement.is_none()
        && input.keys.just_pressed(KeyCode::KeyL)
    {
        controls.guide = match controls.guide {
            None => Some(Scope::First),
            Some(Scope::First) => Some(Scope::All),
            Some(Scope::All) => None,
        };
    }
    if controls.stroke.is_none() && input.keys.just_pressed(KeyCode::KeyC) {
        controls.elevation_edit = None;
        settings.cycle_cue();
    }
    if input.keys.just_pressed(KeyCode::F3) {
        controls.stop_aiming();
        controls.placement = None;
        session.shuffle_objects(&mut table.sim);
        return;
    }
    if controls.overview
        && controls.placement.is_none()
        && !controls.help
        && !input.keys.pressed(KeyCode::KeyM)
        && session.current_rack().is_some()
    {
        if input.keys.just_pressed(KeyCode::KeyP) {
            controls.practice_racks = !controls.practice_racks;
            return;
        }
        if let Some(rack) = table.requested_rack(&input, controls.practice_racks) {
            if session.rerack(rack) {
                controls.align(&session);
                replay.on_rerack(session.generation());
            }
            return;
        }
    }
    if controls.placement.is_some()
        || input.keys.pressed(KeyCode::KeyM)
        || (controls.overview && left_click)
    {
        controls.stop_aiming();
        table.edit(
            &mut controls,
            &mut session,
            &input,
            window.cursor_position(),
        );
        return;
    }
    if controls.overview && input.keys.just_pressed(KeyCode::KeyB) {
        // In overhead mode the mouse belongs to ball placement.
        settings.break_shortcut(test_stroke);
    }
    if controls.overview && !test_stroke {
        controls.stop_aiming();
        return;
    }
    let mut delta = if ignore_motion {
        Vec2::ZERO
    } else {
        input.motion.delta
    };
    let aim = settings.aim();
    let shift = input
        .keys
        .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let start_stroke = input.keys.just_pressed(KeyCode::KeyS);
    let seconds = time.elapsed_secs_f64();
    if !controls.overview
        && controls.stroke.is_none()
        && !controls.adjusting_tip()
        && !controls.adjusting_angle()
        && input.keys.just_pressed(KeyCode::KeyB)
    {
        controls.stop_aiming();
        controls.elevation_edit = Some(ElevationEdit::new(seconds, controls.cue_angle));
    }
    if let Some(edit) = &mut controls.elevation_edit {
        if input.keys.pressed(KeyCode::KeyB) {
            edit.advance(
                delta,
                input.buttons.pressed(MouseButton::Right),
                if shift { aim.fine_scale } else { 1. },
                seconds,
            );
            // Preserve B+T, B+Shift+T and B+S as one-shot break shortcuts.
            if !(edit.tap(seconds) && (test_stroke || start_stroke)) {
                return;
            }
        }
        if edit.tap(seconds) {
            settings.break_shortcut(test_stroke || start_stroke);
        }
        controls.cue_angle = edit.angle;
        controls.elevation_edit = None;
        if !test_stroke && !start_stroke {
            return;
        }
        delta = Vec2::ZERO;
        ignore_motion = true;
    }
    if !controls.overview
        && controls.stroke.is_none()
        && !controls.adjusting_tip()
        && input.keys.just_pressed(KeyCode::KeyE)
    {
        controls.stop_aiming();
        controls.tip_edit = Some(TipEdit::new(controls.tip));
    }
    if let Some(edit) = &mut controls.tip_edit {
        if input.keys.pressed(KeyCode::KeyE) {
            if input.buttons.pressed(MouseButton::Right) {
                *edit = TipEdit::new(CueTipOffset::CENTER);
            } else {
                edit.advance(delta, time.delta_secs(), aim, shift);
            }
            return;
        }
        // Commit the complete hand movement even on a quick flick. Never feed
        // the release frame or the filter tail back to aim or backswing.
        controls.tip = CueTipOffset {
            side: edit.target.x,
            height: edit.target.y,
        };
        controls.tip_edit = None;
        if !test_stroke && !input.keys.just_pressed(KeyCode::KeyS) {
            return;
        }
        delta = Vec2::ZERO;
        ignore_motion = true;
    }
    let wide = !controls.overview && input.keys.just_pressed(KeyCode::KeyW);
    controls.wide_held = holding_wide || (wide && input.keys.pressed(KeyCode::KeyW));
    // A single input frame can commit E/B, switch cues, and strike, without
    // an intervening render. Resolve that setup before accepting the gesture.
    if controls.stroke.is_none() && (test_stroke || start_stroke) {
        controls.resolve_aim(&mut clearance, &session, &table.sim, &settings);
        if controls.blocked() {
            return;
        }
    }
    if !controls.overview && controls.stroke.is_none() && start_stroke {
        controls.stroke = Some(Stroke::manual(
            aim,
            clearance.snooker_room(settings.profile()),
        ));
    }
    let stroking = input.keys.pressed(KeyCode::KeyS) || controls.stroke.is_some();
    let fine = shift || input.buttons.pressed(MouseButton::Right);
    // Only start a drag in cue view. Recapture, placing a ball and stroking
    // cannot turn into a zoom even if the left button is still held.
    let left_down = input.buttons.pressed(MouseButton::Left);
    let drag = !controls.overview
        && !stroking
        && (left_click || controls.zooming || (controls.wide_held && left_down));
    if drag || (wide && !stroking && !test_stroke) {
        controls.stop_aiming();
        controls.zooming = drag && !controls.wide_held && left_down;
        if controls.zooming {
            controls.zoom = camera::drag_zoom(controls.zoom, delta.y);
        }
        return;
    }
    controls.zooming = false;
    if fine != controls.fine || stroking || grab_changed {
        // Lock the direction actually on screen as soon as the stroke begins.
        controls.filter = AimFilter::default();
    }
    controls.fine = fine && !stroking;
    let cue = settings.cue();
    let speed_limit = settings.speed_limit(session.setup().cloth.max_speed_mps);
    let tip = controls.tip();
    let hit = controls.stroke.as_mut().and_then(|stroke| {
        if ignore_motion {
            stroke.advance(0., time.delta_secs(), cue, aim.stroke_scale)
        } else {
            stroke_frame.drive(stroke, time.delta_secs(), cue, aim)
        }
    });
    let mass = session.setup().table.ball_mass_kg;
    let profile = settings.profile();
    let launch = if let Some(hit) = hit {
        let center = hit.launch(cue, profile, aim, speed_limit);
        Some((
            controls.delivered_speed(center.speed_mps, &session.setup().table, cue),
            center.transfer_ratio,
            center.flex,
        ))
    } else if !stroking && test_stroke {
        // Fixed actual ball speeds isolate feedback and table behaviour.
        Some((
            speed_limit.min(if shift { cue.hard_test_mps() } else { 2.0 }),
            1.,
            default(),
        ))
    } else if !stroking {
        let angles = controls.filter.advance(delta, time.delta_secs(), aim, fine);
        (controls.yaw, controls.elevation) =
            camera::rotate(controls.yaw, controls.elevation, angles);
        // Leave room for the whole cue ball above the bottom HUD at 2x.
        controls.distance = camera::scroll(controls.distance, input.scroll_lines(), 0.80);
        None
    } else {
        None
    };
    if let Some((speed, transfer, flex)) = launch {
        let shot = controls.shot_command(&session.setup().table, &settings, &chalk, speed);
        let (skip, start) = strike_tick(&clock, &fixed, hit.map_or(0., |h| h.phase));
        let table_before = session.practice_snapshot(&table.sim);
        if let Some(shot) = session.queue_shot(shot, skip) {
            retry.prepare(table_before, &controls, &settings, session.generation());
            controls.retry_notice = 0.;
            controls.chalk_notice = None;
            let impact = CueImpact {
                flex,
                ..CueImpact::new(shot, cue, profile, mass, transfer)
            };
            let hand = controls.stroke.take().zip(hit).map(|(mut stroke, hit)| {
                stroke.trace.delivery.shaft_mps = hit.shaft_mps;
                stroke.trace
            });
            let anchor = controls.cue_origin(&session, &table.sim);
            let camera = controls.camera(anchor);
            replay.prepare(impact, hand, camera);
            controls.shot_camera = Some(ShotView::Follow(ShotCamera::new(camera)));
            controls.last_shot = Some(shot);
            // Ball rendering interpolates from the previous fixed snapshot.
            // Tick one's starting pose is displayed one fixed interval later.
            let finish = FollowThrough {
                anchor,
                start,
                metres_per_count: hit.map(|_| stroke::metres_per_count(cue, aim.stroke_scale)),
            };
            controls.finish = Some(finish);
            if let Some(hit) = hit {
                finish.track(&stroke_frame, hit.phase, &clock, replay);
            }
            if controls.holding_cue() && stroke_frame.released {
                controls.release_cue(replay, release_time);
            }
            controls.tip = CueTipOffset::CENTER;
            controls.cue_angle = DEFAULT_ELEVATION_RAD;
            controls.resolved = Some(controls.requested());
            info!(
                "Strike practice={} cue={cue:?} hardness={} tip_hardness={:?} gain={:.5} bend_mm={:.3} release={:.3} speed_mps={speed:.4} elevation_deg={:.2} x={:.3} z={:.3} tip=({:.3},{:.3}) grip={:.3}",
                session.setup().practice.id,
                impact.profile.hardness,
                impact.profile.tip,
                impact.transfer_ratio,
                flex.peak_m * 1000.,
                flex.release,
                shot.elevation_rad.to_degrees(),
                shot.direction.x,
                shot.direction.z,
                tip.side,
                tip.height,
                shot.tip_grip
            );
        }
        controls.filter = AimFilter::default();
    }
    if launch.is_some() || stroke_frame.released {
        controls.stroke = None;
    }
}

#[cfg(test)]
mod tests {
    mod chalk;
    mod clearance;
    mod flex;
    mod guides;
    mod observation;
    mod racks;
    mod replay;
    mod retry;
    mod shot_camera;
    mod side_spin;
    use super::*;

    use crate::settings::{CueKind, CueProfile, CueSpeeds, TipHardness};

    // Recorded mouse gestures and their expected speeds use a 1000 ct/s reference.
    const REFERENCE_STROKE: &str = "(aim: (natural_cps: 1000.))";

    pub(super) fn reference_aim() -> Aim {
        Aim {
            natural_cps: 1000.,
            ..default()
        }
    }

    struct Player {
        app: App,
        camera: Entity,
        cue: Entity,
        window: Entity,
    }

    impl Player {
        fn new() -> Self {
            let path = crate::bundled_file("catalog.ron");
            let catalog = billiards_domain::Catalog::load(&path).unwrap();
            let mut app = App::new();
            app.add_plugins((
                MinimalPlugins,
                billiards_game::GamePlugin::new(catalog).with_rack_seed(42),
            ))
            .add_plugins(crate::replay::ReplayPlugin)
            .add_plugins(ControlsPlugin)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(20),
            ))
            // The player's custom mouse calibration must not affect these gestures.
            .insert_resource(Settings::load(
                &std::env::temp_dir().join(format!("billiards-input-{}.ron", std::process::id())),
            ))
            .add_systems(Update, crate::scene::update_view);
            let camera = app.world_mut().spawn(Camera3d::default()).id();
            let cue = app
                .world_mut()
                .spawn((crate::scene::Cue, Transform::default(), Visibility::Visible))
                .id();
            let window = app
                .world_mut()
                .spawn((
                    Window {
                        resolution: (1280, 800).into(),
                        focused: true,
                        ..default()
                    },
                    PrimaryWindow,
                ))
                .id();
            app.update();
            app.update();
            Self {
                app,
                camera,
                cue,
                window,
            }
        }

        fn controls(&self) -> &Controls {
            self.app.world().resource()
        }

        fn view(&self) -> Transform {
            *self.app.world().get::<Transform>(self.camera).unwrap()
        }

        fn observer(&self) -> OrbitCamera {
            self.controls().observer.as_ref().unwrap().camera
        }

        fn replay_camera(&self) -> OrbitCamera {
            self.app
                .world()
                .resource::<Replay>()
                .player
                .as_ref()
                .unwrap()
                .observer
                .camera
        }

        fn scroll(&mut self, lines: f32) {
            let mut scroll = self
                .app
                .world_mut()
                .resource_mut::<AccumulatedMouseScroll>();
            scroll.unit = MouseScrollUnit::Line;
            scroll.delta = Vec2::Y * lines;
            self.frame(&[], false, Vec2::ZERO);
            self.app
                .world_mut()
                .resource_mut::<AccumulatedMouseScroll>()
                .delta = Vec2::ZERO;
        }

        fn ball(&self, id: &str) -> Point {
            self.app.world().resource::<SimState>().balls[id].position
        }

        fn cue_pose(&self) -> Option<Transform> {
            let world = self.app.world();
            (*world.get::<Visibility>(self.cue).unwrap() == Visibility::Visible)
                .then(|| *world.get::<Transform>(self.cue).unwrap())
        }

        fn clip(&self) -> &crate::replay::Clip {
            self.app.world().resource::<Replay>().clip.as_ref().unwrap()
        }

        fn frame(&mut self, keys: &[KeyCode], left: bool, delta: Vec2) {
            let world = self.app.world_mut();
            world.resource_mut::<AccumulatedMouseMotion>().delta = delta;
            let mut input = world.resource_mut::<ButtonInput<KeyCode>>();
            input.reset_all();
            for &key in keys {
                input.press(key);
            }
            let mut buttons = world.resource_mut::<ButtonInput<MouseButton>>();
            buttons.clear();
            if left {
                buttons.press(MouseButton::Left);
            } else {
                buttons.release(MouseButton::Left);
            }
            self.app.update();
        }

        fn key(&mut self, key: KeyCode) {
            self.frame(&[key], false, Vec2::ZERO);
        }

        fn reset_layout(&mut self) {
            self.app.world_mut().resource_mut::<Session>().reset();
            self.frame(&[], false, Vec2::ZERO);
        }

        fn held_motion(&mut self, delta: Vec2) {
            let world = self.app.world_mut();
            world.resource_mut::<ButtonInput<KeyCode>>().clear();
            world.resource_mut::<AccumulatedMouseMotion>().delta = delta;
            self.app.update();
        }

        fn push(&mut self, counts_per_sec: f32) {
            let step = Vec2::Y * (counts_per_sec * 0.020);
            self.frame(&[KeyCode::KeyS], false, step * 5.);
            for _ in 0..5 {
                self.held_motion(-step);
            }
        }

        fn load_profile(&mut self, profile: &str) {
            let path = std::env::temp_dir().join(format!(
                "pool-profile-{}-{:?}.ron",
                std::process::id(),
                std::thread::current().id()
            ));
            let file = path.with_extension("player.ron");
            std::fs::write(&file, profile).unwrap();
            let settings = Settings::load(&path);
            std::fs::remove_file(file).unwrap();
            assert!(!settings.save_failed);
            self.app.insert_resource(settings);
        }

        fn equip(&mut self, cue: CueKind, hardness: u8, tip: TipHardness) {
            self.load_profile(&format!(
                "(cue: {cue:?}, cue_profiles: {{{cue:?}: (hardness: {hardness}, tip: {tip:?})}}, aim: (natural_cps: 1000., strike_volume: 0.))"
            ));
            assert_eq!(
                self.app.world().resource::<Settings>().profile(),
                CueProfile::new(hardness, tip)
            );
        }

        // Use the smallest standard rack for free rolls. The cue ball and
        // cloth are identical and no object ball is in reach of these shots.
        fn position_play() -> Self {
            let mut p = Self::new();
            assert!(
                p.app
                    .world_mut()
                    .resource_mut::<Session>()
                    .rerack(billiards_game::Rack::Four)
            );
            p.frame(&[], false, Vec2::ZERO);
            p
        }

        fn settle(&mut self) {
            let world = self.app.world_mut();
            for _ in 0..6000 {
                if world.resource::<Session>().phase() != SessionPhase::InMotion {
                    return;
                }
                world.run_schedule(FixedUpdate);
            }
            panic!("shot did not settle");
        }

        fn overview(&mut self) {
            self.key(KeyCode::KeyO);
            let world = self.app.world_mut();
            // Headless host: supply the viewport that the render plugin normally sets.
            let mut projection = world.get_mut::<Projection>(self.camera).unwrap();
            projection.update(1280., 800.);
            let clip = projection.get_clip_from_view();
            let mut camera = world.get_mut::<Camera>(self.camera).unwrap();
            camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
                physical_size: UVec2::new(1280, 800),
                scale_factor: 1.,
            });
            camera.computed.clip_from_view = clip;
            let cursor = world.get::<CursorOptions>(self.window).unwrap();
            assert!(cursor.visible && cursor.grab_mode == CursorGrabMode::None);
        }

        fn point_at(&mut self, at: Point, left: bool) {
            let world = self.app.world_mut();
            let camera = world.get::<Camera>(self.camera).unwrap();
            let transform = world.get::<GlobalTransform>(self.camera).unwrap();
            let pos = camera
                .world_to_viewport(transform, Vec3::new(at.x, 0.83, at.z))
                .unwrap();
            world
                .get_mut::<Window>(self.window)
                .unwrap()
                .set_cursor_position(Some(pos));
            self.frame(&[], left, Vec2::ZERO);
        }
    }

    #[test]
    fn a_fresh_profile_uses_the_calibrated_natural_push() {
        let mut player = Player::new();
        let natural_cps = player.app.world().resource::<Settings>().aim().natural_cps;
        assert_eq!(natural_cps, 1085.089);
        player.push(natural_cps);
        assert_eq!(player.clip().impact.cue, CueKind::Snooker);
        assert!((player.clip().impact.shot.speed_mps - 1.2062222).abs() < 1e-5);
    }

    #[test]
    fn four_short_position_shots_stop_at_distinct_distances_on_the_default_cloth() {
        let mut player = Player::position_play();
        player.load_profile(REFERENCE_STROKE);
        for (cps, target) in [(253., 0.101), (342., 0.215), (423., 0.380), (499., 0.576)] {
            player.reset_layout();
            let start = player.ball("cue");
            player.push(cps);
            player.settle();
            let stop = player.ball("cue");
            let distance = stop.x - start.x;
            eprintln!(
                "push {cps} ct/s  {:.4} m/s  {distance:.4} m",
                player.clip().impact.shot.speed_mps
            );
            assert!(
                (distance - target).abs() < 0.012,
                "expected {target} m, got {distance}"
            );
            assert!((stop.z - start.z).abs() < 1e-5);
        }
    }

    #[test]
    fn identical_manual_strokes_change_real_stops_without_audio_or_rendering() {
        let mut player = Player::position_play();
        let mut previous_row = [f32::INFINITY; 3];
        for hardness in 5..=7 {
            let mut previous = 0.;
            for (index, tip) in TipHardness::ALL.into_iter().enumerate() {
                player.equip(CueKind::Snooker, hardness, tip);
                player.reset_layout();
                let start = player.ball("cue");
                player.push(499.);
                player.settle();
                let report = player
                    .app
                    .world()
                    .resource::<Session>()
                    .last_report()
                    .unwrap();
                let distance = player.ball("cue").x - start.x;
                let speed = report.command.speed_mps;
                eprintln!(
                    "{hardness} / {}  {tip:?}  {speed:.6} m/s  {:.3} cm",
                    10 - hardness,
                    distance * 100.
                );
                assert_eq!(report.command, player.clip().impact.shot);
                assert!((distance - report.cue_path_m).abs() < 1e-5);
                assert!((0.52..0.63).contains(&distance), "got {distance}");
                assert!(distance > previous && distance < previous_row[index]);
                previous = distance;
                previous_row[index] = distance;
            }
        }
    }

    #[test]
    fn profiles_change_offset_shots_once_and_fixed_speed_keeps_the_same_ball_motion() {
        use TipHardness::*;
        let mut a = Player::position_play();
        let mut b = Player::position_play();
        a.equip(CueKind::American, 5, Soft);
        b.equip(CueKind::American, 7, Hard);
        let state = |p: &Player| p.app.world().resource::<SimState>().balls["cue"].clone();
        for (side, height) in [(0., 0.45), (0., -0.45), (-0.5, 0.), (0.3, -0.4)] {
            let tip = CueTipOffset { side, height };
            for p in [&mut a, &mut b] {
                p.reset_layout();
                p.app.world_mut().resource_mut::<Controls>().tip = tip;
                p.push(2000.);
                let impact = p.clip().impact;
                let factor = tip.speed_factor(
                    p.app
                        .world()
                        .resource::<Session>()
                        .setup()
                        .table
                        .ball_mass_kg,
                );
                let center = if impact.profile.tip == Soft {
                    4.455 * 0.985
                } else {
                    4.545 * 1.015
                };
                assert!((impact.shot.speed_mps - center * factor).abs() < 2e-6);
                assert_eq!(impact.shot.tip, tip);
                assert_eq!(impact.shot.squirt_scale, 1.);
            }
            assert!(state(&a).velocity.length() < state(&b).velocity.length());
            assert!(
                Vec3::from(state(&a).angular_velocity).length()
                    < Vec3::from(state(&b).angular_velocity).length()
            );
            for p in [&mut a, &mut b] {
                p.reset_layout();
                // The two manual speeds left different scuffs. Isolate cue
                // hardness in the fixed-speed comparison at equal grip.
                p.key(KeyCode::KeyG);
                p.app.world_mut().resource_mut::<Controls>().tip = tip;
                p.key(KeyCode::KeyT);
                assert_eq!(p.clip().impact.shot.tip_grip, 1.);
                assert_eq!(p.clip().impact.shot.speed_mps, 2.);
                assert_eq!(p.clip().impact.transfer_ratio, 1.);
            }
            assert_ne!(a.cue_pose(), b.cue_pose());
            for _ in 0..12 {
                let (left, right) = (state(&a), state(&b));
                assert_eq!(left.position, right.position);
                assert_eq!(left.velocity, right.velocity);
                assert_eq!(left.angular_velocity, right.angular_velocity);
                assert_eq!(left.rotation, right.rotation);
                a.frame(&[], false, Vec2::ZERO);
                b.frame(&[], false, Vec2::ZERO);
            }
        }
    }

    #[test]
    fn dry_runs_leave_the_layout_replay_and_tip_intact_and_apply_the_median_only_on_save() {
        use KeyCode::*;
        let path = std::env::temp_dir().join(format!("pool-dry-{}.ron", std::process::id()));
        let profile = path.with_extension("player.ron");
        std::fs::write(&profile, "(cue: Snooker, aim: (stroke_scale: 0.55))").unwrap();
        let mut p = Player::position_play();
        p.app.insert_resource(Settings::load(&path));
        p.push(500.);
        p.frame(&[], false, Vec2::ZERO);
        p.settle();
        p.frame(&[KeyE], false, Vec2::new(40., 20.));
        p.frame(&[], false, Vec2::ZERO);
        let tip = p.controls().tip();
        let pos = p.ball("cue");
        let shot = p.clip().impact.shot;
        let duration = p.clip().duration();
        let generation = p.app.world().resource::<Session>().generation();
        p.overview();
        p.key(F2);
        p.key(KeyK);
        assert!(p.cue_pose().is_some());
        p.frame(&[KeyS], false, Vec2::Y * 16.);
        p.held_motion(-Vec2::Y * 16.);
        p.frame(&[], false, Vec2::ZERO);
        let cal = p
            .app
            .world()
            .resource::<Settings>()
            .calibration
            .as_ref()
            .unwrap();
        assert!(cal.retry && cal.count == 0);
        p.push(600.);
        p.key(Escape);
        assert!(p.app.world().resource::<Settings>().calibration.is_none());
        assert!(p.controls().overhead());
        p.key(KeyK);
        for (i, speed) in [1200., 2600., 1100.].into_iter().enumerate() {
            p.push(speed);
            p.held_motion(Vec2::Y * 120.);
            p.held_motion(Vec2::NEG_Y * 180.);
            assert_eq!(
                p.app
                    .world()
                    .resource::<Settings>()
                    .calibration
                    .as_ref()
                    .unwrap()
                    .count,
                i + 1
            );
            p.frame(&[], false, Vec2::ZERO);
        }
        let settings = p.app.world().resource::<Settings>();
        assert!(settings.calibration.is_none());
        assert!((settings.draft.as_ref().unwrap().aim.natural_cps - 1200.).abs() < 0.001);
        assert_eq!(settings.aim().natural_cps, 1000. / 0.55);
        assert_eq!(p.ball("cue"), pos);
        assert_eq!(p.clip().impact.shot, shot);
        assert_eq!(p.clip().duration(), duration);
        assert_eq!(p.controls().tip(), tip);
        assert_eq!(p.app.world().resource::<Session>().generation(), generation);
        p.key(F2);
        let saved = Settings::load(&path);
        assert_eq!(saved.aim().stroke_scale, 0.55);
        assert!((saved.aim().natural_cps - 1200.).abs() < 0.001);
        assert_eq!(saved.cue(), CueKind::Snooker);
        std::fs::remove_file(profile).unwrap();
        p.key(KeyO);
        p.reset_layout();
        p.push(1200.);
        assert!((p.clip().impact.shot.speed_mps - 1.2062222).abs() < 1e-5);
    }

    #[test]
    fn focus_loss_discards_a_dry_run_without_feeding_a_held_push_to_the_table() {
        use KeyCode::*;
        let mut p = Player::new();
        let start = p.ball("cue");
        p.key(F2);
        p.key(KeyK);
        p.frame(&[KeyS], false, Vec2::Y * 80.);
        assert!(p.controls().withdrawal().is_some());
        p.app
            .world_mut()
            .get_mut::<Window>(p.window)
            .unwrap()
            .focused = false;
        p.held_motion(Vec2::NEG_Y * 90.);
        assert!(p.app.world().resource::<Settings>().calibration.is_none());
        assert!(p.controls().withdrawal().is_none());
        assert!(
            p.app
                .world()
                .get::<CursorOptions>(p.window)
                .unwrap()
                .visible
        );
        p.app
            .world_mut()
            .get_mut::<Window>(p.window)
            .unwrap()
            .focused = true;
        p.key(Escape);
        p.frame(&[], true, Vec2::ZERO);
        p.frame(&[], false, Vec2::ZERO);
        assert!(p.controls().engaged && p.controls().last_shot.is_none());
        assert_eq!(p.ball("cue"), start);
        assert!(p.app.world().resource::<Replay>().clip.is_none());
        assert_eq!(p.app.world().resource::<Settings>().aim(), Aim::default());
    }

    #[test]
    fn forward_replay_sounds_once_at_contact_but_seeks_and_pauses_stay_silent() {
        use KeyCode::*;
        let mut p = Player::position_play();
        let sounds = |p: &mut Player| {
            p.app
                .world_mut()
                .resource_mut::<Messages<CueImpact>>()
                .drain()
                .count()
        };
        p.push(200.);
        assert_eq!(sounds(&mut p), 1);
        p.frame(&[], false, Vec2::ZERO);
        p.settle();
        assert_eq!(sounds(&mut p), 0);
        p.key(KeyR);
        let hit = p.clip().strike_time();
        let before = |p: &mut Player| {
            let mut replay = p.app.world_mut().resource_mut::<Replay>();
            let player = replay.player.as_mut().unwrap();
            player.time = hit - 0.010;
            player.paused = false;
        };
        before(&mut p);
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(sounds(&mut p), 1);
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(sounds(&mut p), 0);
        for key in [ArrowLeft, ArrowRight, Home, Space] {
            before(&mut p);
            p.key(key);
            assert_eq!(sounds(&mut p), 0);
        }
        p.key(ArrowRight);
        assert_eq!(sounds(&mut p), 0);
        p.key(ArrowLeft);
        p.key(ArrowDown);
        p.key(Space);
        for _ in 0..2 {
            p.frame(&[], false, Vec2::ZERO);
        }
        assert_eq!(sounds(&mut p), 1);
    }

    #[test]
    fn pending_and_replayed_impacts_keep_the_original_cue_tip_and_pose() {
        use bevy::time::TimeUpdateStrategy::ManualDuration;
        use std::time::Duration;
        let mut p = Player::position_play();
        let drain = |player: &mut Player| {
            player
                .app
                .world_mut()
                .resource_mut::<Messages<CueImpact>>()
                .drain()
                .collect::<Vec<_>>()
        };
        p.equip(CueKind::Snooker, 5, TipHardness::Soft);
        p.frame(&[KeyCode::KeyS], false, Vec2::Y * 20.);
        p.held_motion(Vec2::NEG_Y * 10.);
        p.held_motion(Vec2::NEG_Y * 9.);
        p.app.insert_resource(ManualDuration(Duration::ZERO));
        p.held_motion(Vec2::NEG_Y);
        let pending = p.app.world().resource::<Replay>().latest().unwrap().0;
        assert!(drain(&mut p).is_empty());
        assert_eq!(pending.cue, CueKind::Snooker);
        assert_eq!(pending.profile, CueProfile::new(5, TipHardness::Soft));
        // Force a settings change in the gap before the first fixed step.
        p.equip(CueKind::Break, 9, TipHardness::Hard);
        p.app
            .insert_resource(ManualDuration(Duration::from_millis(20)));
        p.held_motion(Vec2::ZERO);
        assert_eq!(drain(&mut p), [pending]);
        assert_eq!(p.clip().impact, pending);
        let now = p.app.world().resource::<Time<Virtual>>().elapsed_secs_f64();
        let at = p.controls().finish.unwrap().elapsed(now);
        let pose = p.cue_pose().unwrap();
        p.frame(&[], false, Vec2::ZERO);
        p.settle();
        p.key(KeyCode::KeyR);
        let strike = p.clip().strike_time();
        p.app
            .world_mut()
            .resource_mut::<Replay>()
            .player
            .as_mut()
            .unwrap()
            .time = strike + at - 0.020;
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(drain(&mut p), [pending]);
        let played = p.cue_pose().unwrap();
        assert!(pose.translation.abs_diff_eq(played.translation, 1e-6));
        assert!(pose.rotation.abs_diff_eq(played.rotation, 1e-6));
    }

    #[test]
    fn resetting_a_reserved_shot_discards_its_profile_before_a_direct_command() {
        use bevy::time::TimeUpdateStrategy::ManualDuration;
        use std::time::Duration;
        let mut p = Player::new();
        p.app.insert_resource(ManualDuration(Duration::ZERO));
        p.key(KeyCode::KeyT);
        assert!(p.app.world().resource::<Replay>().latest().is_some());
        p.equip(CueKind::Snooker, 7, TipHardness::Hard);
        p.app
            .insert_resource(ManualDuration(Duration::from_millis(20)));
        p.reset_layout();
        assert!(p.app.world().resource::<Replay>().latest().is_none());
        let mut command = ShotCommand::centered(Point::new(1., 0.), 2.25);
        command.tip.side = 0.4;
        assert!(p.app.world_mut().resource_mut::<Session>().shoot(command));
        p.frame(&[], false, Vec2::ZERO);
        let impact = p.clip().impact;
        assert_eq!(impact.shot, command);
        assert_eq!(impact.cue, CueKind::Snooker);
        assert_eq!(impact.profile.hardness, 7);
        assert_eq!(impact.transfer_ratio, 1.);
    }

    #[test]
    fn continued_mouse_motion_changes_only_the_cue_and_replays_at_the_same_time() {
        use KeyCode::*;
        let mut push = Player::position_play();
        let mut stop = Player::position_play();
        for p in [&mut stop, &mut push] {
            p.push(500.);
        }
        let mut poses = vec![];
        for i in 1..=16 {
            stop.held_motion(Vec2::ZERO);
            push.held_motion(if i <= 4 {
                Vec2::NEG_Y * 10.
            } else {
                Vec2::ZERO
            });
            assert_eq!(stop.controls().last_shot, push.controls().last_shot);
            assert_eq!(stop.ball("cue"), push.ball("cue"));
            let spin =
                |p: &Player| p.app.world().resource::<SimState>().balls["cue"].angular_velocity;
            assert_eq!(spin(&stop), spin(&push));
            let now = push
                .app
                .world()
                .resource::<Time<Virtual>>()
                .elapsed_secs_f64();
            let elapsed = push.controls().finish.unwrap().elapsed(now);
            poses.push((elapsed, push.cue_pose().unwrap()));
        }
        let delta = push.cue_pose().unwrap().translation.x - stop.cue_pose().unwrap().translation.x;
        assert!((0.003..0.006).contains(&delta), "{delta}");
        push.frame(&[], false, Vec2::ZERO);
        push.settle();
        push.key(KeyR);
        let strike = push.clip().strike_time();
        for (at, pose) in poses.into_iter().rev() {
            let mut replay = push.app.world_mut().resource_mut::<Replay>();
            let player = replay.player.as_mut().unwrap();
            player.time = strike + at;
            player.paused = true;
            push.frame(&[], false, Vec2::ZERO);
            let played = push.cue_pose().unwrap();
            assert!(pose.translation.abs_diff_eq(played.translation, 1e-6));
            assert_eq!(pose.rotation, played.rotation);
        }
    }

    #[test]
    fn same_frame_reversal_hits_once_before_physics_and_keeps_the_original_anchor() {
        let mut player = Player::new();
        player.load_profile(REFERENCE_STROKE);
        let start = player.ball("cue");
        let address = player.cue_pose().unwrap();
        // Sum is zero. The second gesture is already past first contact.
        for y in [12., -12., 18., -18.] {
            player
                .app
                .world_mut()
                .write_message(MouseMotion { delta: Vec2::Y * y });
        }
        player.key(KeyCode::KeyS);
        let shot = player.controls().last_shot.unwrap();
        assert!((shot.speed_mps - 1.095135).abs() < 1e-5);
        assert!(player.ball("cue").x > start.x);
        assert_eq!(player.clip().anchor.x, start.x);
        let world = player.app.world();
        let tick = world.resource::<SimState>().tick();
        let alpha = world.resource::<Time<Fixed>>().overstep_fraction_f64();
        let t = (tick as f64 - 1. + alpha) / billiards_sim::HZ;
        assert!((t - 0.010).abs() < 0.5 / billiards_sim::HZ);
        let shown = player
            .controls()
            .finish
            .unwrap()
            .elapsed(world.resource::<Time<Virtual>>().elapsed_secs_f64());
        assert!((t - shown).abs() < 1e-7);
        let first = player.cue_pose().unwrap();
        let travel = first.translation.distance(address.translation);
        assert!((ADDRESS_GAP_M..ADDRESS_GAP_M + shot.speed_mps * t as f32).contains(&travel));
        assert!(first.translation.abs_diff_eq(
            address.translation + address.rotation * Vec3::Y * travel,
            1e-6
        ));
        player.held_motion(Vec2::splat(500.));
        player.held_motion(-Vec2::splat(500.));
        assert_eq!(player.controls().last_shot, Some(shot));
        assert_eq!(player.controls().yaw, 0.);
        assert!(player.app.world().resource::<SimState>().tick() > tick);
    }

    #[test]
    fn key_up_between_two_reports_records_the_subframe_release_time() {
        let mut p = Player::new();
        p.push(400.);
        let t = p.app.world().resource::<Time<Virtual>>().elapsed_secs_f64();
        let before = p.controls().finish.unwrap().elapsed(t);
        let motion = WindowEvent::MouseMotion(MouseMotion {
            delta: Vec2::NEG_Y * 20.,
        });
        let release = release_s(p.window);
        for event in [motion.clone(), release, motion] {
            p.app.world_mut().write_message(event);
        }
        p.frame(&[], false, Vec2::NEG_Y * 40.);
        assert!((p.clip().cue_release().unwrap() - before - 0.010).abs() < 1e-7);
        assert!(p.cue_pose().is_none());
    }

    fn release_s(window: Entity) -> WindowEvent {
        use bevy::input::{
            ButtonState,
            keyboard::{Key, KeyboardInput},
        };
        WindowEvent::KeyboardInput(KeyboardInput {
            key_code: KeyCode::KeyS,
            logical_key: Key::Character("s".into()),
            state: ButtonState::Released,
            text: None,
            repeat: false,
            window,
        })
    }

    #[test]
    fn the_order_of_key_up_and_mouse_motion_decides_a_quick_release() {
        for hit_first in [true, false] {
            let mut player = Player::new();
            player.load_profile(REFERENCE_STROKE);
            player.frame(&[KeyCode::KeyS], false, Vec2::Y * 16.);
            let motion = MouseMotion {
                delta: -Vec2::Y * 16.,
            };
            let release = release_s(player.window);
            let mut packets = [WindowEvent::MouseMotion(motion), release];
            if !hit_first {
                packets.reverse();
            }
            let world = player.app.world_mut();
            for packet in packets {
                world.write_message(packet);
            }
            world.write_message(motion);
            player.frame(&[], false, motion.delta);
            assert!(player.controls().withdrawal().is_none() && !player.controls().holding_cue());
            assert_eq!(player.controls().elevation, DEFAULT_ELEVATION);
            if hit_first {
                assert!((player.clip().impact.shot.speed_mps - 0.764693).abs() < 1e-5);
                assert!(player.clip().cue_release().unwrap() < 0.020);
                assert!(player.cue_pose().is_none());
            } else {
                assert!(player.controls().last_shot.is_none());
                assert!(player.cue_pose().is_some());
            }
        }
    }

    #[test]
    fn strike_uses_the_nearest_available_step_even_above_the_physics_frame_rate() {
        use bevy::time::TimeUpdateStrategy;
        use std::time::Duration;

        let mut p = Player::new();
        // Walk the fixed-clock remainder in increments of 1/25 of a step.
        p.app
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(
                166_667,
            )));
        let (mut old_error, mut new_error, mut total) = (0., 0., 0.);
        for _ in 0..25 {
            p.frame(&[], false, Vec2::ZERO);
            let fixed = p.app.world().resource::<Time<Fixed>>();
            let step = fixed.timestep().as_secs_f64();
            for fps in [30., 60., 90., 120., 144., 240., 360.] {
                let mut clock = Time::<Virtual>::default();
                clock.advance_by(Duration::from_secs_f64(1. / fps));
                let available = ((fixed.overstep() + clock.delta()).as_nanos()
                    / fixed.timestep().as_nanos()) as u32;
                for i in 0..=20 {
                    let phase = i as f64 / 20.;
                    let (skip, start) = strike_tick(&clock, fixed, phase);
                    assert!(skip < available.max(1));
                    let target = fixed.overstep().as_secs_f64() + phase * clock.delta_secs_f64();
                    let error = (start - fixed.elapsed_secs_f64() - target).abs();
                    assert!(error <= step + 1e-9);
                    for tick in 1..=available {
                        assert!(error <= (tick as f64 * step - target).abs() + 1e-9);
                    }
                    if available > 0 {
                        old_error += (step - target).abs();
                        new_error += error;
                        total += 1.;
                    }
                }
            }
        }
        eprintln!(
            "first-frame timing over {total} inputs, mean absolute error {:.3} -> {:.3} ms",
            old_error * 1000. / total,
            new_error * 1000. / total
        );
        assert!(new_error < 0.4 * old_error);
    }

    #[test]
    fn release_before_the_first_tick_is_recorded_without_a_second_strike() {
        use bevy::time::TimeUpdateStrategy::ManualDuration;
        use std::time::Duration;
        let mut player = Player::new();
        player.frame(&[KeyCode::KeyS], false, Vec2::Y * 20.);
        player.app.insert_resource(ManualDuration(Duration::ZERO));
        player.held_motion(-Vec2::Y * 20.);
        assert!(player.controls().holding_cue());
        assert!(
            player
                .app
                .world()
                .resource::<Session>()
                .active_command()
                .is_none()
        );
        player.frame(&[], false, Vec2::ZERO);
        assert!(player.cue_pose().is_none());
        player
            .app
            .insert_resource(ManualDuration(Duration::from_millis(20)));
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.clip().cue_release(), Some(0.));
        assert_eq!(
            player.clip().impact.shot,
            player.controls().last_shot.unwrap()
        );
        assert!(player.cue_pose().is_none());
    }

    #[test]
    fn a_soft_shot_holds_past_settling_and_replay_obeys_the_recorded_release() {
        use KeyCode::*;
        let mut player = Player::new();
        player.load_profile(REFERENCE_STROKE);
        let camera = |p: &Player| *p.app.world().get::<Transform>(p.camera).unwrap();
        let before = camera(&player);
        let address = player.cue_pose().unwrap();
        player.frame(&[KeyS], false, Vec2::Y * 12.);
        for _ in 0..3 {
            player.held_motion(-Vec2::Y * 4.);
        }
        let shot = player.controls().last_shot.unwrap();
        assert!((shot.speed_mps - 0.172621).abs() < 1e-5);
        for _ in 0..12 {
            player.held_motion(Vec2::ZERO);
        }
        let held = player.cue_pose().unwrap();
        assert!((0.011..0.015).contains(&held.translation.distance(address.translation)));
        for _ in 0..160 {
            player.held_motion(Vec2::new(90., -100.));
            assert_eq!(player.cue_pose(), Some(held));
            assert_eq!(camera(&player), before);
        }
        assert_eq!(
            player.app.world().resource::<Session>().phase(),
            SessionPhase::Ready
        );
        assert_eq!(player.controls().last_shot, Some(shot));
        player.frame(&[], false, Vec2::splat(500.));
        assert!(!player.controls().holding_cue());
        assert_eq!(player.controls().yaw, 0.);
        assert_ne!(camera(&player), before);
        assert_ne!(player.cue_pose().unwrap(), held);

        let hit = player.clip().strike_time();
        let release = hit + player.clip().cue_release().unwrap();
        assert!(release > hit + 3. && player.clip().duration() > release);
        player.key(KeyR);
        for (at, visible) in [
            (release - 0.01, true),
            (release, false),
            (release + 0.01, false),
            (hit + 0.2, true),
        ] {
            let mut replay = player.app.world_mut().resource_mut::<Replay>();
            let view = replay.player.as_mut().unwrap();
            view.paused = true;
            view.time = at;
            player.frame(&[], false, Vec2::ZERO);
            assert_eq!(player.cue_pose(), visible.then_some(held));
        }
        player.key(ArrowDown);
        player.key(ArrowDown);
        player.key(Space);
        assert_eq!(
            player
                .app
                .world()
                .resource::<Replay>()
                .player
                .as_ref()
                .unwrap()
                .speed,
            0.25
        );
        assert_eq!(player.cue_pose(), Some(held));
        player.key(KeyR);
        assert!(!player.controls().holding_cue());
    }

    #[test]
    fn a_draw_with_english_cannot_pull_the_held_cue_backward_or_rearm_it() {
        use KeyCode::*;
        let mut player = Player::new();
        let start = player.ball("cue");
        assert!(
            player
                .app
                .world_mut()
                .resource_mut::<SimState>()
                .place_ball("1", start + Point::new(0.12, 0.))
        );
        player.frame(&[KeyE], false, Vec2::new(16., 152.));
        player.frame(&[], false, Vec2::ZERO);
        let address = player.cue_pose().unwrap();
        player.frame(&[KeyS], false, Vec2::Y * 120.);
        player.held_motion(-Vec2::Y * 60.);
        player.held_motion(-Vec2::Y * 60.);
        let shot = player.controls().last_shot.unwrap();
        assert!(shot.tip.side > 0. && shot.tip.height < -0.45);
        for _ in 0..12 {
            player.held_motion(Vec2::ZERO);
        }
        let held = player.cue_pose().unwrap();
        assert!((0.045..0.120).contains(&held.translation.distance(address.translation)));
        for _ in 0..35 {
            player.held_motion(Vec2::new(-25., 300.));
            assert_eq!(player.cue_pose(), Some(held));
        }
        assert!(player.ball("cue").x < start.x);
        player.frame(&[], false, Vec2::ZERO);
        assert!(player.cue_pose().is_none());
        let release = player.clip().cue_release().unwrap();
        player.key(KeyS);
        player.held_motion(-Vec2::Y * 400.);
        assert!(player.cue_pose().is_none());
        assert_eq!(player.clip().cue_release(), Some(release));
        assert_eq!(player.controls().last_shot, Some(shot));
    }

    #[test]
    fn t_hides_at_four_tenths_and_focus_loss_or_reset_clears_manual_holds() {
        use KeyCode::*;
        let mut player = Player::new();
        for keys in [&[KeyT][..], &[ShiftLeft, KeyT]] {
            player.frame(keys, false, Vec2::ZERO);
            assert_eq!(player.clip().cue_release(), Some(0.4));
            for _ in 0..19 {
                player.frame(&[], false, Vec2::ZERO);
                assert!(player.cue_pose().is_some());
            }
            player.frame(&[], false, Vec2::ZERO);
            assert!(player.cue_pose().is_none());
            player.reset_layout();
        }
        for lose_focus in [false, true] {
            player.frame(&[KeyS], false, Vec2::Y * 20.);
            player.held_motion(-Vec2::Y * 20.);
            assert!(player.controls().holding_cue());
            if lose_focus {
                player
                    .app
                    .world_mut()
                    .get_mut::<Window>(player.window)
                    .unwrap()
                    .focused = false;
                player.held_motion(Vec2::ZERO);
                assert!(player.cue_pose().is_none());
                assert!(player.clip().cue_release().is_some());
            } else {
                player.reset_layout();
                assert!(player.cue_pose().is_some());
            }
            assert!(player.controls().finish.is_none());
        }
    }

    #[test]
    fn tip_adjustment_is_framerate_independent_and_clamps_to_a_circle() {
        for fine in [false, true] {
            let aim = Aim::default();
            for fps in [30, 60, 144, 240] {
                let mut edit = TipEdit::new(CueTipOffset::CENTER);
                let dt = 1. / fps as f32;
                for _ in 0..fps / 2 {
                    edit.advance(Vec2::new(192., -256.) * dt, dt, aim, fine);
                }
                let gain = if fine { aim.fine_scale } else { 1. };
                let point = edit.preview();
                // Exact integration of the first-order filter for a constant input.
                let response = 1. - aim.smoothing_ms / 500.;
                assert!((point.side - gain * 0.3 * response).abs() < 1e-5);
                assert!((point.height - gain * 0.4 * response).abs() < 1e-5);
                for _ in 0..fps / 2 {
                    edit.advance(Vec2::ZERO, dt, aim, fine);
                }
                assert!(edit.preview().is_valid());
                assert!((edit.preview().side - gain * 0.3).abs() < 1e-5);
            }
        }
        let mut edit = TipEdit::new(CueTipOffset::CENTER);
        let aim = Aim {
            smoothing_ms: 0.,
            ..default()
        };
        edit.advance(Vec2::splat(5000.), 0.01, aim, false);
        let rim = edit.preview();
        assert!(rim.is_valid() && rim.side > 0.35 && rim.height < -0.35);
        edit.advance(Vec2::splat(-1.), 0.01, aim, false);
        assert!(edit.preview().side < rim.side && edit.preview().height > rim.height);
    }

    #[test]
    fn e_locks_the_camera_and_the_release_never_leaks_into_aim_or_stroke() {
        let mut player = Player::new();
        player.frame(&[], false, Vec2::new(14., -20.));
        let view = *player.app.world().get::<Transform>(player.camera).unwrap();
        let zoom = player.controls().zoom;
        player.frame(
            &[KeyCode::KeyE, KeyCode::KeyS, KeyCode::KeyT],
            true,
            Vec2::new(80., -64.),
        );
        assert!(player.controls().adjusting_tip());
        let preview = player.controls().tip();
        assert!(preview.side > 0. && preview.height > 0.);
        assert!(player.controls().last_shot.is_none() && player.controls().withdrawal().is_none());
        assert!(!player.controls().zooming && player.controls().zoom == zoom);
        player.frame(&[], false, Vec2::splat(800.));
        let tip = player.controls().tip();
        assert!(!player.controls().adjusting_tip());
        assert!((tip.side - 0.25).abs() < 1e-6 && (tip.height - 0.20).abs() < 1e-6);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(
            *player.app.world().get::<Transform>(player.camera).unwrap(),
            view
        );
        player.frame(&[KeyCode::KeyE], false, Vec2::new(30., 30.));
        player.key(KeyCode::Escape);
        assert!(player.controls().engaged && player.controls().tip() == tip);
        player.frame(&[KeyCode::KeyE], false, Vec2::splat(-55.));
        player.key(KeyCode::F2);
        assert_eq!(player.controls().tip(), tip);
        player.key(KeyCode::Escape);
        player
            .app
            .world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        player.key(KeyCode::KeyE);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.controls().tip(), CueTipOffset::CENTER);
    }

    #[test]
    fn committed_tip_survives_cancelling_a_stroke_but_resets_on_accepted_shots() {
        let mut player = Player::new();
        player.load_profile(REFERENCE_STROKE);
        player.frame(&[KeyCode::KeyE], false, Vec2::new(-96., 128.));
        player.frame(&[], false, Vec2::ZERO);
        let tip = player.controls().tip();
        assert!(tip.side < 0. && tip.height < 0.);
        player.frame(&[KeyCode::KeyS], false, Vec2::Y * 30.);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.controls().tip(), tip);
        player.frame(&[KeyCode::KeyS], false, Vec2::Y * 30.);
        player.held_motion(-Vec2::Y * 40.);
        let shot = player.controls().last_shot.unwrap();
        assert_eq!(shot.tip, tip);
        assert!((shot.speed_mps - 2.710646 * 0.8378).abs() < 1e-4);
        assert_eq!(player.controls().tip(), CueTipOffset::CENTER);
        player.frame(&[KeyCode::KeyE], false, Vec2::X * 100.);
        assert!(!player.controls().adjusting_tip());
        let velocity = player.app.world().resource::<SimState>().balls["cue"].angular_velocity;
        assert!(velocity[1] < 0. && velocity[2] > 0.);

        for hard in [false, true] {
            player.reset_layout();
            if player.controls().overview {
                player.key(KeyCode::KeyO);
            }
            player.frame(&[KeyCode::KeyE], false, Vec2::new(-96., 128.));
            player.frame(&[], false, Vec2::ZERO);
            if hard {
                player.overview();
                player.frame(&[KeyCode::ShiftLeft, KeyCode::KeyT], false, Vec2::ZERO);
            } else {
                player.key(KeyCode::KeyT);
            }
            let shot = player.controls().last_shot.unwrap();
            assert_eq!(shot.tip, tip);
            assert_eq!(shot.speed_mps, if hard { 4.5 } else { 2. });
            assert_eq!(player.controls().tip(), CueTipOffset::CENTER);
        }
    }

    #[test]
    fn space_only_skips_the_stationary_tail_of_a_real_side_shot() {
        let mut player = Player::new();
        player.push(200.);
        player.frame(&[], false, Vec2::ZERO);
        player.settle();
        let first = player.clip().impact;
        let mut session = player.app.world_mut().resource_mut::<Session>();
        let mut cloth = session.original_cloth();
        cloth.roll_friction = 0.03;
        cloth.spin_decel_rad_s2 = 2.;
        assert!(session.set_cloth(cloth));
        player.frame(&[KeyCode::KeyE], false, Vec2::X * 160.);
        player.frame(&[], false, Vec2::ZERO);
        player.frame(&[KeyCode::KeyS], false, Vec2::Y * 8.);
        player.held_motion(-Vec2::Y * 8.);
        player.key(KeyCode::Space);
        for _ in 0..100 {
            if player.app.world().resource::<SimState>().only_spinning() {
                break;
            }
            player.frame(&[], false, Vec2::ZERO);
        }
        assert!(player.app.world().resource::<SimState>().only_spinning());
        let at = player.ball("cue");
        player.key(KeyCode::KeyR);
        let (clip, _) = player.app.world().resource::<Replay>().active().unwrap();
        assert_eq!(clip.impact, first);
        player.key(KeyCode::Space);
        player.key(KeyCode::Escape);
        assert!(player.app.world().resource::<SimState>().only_spinning());
        player.key(KeyCode::Space);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(
            player.app.world().resource::<Session>().phase(),
            SessionPhase::Ready
        );
        assert_eq!(player.ball("cue"), at);
        player.key(KeyCode::KeyR);
        let (clip, _) = player.app.world().resource::<Replay>().active().unwrap();
        assert_ne!(clip.impact, first);
        assert_eq!(clip.impact, player.clip().impact);
    }

    #[test]
    fn interrupted_tip_edits_revert_to_the_last_confirmed_contact() {
        let mut player = Player::new();
        player.frame(&[KeyCode::KeyE], false, Vec2::Y * 48.);
        player.frame(&[], false, Vec2::ZERO);
        let saved = player.controls().requested().tip;
        for interrupt in [KeyCode::KeyO, KeyCode::KeyM, KeyCode::F3] {
            player.frame(&[KeyCode::KeyE], false, Vec2::X * 80.);
            assert!(player.controls().adjusting_tip());
            player.key(interrupt);
            assert!(!player.controls().adjusting_tip());
            // Shuffling can put a blocker behind the ball without changing
            // the contact that was saved before the interruption.
            assert_eq!(player.controls().requested().tip, saved);
            assert_eq!(player.controls().tip().side, saved.side);
            if interrupt != KeyCode::F3 {
                assert_eq!(player.controls().tip(), saved);
            }
            if player.controls().overview {
                player.key(KeyCode::KeyO);
            }
            if player.controls().placement.is_some() {
                player.key(KeyCode::Escape);
            }
        }
        let displayed = player.controls().tip();
        player.frame(&[KeyCode::KeyE], false, Vec2::X * 80.);
        player
            .app
            .world_mut()
            .get_mut::<Window>(player.window)
            .unwrap()
            .focused = false;
        player.frame(&[], false, Vec2::ZERO);
        assert!(!player.controls().engaged);
        assert_eq!(player.controls().requested().tip, saved);
        assert_eq!(player.controls().tip(), displayed);
    }

    #[test]
    fn drag_zoom_preserves_aim_and_ignores_recapture_clicks_and_strokes() {
        let mut player = Player::new();
        assert_eq!(player.controls().zoom, 0.6);
        player.key(KeyCode::Escape);
        player.frame(&[], true, Vec2::splat(25.0));
        assert!(player.controls().engaged);
        assert_eq!(player.controls().zoom, DEFAULT_ZOOM);
        player.frame(&[], false, Vec2::ZERO);
        player.frame(&[KeyCode::ControlLeft], true, Vec2::ZERO);
        assert_eq!(player.controls().zoom, DEFAULT_ZOOM);
        player.frame(&[], true, Vec2::new(150., 160.));
        let mid = player.controls().zoom;
        assert!((mid - DEFAULT_ZOOM * std::f32::consts::SQRT_2).abs() < 1e-5);
        player.frame(&[], true, Vec2::new(0., 400.));
        assert_eq!(player.controls().zoom, 2.);
        player.frame(&[], true, Vec2::new(100., -920.));
        assert_eq!(player.controls().zoom, camera::MIN_ZOOM);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.controls().yaw, 0.);
        assert_eq!(player.controls().elevation, DEFAULT_ELEVATION);
        assert_eq!(player.controls().distance, DEFAULT_DISTANCE);
        player.frame(&[KeyCode::KeyS], true, Vec2::new(0., 32.));
        assert!(player.controls().withdrawal().unwrap() > 0.);
        player.key(KeyCode::KeyO);
        player.frame(&[], true, Vec2::splat(100.));
        player.key(KeyCode::KeyO);
        assert_eq!(player.controls().zoom, camera::MIN_ZOOM);
    }

    #[test]
    fn scroll_changes_distance_without_resetting_drag_zoom() {
        let mut player = Player::new();
        player.frame(&[], true, Vec2::Y * 320.);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.controls().zoom, 2. * DEFAULT_ZOOM);
        let world = player.app.world_mut();
        let mut scroll = world.resource_mut::<AccumulatedMouseScroll>();
        scroll.unit = MouseScrollUnit::Line;
        scroll.delta = Vec2::Y;
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.controls().distance, DEFAULT_DISTANCE - 0.065);
        assert_eq!(player.controls().zoom, 2. * DEFAULT_ZOOM);
    }

    #[test]
    fn f3_shuffles_once_per_press_in_both_views_without_realigning_the_player() {
        let mut player = Player::new();
        player.key(KeyCode::KeyM);
        player.held_motion(Vec2::new(55., -75.));
        player.frame(&[], false, Vec2::ZERO);
        let cue = player.ball("cue");
        let opening = player.ball("8");
        {
            let mut controls = player.app.world_mut().resource_mut::<Controls>();
            controls.zoom = 1.4;
            controls.yaw = -0.5;
        }
        player.key(KeyCode::F3);
        let first = player.ball("8");
        assert_ne!(first, opening);
        assert_eq!(player.ball("cue"), cue);
        assert!(!player.controls().overview);
        // Hold F3 for a second frame without a new keydown.
        player
            .app
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        player.app.update();
        assert_eq!(player.ball("8"), first);
        player.overview();
        player.point_at(first, true);
        player.point_at(Point::default(), true);
        assert!(player.controls().placement.is_some());
        player.key(KeyCode::F3);
        let second = player.ball("8");
        assert_ne!(second, first);
        assert!(player.controls().overview && player.controls().placement.is_none());
        assert_eq!(player.controls().zoom, 1.4);
        assert_eq!(player.controls().yaw, -0.5);
        assert_eq!(player.ball("cue"), cue);
        player.key(KeyCode::F2);
        player.key(KeyCode::F3);
        assert_eq!(player.ball("8"), second);
        player.key(KeyCode::Escape);
        player.reset_layout();
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.ball("8"), opening);
    }

    #[test]
    fn m_moves_in_camera_space_without_switching_view_and_can_be_cancelled() {
        let mut player = Player::new();
        let before = player.ball("cue");
        player.app.world_mut().resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_2;
        player.key(KeyCode::KeyM);
        player.frame(
            &[KeyCode::KeyM, KeyCode::KeyT],
            true,
            Vec2::new(100., -200.),
        );
        let target = before + Point::new(-0.15, 0.30);
        assert!((player.controls().preview("cue").unwrap() - target).length() < 1e-5);
        assert!(!player.controls().overview);
        assert_eq!(player.ball("cue"), before);
        assert_eq!(
            player.app.world().resource::<Session>().phase(),
            SessionPhase::Ready
        );
        player.key(KeyCode::Escape);
        assert!(player.controls().engaged && player.controls().placement.is_none());
        assert_eq!(player.ball("cue"), before);
        player.key(KeyCode::KeyM);
        player.held_motion(Vec2::new(100., -200.));
        player.frame(&[], true, Vec2::splat(800.));
        assert!((player.ball("cue") - target).length() < 1e-5);
        assert!(!player.controls().zooming);
        assert_eq!(player.controls().yaw, std::f32::consts::FRAC_PI_2);
        player.key(KeyCode::KeyM);
        player.held_motion(Vec2::splat(-10000.));
        player.frame(&[], false, Vec2::ZERO);
        assert!(player.controls().placement.is_none());
        assert!(player.ball("cue").x < 1.27 && player.ball("cue").z < 0.635);
        assert!(player.ball("cue").x > 1.0);
        assert!(
            player
                .app
                .world()
                .resource::<SimState>()
                .can_place("cue", player.ball("cue"))
        );
    }

    #[test]
    fn m_is_a_hold_in_both_views_and_release_commits_only_the_preview() {
        use KeyCode::*;
        let mut player = Player::new();
        let start = player.ball("cue");
        player.frame(&[KeyM, ShiftLeft], false, Vec2::new(100., -100.));
        let preview = player.controls().preview("cue").unwrap();
        assert!((preview - start - Point::new(0.03, 0.03)).length() < 1e-6);
        player.frame(&[KeyM], true, Vec2::ZERO);
        assert_eq!(player.ball("cue"), start);
        assert!(!player.controls().zooming);
        player.frame(&[], false, Vec2::splat(1000.));
        assert!(player.controls().placement.is_none());
        assert_eq!(player.controls().yaw, 0.);
        assert_eq!(player.ball("cue"), preview);
        player.frame(&[], false, Vec2::splat(100.));
        assert_eq!(player.ball("cue"), preview);
        assert!(player.controls().yaw > 0.);

        player.overview();
        let target = Point::new(-0.2, 0.3);
        player.point_at(target, false);
        player.key(KeyM);
        assert!((player.controls().preview("cue").unwrap() - target).length() < 1e-5);
        player.point_at(player.ball("8"), false);
        assert!((player.ball("cue") - target).length() < 1e-5);
        assert!(player.controls().placement.is_none());
        player.key(KeyM);
        assert!(player.controls().preview("cue").is_none());
        player.frame(&[], false, Vec2::ZERO);
        assert!((player.ball("cue") - target).length() < 1e-5);
        assert!(player.controls().placement.is_none());
    }

    #[test]
    fn rack_shortcuts_only_apply_in_ready_overview_and_preserve_the_recording() {
        use KeyCode::*;
        let mut player = Player::new();
        let count = |p: &Player| p.app.world().resource::<SimState>().balls.len();
        player.key(Digit4);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(count(&player), 16);
        player.key(KeyT);
        player.overview();
        player.key(Digit4);
        assert_eq!(count(&player), 16);
        for _ in 0..1500 {
            if player.app.world().resource::<Session>().phase() == SessionPhase::Ready {
                break;
            }
            player.frame(&[], false, Vec2::ZERO);
        }
        player.key(Digit4);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(count(&player), 5);
        assert!(player.controls().overhead() && player.controls().last_shot.is_none());
        assert_eq!(
            player.app.world().resource::<Session>().rack_template(),
            None
        );
        player.key(KeyR);
        let (clip, _) = player.app.world().resource::<Replay>().active().unwrap();
        assert!(clip.pose("15", 0.).is_some());
        let paper = Some(billiards_game::Rack::ChineseEight);
        assert_eq!(clip.rack_template(clip.strike_time() + 0.1), paper);
        assert_eq!(clip.rack_template(clip.duration()), None);
        assert_eq!(clip.rack_template(0.), paper);
        player.key(Digit8);
        player.key(KeyR);
        assert_eq!(count(&player), 5);
        for (key, expected) in [(Numpad6, 7), (Digit9, 10), (Digit8, 16)] {
            player.key(key);
            player.frame(&[], false, Vec2::ZERO);
            assert_eq!(count(&player), expected);
        }
    }

    #[test]
    fn overview_supports_drag_and_two_click_placement_and_rejects_overlap() {
        let mut player = Player::new();
        player.overview();
        let original = player.ball("8");
        let target = Point::new(-0.10, 0.23);
        player.point_at(original, true);
        player.point_at(target, true);
        assert_eq!(player.ball("8"), original);
        assert!((player.controls().preview("8").unwrap() - target).length() < 1e-5);
        player.point_at(target, false);
        assert!((player.ball("8") - target).length() < 1e-5);
        player.point_at(target, true);
        player.point_at(player.ball("cue"), false);
        assert!((player.ball("8") - target).length() < 1e-5);
        assert!(player.controls().placement.is_none());
        let cue = player.ball("cue");
        player.point_at(cue, true);
        player.point_at(cue, false);
        player.point_at(Point::default(), false);
        player.point_at(Point::default(), true);
        assert!(player.ball("cue").length() < 1e-5);
        player.key(KeyCode::KeyO);
        let options = player
            .app
            .world()
            .get::<CursorOptions>(player.window)
            .unwrap();
        assert!(!options.visible && options.grab_mode == CursorGrabMode::Locked);
    }

    #[test]
    fn switching_view_settings_or_focus_aborts_a_preview_without_committing() {
        let mut player = Player::new();
        let start = player.ball("cue");
        player.key(KeyCode::KeyM);
        player.held_motion(Vec2::splat(60.));
        player.overview();
        assert_eq!(player.ball("cue"), start);
        assert!(player.controls().placement.is_none());
        player.point_at(start, true);
        player.point_at(Point::default(), true);
        player.key(KeyCode::F2);
        assert!(player.controls().placement.is_none());
        assert_eq!(player.ball("cue"), start);
        player.key(KeyCode::Escape);
        assert!(player.controls().engaged && player.controls().overview);
        player.point_at(start, true);
        player.point_at(Point::default(), true);
        player
            .app
            .world_mut()
            .get_mut::<Window>(player.window)
            .unwrap()
            .focused = false;
        player.frame(&[], false, Vec2::ZERO);
        assert!(!player.controls().engaged && player.controls().placement.is_none());
        assert_eq!(player.ball("cue"), start);
    }

    #[test]
    fn a_shot_blocks_edits_and_reset_discards_pending_moves() {
        let mut player = Player::new();
        let start = player.ball("cue");
        player.key(KeyCode::KeyT);
        player.key(KeyCode::KeyM);
        assert!(player.controls().placement.is_none());
        player.overview();
        player.point_at(player.ball("8"), true);
        assert!(player.controls().placement.is_none());
        player.reset_layout();
        player.frame(&[], false, Vec2::ZERO);
        player.point_at(start, true);
        player.point_at(Point::default(), true);
        assert!(player.controls().placement.is_some());
        player.reset_layout();
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.ball("cue"), start);
        assert!(player.controls().placement.is_none());
    }

    #[test]
    fn the_previous_shot_replays_the_hand_and_every_fixed_pose_through_the_return() {
        use billiards_sim::{SimSet, pocket::BallPose};
        #[derive(Default, Resource)]
        struct Observed(Vec<[BallPose; 2]>);
        let mut player = Player::new();
        // The strike frame now includes physics. Observe it as well as every
        // later step, before adjudication can move any ball.
        player.app.init_resource::<Observed>().add_systems(
            FixedUpdate,
            (|session: Res<Session>, sim: Res<SimState>, mut path: ResMut<Observed>| {
                if session.active_command().is_some() {
                    assert_eq!(sim.tick() as usize, path.0.len() + 1);
                    path.0.push(sim.poses("10").unwrap());
                }
            })
            .in_set(SimSet::Snapshot),
        );
        let world = player.app.world_mut();
        let mut sim = world.resource_mut::<SimState>();
        assert!(sim.place_ball("cue", Point::new(0.99, 0.355)));
        assert!(sim.place_ball("10", Point::new(1.155, 0.52)));
        world.resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_4;
        player.key(KeyCode::KeyS);
        player.held_motion(Vec2::new(0., 50.));
        let pulled = player.controls().cue_gap();
        assert!((pulled - 0.084).abs() < 1e-6);
        player.held_motion(Vec2::ZERO);
        player.held_motion(Vec2::new(0., -20.));
        let forward = player.controls().cue_gap();
        assert!((forward - (0.045 + ADDRESS_GAP_M * 0.648)).abs() < 1e-6);
        player.held_motion(Vec2::new(0., -35.));
        let shot = player.controls().last_shot.unwrap();
        let world = player.app.world_mut();
        assert!(!world.resource::<Observed>().0.is_empty());
        while world.resource::<Session>().phase() == SessionPhase::InMotion {
            world.run_schedule(FixedUpdate);
            assert!(world.resource::<Observed>().0.len() < 2500);
        }
        let path = std::mem::take(&mut world.resource_mut::<Observed>().0);
        let clip = world.resource::<Replay>().clip.as_ref().unwrap();
        assert_eq!(clip.pots.len(), 1);
        assert_eq!(clip.impact.shot, shot);
        let hit = clip.strike_time();
        // Only 30 of the final 35 counts were needed to reach the ball.
        let last = hit - 0.020 * 30. / 35.;
        assert!((clip.cue_gap(last - 0.04) - pulled).abs() < 1e-6);
        assert!((clip.cue_gap(last - 0.02) - pulled).abs() < 1e-6);
        assert!((clip.cue_gap(last) - forward).abs() < 1e-6);
        assert_eq!(clip.cue_gap(hit), 0.);
        assert!(path.last().unwrap()[1].position.y < -0.25);
        // Visit in reverse order, at both exact and intermediate instants.
        for (i, [a, b]) in path.into_iter().enumerate().rev() {
            for u in [0., 0.25, 0.8, 1.] {
                let t = hit + (i as f64 + u) / billiards_sim::HZ;
                let expected = a.interpolate(b, u as f32);
                let played = clip.pose("10", t).unwrap();
                assert!(expected.position.distance(played.position) < 1e-6);
                assert!(expected.rotation.dot(played.rotation).abs() > 0.99999);
            }
        }
        assert!(
            world
                .resource_mut::<SimState>()
                .place_ball("cue", Point::new(0., -0.5))
        );
        world.resource_mut::<Controls>().yaw = -std::f32::consts::FRAC_PI_2;
        player.key(KeyCode::KeyT);
        player.frame(&[], false, Vec2::ZERO);
        let fresh = player
            .app
            .world()
            .resource::<Replay>()
            .clip
            .as_ref()
            .unwrap();
        assert_eq!(fresh.pose("cue", 0.).unwrap().position.z, -0.5);
        assert!(fresh.pots.is_empty() && fresh.impact.shot != shot);
        player.reset_layout();
        assert!(player.app.world().resource::<Replay>().clip.is_none());
    }

    #[test]
    fn r_never_resets_and_replay_isolated_from_the_live_session() {
        let mut player = Player::new();
        let world = player.app.world_mut();
        assert!(
            world
                .resource_mut::<SimState>()
                .place_ball("cue", Point::new(0., 0.54))
        );
        world.resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_2;
        let initial = player.ball("cue");
        player.key(KeyCode::KeyR);
        assert_eq!(player.ball("cue"), initial);
        assert!(player.app.world().resource::<Replay>().active().is_none());
        assert!(player.app.world().resource::<Replay>().notice > 0.);
        player.key(KeyCode::KeyT);
        for _ in 0..3 {
            player.key(KeyCode::KeyR);
            let replay = player.app.world().resource::<Replay>();
            assert!(replay.active().is_none() && replay.notice > 0.);
        }
        player.settle();
        player.frame(&[], false, Vec2::ZERO);
        let replay = player.app.world().resource::<Replay>();
        assert!(replay.active().is_none() && replay.notice == 0.);
        player.key(KeyCode::KeyR);
        let world = player.app.world();
        let report = world.resource::<Session>().last_report().unwrap().clone();
        assert_eq!(world.resource::<Session>().generation(), 0);
        assert_eq!(world.resource::<Session>().phase(), SessionPhase::Ready);
        assert_eq!(player.ball("cue"), Point::default());
        assert!(world.resource::<SimState>().returns.is_empty());
        let (clip, view) = world.resource::<Replay>().active().unwrap();
        assert_eq!(clip.pots.len(), 1);
        assert_eq!(view.time, 0.);
        let pot = clip.pots[0];
        let start = clip.pose("cue", 0.).unwrap();
        assert_eq!(start.position.z, initial.z);
        let in_net = clip.pose("cue", pot.time + 0.14).unwrap();
        assert!(in_net.position.y < -0.03 && in_net.position.y > pot.path.neck.y);
        assert_ne!(
            in_net.rotation,
            clip.pose("cue", pot.time + 0.08).unwrap().rotation
        );
        let parked = clip.pose("cue", clip.duration()).unwrap();
        assert!(parked.position.y < -0.24);
        assert!(
            parked
                .position
                .distance(pot.path.rail(pot.path.rail_length()).0)
                < 0.00001
        );

        player.key(KeyCode::KeyF);
        player.key(KeyCode::Space);
        let state = player
            .app
            .world()
            .resource::<Replay>()
            .player
            .as_ref()
            .unwrap();
        let before = state.observer.camera.pose();
        let at = state.time;
        assert!(state.paused && state.speed == 0.25);
        let cue = player.app.world().resource::<Settings>().cue();
        let object = player.ball("1");
        player.frame(
            &[
                KeyCode::KeyS,
                KeyCode::KeyD,
                KeyCode::KeyQ,
                KeyCode::F2,
                KeyCode::F3,
                KeyCode::KeyT,
                KeyCode::KeyC,
                KeyCode::KeyM,
            ],
            false,
            Vec2::new(90., -20.),
        );
        let world = player.app.world();
        let state = world.resource::<Replay>().player.as_ref().unwrap();
        assert_eq!(state.time, at);
        let after = *world.get::<Transform>(player.camera).unwrap();
        assert_ne!(before.translation, after.translation);
        assert_ne!(before.rotation, after.rotation);
        assert_eq!(after, state.observer.camera.pose());
        assert!(world.resource::<Settings>().draft.is_none());
        assert_eq!(world.resource::<Settings>().cue(), cue);
        assert!(player.controls().placement.is_none());
        assert_eq!(player.ball("1"), object);
        player.key(KeyCode::ArrowRight);
        assert!(
            player
                .app
                .world()
                .resource::<Replay>()
                .player
                .as_ref()
                .unwrap()
                .time
                > at
        );
        player.key(KeyCode::KeyX);
        let view = player
            .app
            .world()
            .resource::<Replay>()
            .player
            .as_ref()
            .unwrap();
        let bed = player
            .app
            .world()
            .resource::<Session>()
            .setup()
            .table
            .height_m;
        assert!(view.observer.camera.pose().translation.y < bed && !view.paused);
        player.key(KeyCode::KeyR);
        assert!(player.app.world().resource::<Replay>().active().is_none());
        assert_eq!(player.controls().yaw, std::f32::consts::FRAC_PI_2);
        assert_eq!(
            player.app.world().resource::<Session>().last_report(),
            Some(&report)
        );
        assert_eq!(player.ball("cue"), Point::default());

        // Moving balls after the shot cannot change or invalidate the clip.
        player.key(KeyCode::F3);
        let shuffled = player.ball("1");
        player.overview();
        player.key(KeyCode::KeyR);
        let world = player.app.world();
        let (clip, _) = world.resource::<Replay>().active().unwrap();
        assert_eq!(clip.pose("cue", pot.time + 0.14), Some(in_net));
        assert_eq!(
            world.get::<CursorOptions>(player.window).unwrap().grab_mode,
            CursorGrabMode::Locked
        );
        player.key(KeyCode::Escape);
        assert!(player.controls().engaged && player.controls().overview);
        assert_eq!(player.ball("1"), shuffled);
        assert_eq!(
            player
                .app
                .world()
                .get::<CursorOptions>(player.window)
                .unwrap()
                .grab_mode,
            CursorGrabMode::None
        );
        player.key(KeyCode::KeyT);
        assert_eq!(
            player.app.world().resource::<Session>().phase(),
            SessionPhase::InMotion
        );
    }

    #[test]
    fn pocket_tray_restores_the_selected_ball_without_resetting_the_others() {
        let mut player = Player::new();
        player.overview();
        let other = player.ball("12");
        let world = player.app.world_mut();
        world
            .resource_mut::<SimState>()
            .balls
            .get_mut("9")
            .unwrap()
            .pocketed = true;
        world.spawn((
            crate::hud::PocketBall("9".into()),
            bevy::ui::RelativeCursorPosition {
                cursor_over: true,
                normalized: Some(Vec2::ZERO),
            },
        ));
        let tray = Point::new(0., -0.79);
        player.point_at(tray, true);
        player.point_at(other, true);
        assert!(
            player
                .controls()
                .placement
                .as_ref()
                .unwrap()
                .blocked
                .is_some()
        );
        player.point_at(other, false);
        assert!(player.app.world().resource::<SimState>().balls["9"].pocketed);
        player.point_at(tray, true);
        let target = Point::new(-0.80, 0.12);
        player.point_at(target, true);
        assert!((player.controls().preview("9").unwrap() - target).length() < 1e-5);
        player.point_at(target, false);
        assert!(!player.app.world().resource::<SimState>().balls["9"].pocketed);
        assert!((player.ball("9") - target).length() < 1e-5);
        assert_eq!(player.ball("12"), other);
        assert_eq!(player.controls().zoom, DEFAULT_ZOOM);
    }

    #[test]
    fn aiming_preserves_travel_across_frame_rates_and_locks_pitch_in_fine_mode() {
        for fine in [false, true] {
            for fps in [30, 60, 144, 240] {
                let mut filter = AimFilter::default();
                let dt = 1.0 / fps as f32;
                let mut travel = Vec2::ZERO;
                for i in 0..fps {
                    let dx = if i < fps / 2 { 800.0 * dt } else { 0.0 };
                    travel += filter.advance(Vec2::splat(dx), dt, Aim::default(), fine);
                }
                let expected = if fine {
                    Vec2::new(0.0544, 0.0)
                } else {
                    Vec2::new(0.34, 0.28)
                };
                assert!((travel - expected).length() < 1e-5, "{fps} {travel:?}");
                assert!(filter.pending.length() < 1e-7);
            }
        }
    }

    #[test]
    fn contact_requires_a_backswing_and_is_emitted_once() {
        let mut stroke = Stroke::default();
        let mut push = |dy| {
            stroke.advance(dy, 0.01, CueKind::Chinese, 1.0).map(|hit| {
                hit.launch(
                    CueKind::Chinese,
                    CueKind::Chinese.default_profile(),
                    reference_aim(),
                    6.5,
                )
                .speed_mps
            })
        };
        assert_eq!(push(-15.0), None);
        assert_eq!(push(32.0), None);
        assert_eq!(push(-16.0), None);
        let speed = push(-24.0).unwrap();
        assert!((speed - 2.703379).abs() < 1e-5);
        assert_eq!(push(-8.0), None);
    }

    #[test]
    fn a_missed_mouse_packet_or_a_final_flick_cannot_replace_the_whole_stroke() {
        let contact = |motion: &[f32]| {
            let mut stroke = Stroke::default();
            stroke.advance(40., 0.009, CueKind::Chinese, 1.);
            motion
                .iter()
                .find_map(|&y| stroke.advance(y, 0.009, CueKind::Chinese, 1.))
                .unwrap()
                .launch(
                    CueKind::Chinese,
                    CueKind::Chinese.default_profile(),
                    reference_aim(),
                    6.5,
                )
                .speed_mps
        };
        let even = contact(&[-10., -10., -10., -10., -10.]);
        // Same movement over 36 ms, with one empty packet before the last.
        let late = contact(&[-10., -10., 0., -20., -10.]);
        assert!((even - late).abs() < 1e-4);
        let noise = contact(&[-14., -14., 1., -13., -10.]);
        assert!((even - noise).abs() < 1e-4);
        let flick = contact(&[-10., -10., -10., -9., -90.]);
        assert!((even - flick).abs() < 0.01);
    }

    #[test]
    fn snooker_loading_saturates_before_long_break_draws_and_limits_still_work() {
        let strike = |cue: CueKind, pull: f32, hand_speed: f32, fps: f32, cloth_limit: f32| {
            let limit = CueSpeeds::default().limit(cue, cloth_limit);
            let dt = 1. / fps;
            let mut stroke = if cue == CueKind::Snooker {
                Stroke::manual(reference_aim(), 0.004)
            } else {
                Stroke::default()
            };
            assert!(stroke.advance(pull, dt, cue, 1.).is_none());
            let distance = stroke.withdrawal();
            let speed = (0..500)
                .find_map(|_| stroke.advance(-hand_speed * dt, dt, cue, 1.))
                .unwrap()
                .launch(cue, cue.default_profile(), reference_aim(), limit)
                .speed_mps;
            (distance, speed)
        };
        for fps in [30., 60., 144., 240.] {
            for cue in [CueKind::Chinese, CueKind::Break] {
                let (_, short) = strike(cue, 40., 200., fps, 12.);
                let (_, long) = strike(cue, 400., 200., fps, 12.);
                assert!((short - long).abs() < 0.0001);
            }
            for cue in [CueKind::Chinese, CueKind::Snooker, CueKind::American] {
                // The 40-count push lasts only 50 ms, so its filtered rate
                // is 795.37 ct/s. Longer test gestures use the full window.
                let [light, natural, firm] = if cue == CueKind::Snooker {
                    [0.905354, 1.2062222, 4.59]
                } else {
                    [0.905068, 1.2, 4.5]
                };
                let (_, soft) = strike(cue, 40., 800., fps, 12.);
                assert!((soft - light).abs() < 1e-5, "{cue:?} {fps} fps: {soft}");
                assert!((strike(cue, 120., 1000., fps, 12.).1 - natural).abs() < 1e-5);
                assert!((strike(cue, 120., 2000., fps, 12.).1 - firm).abs() < 1e-5);
                let (draw, hard) = strike(cue, 400., 2000., fps, 12.);
                assert_eq!(draw, 0.45);
                assert!((hard - firm).abs() < 1e-5);
                assert_eq!(strike(cue, 400., 4000., fps, 12.).1, 6.5);
            }
            let (draw, hard) = strike(CueKind::Break, 400., 2000., fps, 12.);
            assert_eq!(draw, 0.55);
            assert!((hard - 11.18325).abs() < 1e-5);
            assert_eq!(strike(CueKind::Break, 400., 4000., fps, 12.).1, 12.);
            assert_eq!(strike(CueKind::Break, 400., 4000., fps, 3.5).1, 3.5);
        }
    }

    #[test]
    fn strict_power_caps_before_tip_loss_and_replay_keeps_the_original_shot() {
        use KeyCode::*;
        let mut p = Player::position_play();
        p.load_profile("(cue: American, cue_speeds_mps: {American: 5.}, aim: (natural_cps: 1000., stroke_power_mode: Strict))");
        p.frame(&[KeyE], false, Vec2::new(96., -64.));
        p.frame(&[], false, Vec2::ZERO);
        let tip = p.controls().tip();
        assert!(tip.side > 0. && tip.height > 0.);
        let start = p.ball("cue");
        p.frame(&[KeyS], false, Vec2::Y * 300.);
        p.frame(&[], false, Vec2::ZERO);
        assert!(p.controls().last_shot.is_none());
        assert_eq!(p.controls().tip(), tip);

        // 60 counts = 9 cm, so the centre shot is capped at 20% of 5 m/s.
        let strike = |p: &mut Player| {
            p.frame(&[KeyS], false, Vec2::Y * 60.);
            p.held_motion(Vec2::NEG_Y * 90.);
            p.frame(&[], false, Vec2::ZERO);
        };
        strike(&mut p);
        let impact = p.clip().impact;
        let mass = p
            .app
            .world()
            .resource::<Session>()
            .setup()
            .table
            .ball_mass_kg;
        let factor = tip.speed_factor_for_cue(mass, CueKind::American.mass_kg());
        assert_eq!(impact.shot.tip, tip);
        assert!((impact.shot.speed_mps - factor).abs() < 1e-6);
        assert!((impact.impulse_ns - factor * mass).abs() < 1e-6);
        assert!(p.clip().delivery().is_some());
        p.settle();

        // A replay uses the recorded speed. An F1 retry uses the new mode.
        p.load_profile(
            "(cue: American, cue_speeds_mps: {American: 5.}, aim: (natural_cps: 1000.))",
        );
        p.key(KeyR);
        let (clip, _) = p.app.world().resource::<Replay>().active().unwrap();
        assert_eq!(clip.impact, impact);
        p.key(Escape);
        p.key(F1);
        assert_eq!(p.ball("cue"), start);
        assert_eq!(p.controls().tip(), tip);
        strike(&mut p);
        assert!(p.clip().impact.shot.speed_mps > impact.shot.speed_mps);
        assert_eq!(p.clip().impact.shot.direction, impact.shot.direction);
        assert_eq!(
            p.clip().impact.shot.elevation_rad,
            impact.shot.elevation_rad
        );
    }

    #[test]
    fn strict_power_does_not_limit_dry_run_calibration_or_fixed_speed_shots() {
        use KeyCode::*;
        let mut p = Player::position_play();
        p.load_profile("(cue: American, aim: (natural_cps: 1000., stroke_scale: 0.25, stroke_power_mode: Strict))");
        p.key(F2);
        p.key(KeyK);
        for speed in [1200., 900., 1800.] {
            p.push(speed);
            p.frame(&[], false, Vec2::ZERO);
        }
        let settings = p.app.world().resource::<Settings>();
        assert!(settings.calibration.is_none());
        assert!((settings.draft.as_ref().unwrap().aim.natural_cps - 1200.).abs() < 0.001);
        assert!(p.app.world().resource::<Replay>().clip.is_none());
        p.key(Escape);
        for (keys, expected) in [(&[KeyT][..], 2.), (&[ShiftLeft, KeyT], 4.5)] {
            p.reset_layout();
            p.frame(keys, false, Vec2::ZERO);
            assert_eq!(p.clip().impact.shot.speed_mps, expected);
            assert!(p.clip().delivery().is_none());
        }
    }

    #[test]
    fn manual_and_test_shots_use_the_active_cues_saved_speed_limit() {
        use KeyCode::*;
        let mut player = Player::new();
        let path = std::env::temp_dir().join(format!("pool-cue-speeds-{}.ron", std::process::id()));
        let profile = path.with_extension("player.ron");
        std::fs::write(&profile, "(cue_speeds_mps: {Snooker: 8.0, Break: 1.5})").unwrap();
        player.app.insert_resource(Settings::load(&path));
        std::fs::remove_file(profile).unwrap();

        player.frame(&[KeyS], false, Vec2::Y * 400.);
        player.held_motion(Vec2::NEG_Y * 400.);
        assert_eq!(player.controls().last_shot.unwrap().speed_mps, 8.);

        for keys in [&[KeyB, KeyT][..], &[KeyB, KeyT, ShiftLeft]] {
            player.reset_layout();
            player.frame(keys, false, Vec2::ZERO);
            assert_eq!(player.controls().last_shot.unwrap().speed_mps, 1.5);
        }
    }

    #[test]
    fn b_drag_uses_a_locked_lens_and_commits_once_without_borrowing_the_break_cue() {
        use KeyCode::*;
        let mut p = Player::new();
        let eye = *p.app.world().get::<Transform>(p.camera).unwrap();
        let aim = (
            p.controls().yaw,
            p.controls().elevation,
            p.controls().distance,
        );
        let original = p.controls().cue_angle();
        let cue = |p: &Player| p.app.world().resource::<Settings>().cue();
        p.frame(&[KeyB], false, Vec2::new(250., -100.));
        let target = original + 20_f32.to_radians();
        assert!(p.controls().adjusting_angle());
        assert!((p.controls().cue_angle() - target).abs() < 1e-6);
        assert!((p.cue_pose().unwrap().rotation.mul_vec3(Vec3::Y).y + target.sin()).abs() < 1e-6);
        p.frame(&[KeyB, KeyE, KeyS, KeyT], false, Vec2::ZERO);
        assert!(
            !p.controls().adjusting_tip()
                && p.controls().withdrawal().is_none()
                && p.controls().last_shot.is_none()
        );
        p.frame(&[], false, Vec2::splat(900.));
        assert!(!p.controls().adjusting_angle() && p.controls().cue_angle() == target);
        assert_eq!(cue(&p), CueKind::Snooker);
        assert_eq!(
            aim,
            (
                p.controls().yaw,
                p.controls().elevation,
                p.controls().distance
            )
        );
        assert_eq!(eye, *p.app.world().get::<Transform>(p.camera).unwrap());
        p.frame(&[KeyB, ShiftLeft], false, Vec2::Y * 30.);
        let scale = p.app.world().resource::<Settings>().aim().fine_scale;
        assert!((p.controls().cue_angle() - (target - 6_f32.to_radians() * scale)).abs() < 1e-6);
        p.key(Escape);
        assert!(p.controls().engaged && p.controls().cue_angle() == target);
        p.frame(&[KeyB], false, -Vec2::Y * 900.);
        assert_eq!(p.controls().cue_angle(), MAX_ELEVATION_RAD);
        p.key(KeyO);
        p.key(KeyO);
        assert_eq!(p.controls().cue_angle(), target);
        p.frame(&[KeyB], false, Vec2::Y * 900.);
        assert_eq!(p.controls().cue_angle(), original);
        p.key(Escape);
        p.app
            .world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        p.key(KeyB);
        p.app
            .world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Right);
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.controls().cue_angle(), original);
        assert_eq!(cue(&p), CueKind::Snooker);
    }

    #[test]
    fn holding_b_is_not_a_tap_and_interruptions_discard_only_the_preview() {
        use KeyCode::*;
        let mut p = Player::new();
        let cue = |p: &Player| p.app.world().resource::<Settings>().cue();
        p.key(KeyB);
        for _ in 0..14 {
            p.held_motion(Vec2::ZERO);
        }
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(cue(&p), CueKind::Snooker);
        p.frame(&[KeyB], false, Vec2::new(2., -2.));
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(cue(&p), CueKind::Break);
        p.frame(&[KeyB], false, -Vec2::Y * 75.);
        p.frame(&[], false, Vec2::ZERO);
        let stored = p.controls().cue_angle();
        assert!(stored > DEFAULT_ELEVATION_RAD);
        assert_eq!(cue(&p), CueKind::Break);
        p.frame(&[KeyB], false, Vec2::Y * 40.);
        p.key(F2);
        assert!(!p.controls().adjusting_angle() && p.controls().cue_angle() == stored);
        p.key(Escape);
        p.frame(&[KeyB], false, Vec2::Y * 40.);
        p.app
            .world_mut()
            .get_mut::<Window>(p.window)
            .unwrap()
            .focused = false;
        p.frame(&[], false, Vec2::ZERO);
        assert!(!p.controls().engaged && p.controls().cue_angle() == stored);
        assert_eq!(cue(&p), CueKind::Break);
    }

    #[test]
    fn jump_cue_manual_and_test_shots_consume_the_angle_only_after_contact() {
        use KeyCode::*;
        for manual in [false, true] {
            let mut p = Player::position_play();
            p.equip(CueKind::Jump, 9, TipHardness::Hard);
            p.frame(&[KeyE], false, Vec2::new(24., -10.));
            p.frame(&[], false, Vec2::ZERO);
            let tip = p.controls().tip();
            p.frame(&[KeyB], false, Vec2::NEG_Y * 135.);
            p.frame(&[], false, Vec2::ZERO);
            let angle = p.controls().cue_angle();
            p.frame(&[KeyS], false, Vec2::Y * 20.);
            p.frame(&[], false, Vec2::ZERO);
            assert_eq!(p.controls().cue_angle(), angle);
            assert_eq!(p.controls().tip(), tip);
            if manual {
                p.push(2000.);
            } else {
                p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
            }
            let shot = p.controls().last_shot.unwrap();
            assert_eq!(shot.elevation_rad, angle);
            assert_eq!(shot.tip, tip);
            assert_eq!(p.controls().cue_angle(), DEFAULT_ELEVATION_RAD);
            assert_eq!(p.controls().tip(), CueTipOffset::CENTER);
            assert_eq!(p.clip().impact.shot, shot);
            assert_eq!(p.clip().impact.cue, CueKind::Jump);
            assert!(p.clip().launch_speed_mps < shot.speed_mps);
            p.frame(&[], false, Vec2::ZERO);
            p.settle();
            let report = p.app.world().resource::<Session>().last_report().unwrap();
            assert_eq!(p.clip().contacts, report.impacts);
            let clip = p.clip();
            let peak = clip
                .pose("cue", clip.strike_time() + 0.1)
                .unwrap()
                .position
                .y;
            let start = clip.pose("cue", 0.).unwrap().position.y;
            assert!(peak - start > 0.035, "{manual} {peak} {start}");
            assert_eq!(report.launch_speed_mps, clip.launch_speed_mps);
        }
    }

    #[test]
    fn replayed_landings_only_sound_once_on_forward_crossings() {
        use KeyCode::*;
        let mut p = Player::position_play();
        p.frame(&[KeyB], false, Vec2::NEG_Y * 130.);
        p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
        p.settle();
        let hit = p
            .clip()
            .contacts
            .iter()
            .find(|e| e.kind == billiards_sim::ImpactKind::Bed)
            .unwrap();
        let at = p.clip().strike_time() + hit.time_secs();
        let sounds = |p: &mut Player| {
            p.app
                .world_mut()
                .resource_mut::<Messages<TableImpact>>()
                .drain()
                .filter(|e| e.0.kind == billiards_sim::ImpactKind::Bed)
                .count()
        };
        assert!(sounds(&mut p) > 0);
        p.key(KeyR);
        let before = |p: &mut Player| {
            let mut replay = p.app.world_mut().resource_mut::<Replay>();
            let player = replay.player.as_mut().unwrap();
            player.time = at - 0.001;
            player.paused = false;
        };
        before(&mut p);
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(sounds(&mut p), 1);
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(sounds(&mut p), 0);
        for key in [ArrowRight, ArrowLeft, Home, Space] {
            before(&mut p);
            p.key(key);
            assert_eq!(sounds(&mut p), 0);
        }
    }

    #[test]
    fn b_borrows_the_break_cue_for_one_successful_stroke_and_replays_it() {
        use KeyCode::*;
        let mut player = Player::new();
        let cue = |p: &Player| p.app.world().resource::<Settings>().cue();
        player.key(KeyB);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Break);
        player.key(KeyB);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Snooker);
        player.key(KeyB);
        player.frame(&[], false, Vec2::ZERO);
        player.frame(&[KeyS], false, Vec2::Y * 400.);
        assert_eq!(player.controls().withdrawal(), Some(0.55));
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Break);
        player.frame(&[KeyS], false, Vec2::Y * 400.);
        for _ in 0..4 {
            player.held_motion(Vec2::NEG_Y * 80.);
        }
        assert_eq!(player.controls().last_shot.unwrap().speed_mps, 12.);
        assert_eq!(cue(&player), CueKind::Snooker);
        let world = player.app.world_mut();
        for _ in 0..6000 {
            if world.resource::<Session>().phase() == SessionPhase::Ready {
                break;
            }
            world.run_schedule(FixedUpdate);
        }
        player.held_motion(Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Snooker);
        assert!(player.controls().holding_cue());
        let clip = player.clip();
        assert_eq!(clip.impact.cue, CueKind::Break);
        assert_eq!(clip.impact.shot.speed_mps, 12.);
        let push_time = 0.55 / (80. * 0.0018 / 0.020);
        assert!((clip.cue_gap(clip.strike_time() - push_time) - 0.559).abs() < 1e-5);
        player.frame(&[KeyT, ShiftLeft], false, Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Snooker);
        assert_eq!(player.clip().impact.cue, CueKind::Snooker);
        assert_eq!(player.controls().last_shot.unwrap().speed_mps, 4.5);
        player.reset_layout();
        player.frame(&[KeyB, KeyT, ShiftLeft], false, Vec2::ZERO);
        assert_eq!(player.controls().last_shot.unwrap().speed_mps, 11.);
    }

    #[test]
    fn every_break_selection_switches_to_the_players_snooker_cue_at_contact() {
        use KeyCode::*;
        let path = std::env::temp_dir().join(format!("pool-one-break-{}.ron", std::process::id()));
        let file = path.with_extension("player.ron");
        for (initial, keys) in [
            (CueKind::Jump, &[KeyB][..]),
            (CueKind::American, &[KeyC]),
            (CueKind::American, &[F2, KeyC, F2]),
            (CueKind::Break, &[]),
        ] {
            let mut p = Player::position_play();
            std::fs::write(&file, format!(
                "(cue: {initial:?}, cue_speeds_mps: {{Break: 1.5, Snooker: 1.25}}, cue_profiles: {{Snooker: (hardness: 5, tip: Soft)}})"
            )).unwrap();
            p.app.insert_resource(Settings::load(&path));
            for &key in keys {
                p.key(key);
            }
            p.frame(&[], false, Vec2::ZERO);
            assert_eq!(p.app.world().resource::<Settings>().cue(), CueKind::Break);
            p.frame(&[ShiftLeft, KeyT], false, Vec2::ZERO);
            assert_eq!(p.clip().impact.cue, CueKind::Break);
            assert_eq!(p.clip().impact.shot.speed_mps, 1.5);
            assert_eq!(p.app.world().resource::<Settings>().cue(), CueKind::Snooker);
            assert_eq!(Settings::load(&path).cue(), CueKind::Snooker);
            p.settle();
            p.key(KeyT);
            let next = p.clip().impact;
            assert_eq!(next.cue, CueKind::Snooker);
            assert_eq!(next.profile, CueProfile::new(5, TipHardness::Soft));
            assert_eq!(next.shot.speed_mps, 1.25);
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_break_cancelled_before_the_first_physics_tick_is_still_available() {
        use bevy::time::TimeUpdateStrategy::ManualDuration;
        use std::time::Duration;
        let mut p = Player::new();
        p.app.insert_resource(ManualDuration(Duration::ZERO));
        p.frame(&[KeyCode::KeyB, KeyCode::KeyT], false, Vec2::ZERO);
        assert!(p.app.world().resource::<Replay>().clip.is_none());
        p.reset_layout();
        p.app
            .insert_resource(ManualDuration(Duration::from_millis(20)));
        p.frame(&[], false, Vec2::ZERO);
        assert_eq!(p.app.world().resource::<Settings>().cue(), CueKind::Break);
        p.frame(&[KeyCode::KeyB, KeyCode::KeyT], false, Vec2::ZERO);
        assert_eq!(p.clip().impact.cue, CueKind::Break);
        assert_eq!(p.app.world().resource::<Settings>().cue(), CueKind::Snooker);
    }

    #[test]
    fn equal_forward_speed_has_the_same_power_at_different_frame_rates() {
        let strike = |dt: f32| {
            let mut stroke = Stroke::default();
            stroke.advance(36.0, dt, CueKind::Chinese, 1.0);
            (0..20)
                .find_map(|_| stroke.advance(-900.0 * dt, dt, CueKind::Chinese, 1.0))
                .unwrap()
                .launch(
                    CueKind::Chinese,
                    CueKind::Chinese.default_profile(),
                    reference_aim(),
                    6.5,
                )
                .speed_mps
        };
        assert!((strike(1.0 / 144.0) - strike(1.0 / 45.0)).abs() < 0.0001);
    }
}

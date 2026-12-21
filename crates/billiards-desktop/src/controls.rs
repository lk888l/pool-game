mod placement;
mod stroke;

pub use placement::{Placement, TableInput};
pub(crate) use stroke::ADDRESS_GAP_M;
use stroke::{Stroke, StrokeEvents};

use crate::replay::{FreeCamera, Replay, TEST_CUE_SECONDS};
use crate::settings::{Aim, QuickBreak, Settings};
use bevy::{
    app::{RunFixedMainLoop, RunFixedMainLoopSystems},
    ecs::system::SystemParam,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseMotion, MouseScrollUnit},
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow, WindowEvent},
};
use billiards_domain::{CueTipOffset, Point, ShotCommand};
use billiards_game::{Session, SessionPhase};
use billiards_sim::SimState;

// At 1x the eye is about 1.08 m behind the cue ball and 0.25 m above the cloth.
const DEFAULT_ELEVATION: f32 = 11.7_f32.to_radians();
const DEFAULT_DISTANCE: f32 = 1.10;

pub struct ControlsPlugin;

impl Plugin for ControlsPlugin {
    fn build(&self, app: &mut App) {
        // Consume the frame's input once, after UI focus and before the first
        // available physics tick. This also works on frames with no fixed step.
        app.init_resource::<Controls>()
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
                return_break_cue.in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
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

/// The shot owns the cue and camera origin until release, even if a soft
/// shot has already settled or the cue ball has been re-spotted.
#[derive(Clone, Copy)]
pub struct FollowThrough {
    pub anchor: Vec3,
    start: f64,
    manual: bool,
}

impl FollowThrough {
    pub fn elapsed(self, now: f64) -> f64 {
        (now - self.start).max(0.)
    }
}

#[derive(Resource)]
pub struct Controls {
    pub yaw: f32,
    pub elevation: f32,
    pub distance: f32,
    pub zoom: f32,
    pub zooming: bool,
    pub placement: Option<Placement>,
    pub overview: bool,
    pub observer: Option<FreeCamera>,
    pub engaged: bool,
    pub help: bool,
    pub fine: bool,
    filter: AimFilter,
    pub last_shot: Option<ShotCommand>,
    pub finish: Option<FollowThrough>,
    tip: CueTipOffset,
    tip_edit: Option<TipEdit>,
    generation: Option<u64>,
    stroke: Option<Stroke>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            elevation: DEFAULT_ELEVATION,
            distance: DEFAULT_DISTANCE,
            zoom: 1.0,
            zooming: false,
            placement: None,
            overview: false,
            observer: None,
            engaged: true,
            help: false,
            fine: false,
            filter: AimFilter::default(),
            last_shot: None,
            finish: None,
            tip: CueTipOffset::CENTER,
            tip_edit: None,
            generation: None,
            stroke: None,
        }
    }
}

impl Controls {
    pub fn direction(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin())
    }

    pub fn overhead(&self) -> bool {
        self.overview && self.observer.is_none()
    }

    pub fn withdrawal(&self) -> Option<f32> {
        self.stroke.as_ref().map(Stroke::withdrawal)
    }

    pub fn cue_gap(&self) -> f32 {
        self.stroke.as_ref().map_or(ADDRESS_GAP_M, Stroke::gap)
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
        self.finish.is_some_and(|finish| finish.manual)
    }

    fn release_cue(&mut self, replay: &mut Replay, now: f64) {
        if let Some(finish) = self.finish.take()
            && finish.manual
        {
            replay.release_hand(finish.elapsed(now));
        }
    }

    pub fn tip(&self) -> CueTipOffset {
        self.tip_edit.as_ref().map_or(self.tip, TipEdit::preview)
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
        self.zooming = false;
        self.fine = false;
        self.filter = AimFilter::default();
    }

    fn align(&mut self, session: &Session) {
        let aim = session.setup().practice.aim;
        self.yaw = aim.z.atan2(aim.x);
        self.elevation = DEFAULT_ELEVATION;
        self.distance = DEFAULT_DISTANCE;
        self.stop_aiming();
        self.placement = None;
        self.last_shot = None;
        self.finish = None;
        self.tip = CueTipOffset::CENTER;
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

#[derive(SystemParam)]
struct InputTime<'w> {
    real: Res<'w, Time<Real>>,
    clock: Res<'w, Time<Virtual>>,
    fixed: Res<'w, Time<Fixed>>,
}

fn return_break_cue(
    session: Res<Session>,
    controls: Res<Controls>,
    mut settings: ResMut<Settings>,
) {
    if settings.quick_break == QuickBreak::InPlay
        && session.phase() != SessionPhase::InMotion
        && !controls.holding_cue()
    {
        settings.quick_break = QuickBreak::Off;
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
    mut controls: ResMut<Controls>,
    mut settings: ResMut<Settings>,
    (mut session, mut replay): (ResMut<Session>, ResMut<Replay>),
) {
    let (window, mut cursor) = window.into_inner();
    let stroke_frame = events.read(controls.stroke.is_some(), &input.keys, input.motion.delta.y);
    let now = clock.elapsed_secs_f64();
    let replay = &mut *replay;
    replay.sync(session.generation());
    let dt = time.delta_secs().min(0.25);
    replay.notice = (replay.notice - dt).max(0.);
    let configuring = settings.draft.is_some() || settings.consumed;
    let left_click = input.buttons.just_pressed(MouseButton::Left);
    let escape = input.keys.just_pressed(KeyCode::Escape);
    let recapture = left_click && !controls.engaged;
    let cancel_tip = escape && controls.adjusting_tip();
    let was_replaying = replay.player.is_some();
    let was_observing = controls.observer.is_some();
    if !window.focused
        || (!was_replaying
            && !was_observing
            && !configuring
            && escape
            && controls.placement.is_none()
            && !cancel_tip)
    {
        controls.engaged = false;
    } else if !configuring && left_click {
        controls.engaged = true;
    }
    let request = input.keys.just_pressed(KeyCode::KeyR);
    let queued = replay.queued && session.phase() != SessionPhase::InMotion;
    if controls.engaged && !configuring && !recapture {
        if was_replaying && (request || escape) {
            replay.player = None;
        } else if !was_replaying && (request || queued) {
            replay.request(&session);
        }
    }
    let replaying = replay.player.is_some();
    let toggle_view = !was_replaying
        && !replaying
        && !was_observing
        && controls.engaged
        && !configuring
        && input.keys.just_pressed(KeyCode::KeyO);
    if toggle_view {
        controls.overview = !controls.overview;
    }
    let new_setup = controls.generation != Some(session.generation());
    if new_setup {
        settings.apply_to(&mut session);
        controls.align(&session);
    }
    let released = controls.holding_cue() && stroke_frame.released;
    if let Some(finish) = controls.finish
        && (released
            || !controls.engaged
            || configuring
            || replaying
            || (!finish.manual
                && (finish.elapsed(now) >= TEST_CUE_SECONDS
                    || session.phase() != SessionPhase::InMotion)))
    {
        controls.release_cue(replay, now);
    }
    let observe = controls.engaged
        && !configuring
        && !recapture
        && !escape
        && !was_replaying
        && !replaying
        && !toggle_view
        && !new_setup
        && input.keys.pressed(KeyCode::KeyV);
    if !observe {
        controls.observer = None;
    } else if !was_observing && input.keys.just_pressed(KeyCode::KeyV) {
        controls.observer = Some(FreeCamera::table(&session.setup().table));
    }
    let grab =
        if controls.engaged && (!controls.overhead() || replaying) && settings.draft.is_none() {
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
    let lines = match input.wheel.unit {
        MouseScrollUnit::Line => input.wheel.delta.y,
        MouseScrollUnit::Pixel => input.wheel.delta.y / 100.0,
    };
    if was_replaying || replaying {
        controls.stop_aiming();
        controls.placement = None;
        controls.help = replaying && controls.engaged && input.keys.pressed(KeyCode::KeyH);
        if let (Some(player), Some(clip)) = (&mut replay.player, &replay.clip) {
            if !window.focused {
                player.paused = true;
            } else if was_replaying && controls.engaged && !recapture && !grab_changed {
                player.controls(
                    clip,
                    &session.setup().table,
                    &input.keys,
                    input.motion.delta,
                    lines,
                    dt,
                );
            }
        }
        return;
    }
    // The click that recaptures the mouse after Esc or focus loss only resumes input.
    if !controls.engaged || configuring || recapture || toggle_view || cancel_tip {
        controls.stop_aiming();
        controls.placement = None;
        controls.help = false;
        return;
    }
    controls.help = input.keys.pressed(KeyCode::KeyH);
    // The free camera owns the whole gesture, including the release frame.
    // S and E are flight controls here, never a stroke or a tip edit.
    if was_observing || input.keys.pressed(KeyCode::KeyV) {
        controls.stop_aiming();
        controls.placement = None;
        if let Some(camera) = &mut controls.observer {
            let motion = if grab_changed {
                Vec2::ZERO
            } else {
                input.motion.delta
            };
            camera.fly(&input.keys, motion, lines, dt);
        }
        return;
    }
    let test_stroke = input.keys.just_pressed(KeyCode::KeyT);
    if session.phase() != SessionPhase::Ready {
        if input.keys.just_pressed(KeyCode::Space) {
            session.skip_spin(&mut table.sim);
        }
        controls.stop_aiming();
        controls.placement = None;
        return;
    }
    if controls.holding_cue() {
        return;
    }
    // A short shot can settle while S is still held. Return the borrowed cue
    // before handling e.g. Shift+T on the same frame as the later release.
    if released && settings.quick_break == QuickBreak::InPlay {
        settings.quick_break = QuickBreak::Off;
    }
    if controls.stroke.is_none() {
        if input.keys.just_pressed(KeyCode::KeyC) {
            settings.cycle_cue();
        } else if input.keys.just_pressed(KeyCode::KeyB) {
            settings.toggle_break();
        }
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
        && let Some(rack) = table.requested_rack(&input)
        && session.rerack(rack)
    {
        controls.align(&session);
        replay.on_rerack(session.generation());
        return;
    }
    if controls.placement.is_some()
        || input.keys.pressed(KeyCode::KeyM)
        || (controls.overview && left_click)
    {
        controls.stop_aiming();
        table.edit(&mut controls, &session, &input, window.cursor_position());
        return;
    }
    if controls.overview && !test_stroke {
        controls.stop_aiming();
        return;
    }
    let mut ignore_motion = new_setup || grab_changed || released;
    let mut delta = if ignore_motion {
        Vec2::ZERO
    } else {
        input.motion.delta
    };
    let aim = settings.aim();
    let shift = input
        .keys
        .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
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
    if !controls.overview && controls.stroke.is_none() && input.keys.just_pressed(KeyCode::KeyS) {
        controls.stroke = Some(Stroke::default());
    }
    let stroking = input.keys.pressed(KeyCode::KeyS) || controls.stroke.is_some();
    let fine = shift || input.buttons.pressed(MouseButton::Right);
    // Only start a drag in cue view. Recapture, placing a ball and stroking
    // cannot turn into a zoom even if the left button is still held.
    if !controls.overview && !stroking && (left_click || controls.zooming) {
        controls.stop_aiming();
        controls.zooming = input.buttons.pressed(MouseButton::Left);
        if controls.zooming {
            controls.zoom = (controls.zoom * (-delta.y / 320.0).exp2()).clamp(0.5, 2.0);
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
    let tip = controls.tip;
    let speed = if let Some(stroke) = &mut controls.stroke {
        // Bevy reports ordered deltas without per-packet timestamps. Share the
        // real frame duration between them, stopping at the first contact.
        let step = time.delta_secs() / stroke_frame.count as f32;
        let hit = if ignore_motion {
            stroke.advance(0., time.delta_secs(), cue, speed_limit)
        } else {
            stroke_frame
                .packets
                .iter()
                .find_map(|dy| stroke.advance(dy * aim.stroke_scale, step, cue, speed_limit))
        };
        hit.map(|speed| speed * tip.speed_factor(session.setup().table.ball_mass_kg))
    } else if !stroking && test_stroke {
        // Repeatable reference strokes for comparing settings after a reset.
        Some(speed_limit.min(if shift { cue.hard_test_mps() } else { 2.0 }))
    } else if !stroking {
        let angles = controls.filter.advance(delta, time.delta_secs(), aim, fine);
        controls.yaw += angles.x;
        if controls.yaw.abs() > std::f32::consts::TAU {
            controls.yaw %= std::f32::consts::TAU;
        }
        controls.elevation = (controls.elevation + angles.y).clamp(0.12, 1.12);
        // Leave room for the whole cue ball above the bottom HUD at 2x.
        controls.distance = (controls.distance - lines * 0.065).clamp(0.70, 2.60);
        None
    } else {
        None
    };
    if let Some(speed) = speed {
        let dir = controls.direction();
        let shot = ShotCommand {
            direction: Point { x: dir.x, z: dir.z },
            speed_mps: speed,
            tip,
            squirt_scale: aim.squirt_scale,
        };
        if session.shoot(shot) {
            if settings.quick_break == QuickBreak::Armed {
                settings.quick_break = QuickBreak::InPlay;
            }
            replay.hand = controls.stroke.take().map(|stroke| stroke.trace);
            controls.last_shot = Some(shot);
            // Ball rendering interpolates from the previous fixed snapshot.
            // Tick one's starting pose is displayed one fixed interval later.
            controls.finish = Some(FollowThrough {
                anchor: controls.cue_origin(&session, &table.sim),
                start: (fixed.elapsed() + fixed.timestep()).as_secs_f64(),
                manual: replay.hand.is_some(),
            });
            if controls.holding_cue() && stroke_frame.released {
                controls.release_cue(replay, now);
            }
            controls.tip = CueTipOffset::CENTER;
            info!(
                "Strike practice={} speed_mps={speed:.2} x={:.3} z={:.3} tip=({:.3},{:.3})",
                session.setup().practice.id,
                dir.x,
                dir.z,
                tip.side,
                tip.height
            );
        }
        controls.filter = AimFilter::default();
    }
    if speed.is_some() || stroke_frame.released {
        controls.stroke = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::settings::{CueKind, CueSpeeds};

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
            app.add_plugins((MinimalPlugins, billiards_game::GamePlugin::new(catalog)))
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
                    &std::env::temp_dir()
                        .join(format!("billiards-input-{}.ron", std::process::id())),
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
    fn same_frame_reversal_hits_once_before_physics_and_keeps_the_original_anchor() {
        let mut player = Player::new();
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
        assert!((shot.speed_mps - 3.6).abs() < 1e-5);
        assert!(player.ball("cue").x > start.x);
        assert_eq!(player.clip().anchor.x, start.x);
        let world = player.app.world();
        let tick = world.resource::<SimState>().tick();
        let alpha = world.resource::<Time<Fixed>>().overstep_fraction_f64();
        let t = (tick as f64 - 1. + alpha) / billiards_sim::HZ;
        let fraction = (t / 0.080) as f32;
        let travel = ADDRESS_GAP_M + 0.016 * shot.speed_mps * fraction * (2. - fraction);
        let first = player.cue_pose().unwrap();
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
    fn the_order_of_key_up_and_mouse_motion_decides_a_quick_release() {
        use bevy::input::{
            ButtonState,
            keyboard::{Key, KeyboardInput},
        };
        for hit_first in [true, false] {
            let mut player = Player::new();
            player.frame(&[KeyCode::KeyS], false, Vec2::Y * 16.);
            let motion = MouseMotion {
                delta: -Vec2::Y * 16.,
            };
            let release = WindowEvent::KeyboardInput(KeyboardInput {
                key_code: KeyCode::KeyS,
                logical_key: Key::Character("s".into()),
                state: ButtonState::Released,
                text: None,
                repeat: false,
                window: player.window,
            });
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
                assert!((player.clip().shot.speed_mps - 1.2).abs() < 1e-6);
                assert!(player.clip().cue_release().unwrap() < 0.020);
                assert!(player.cue_pose().is_none());
            } else {
                assert!(player.controls().last_shot.is_none());
                assert!(player.cue_pose().is_some());
            }
        }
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
        assert_eq!(player.clip().shot, player.controls().last_shot.unwrap());
        assert!(player.cue_pose().is_none());
    }

    #[test]
    fn a_soft_shot_holds_past_settling_and_replay_obeys_the_recorded_release() {
        use KeyCode::*;
        let mut player = Player::new();
        let camera = |p: &Player| *p.app.world().get::<Transform>(p.camera).unwrap();
        let before = camera(&player);
        let address = player.cue_pose().unwrap();
        player.frame(&[KeyS], false, Vec2::Y * 12.);
        for _ in 0..3 {
            player.held_motion(-Vec2::Y * 4.);
        }
        let shot = player.controls().last_shot.unwrap();
        assert!((shot.speed_mps - 0.3).abs() < 1e-6);
        for _ in 0..5 {
            player.held_motion(Vec2::ZERO);
        }
        let held = player.cue_pose().unwrap();
        assert!((held.translation.distance(address.translation) - 0.0138).abs() < 1e-6);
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
        for _ in 0..5 {
            player.held_motion(Vec2::ZERO);
        }
        let held = player.cue_pose().unwrap();
        let expected = ADDRESS_GAP_M + (0.016 * shot.speed_mps).min(0.060);
        assert!((held.translation.distance(address.translation) - expected).abs() < 1e-6);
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
        assert!((shot.speed_mps - 3. * 0.6738).abs() < 1e-4);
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
        player.key(KeyCode::Space);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(
            player.app.world().resource::<Session>().phase(),
            SessionPhase::Ready
        );
        assert_eq!(player.ball("cue"), at);
    }

    #[test]
    fn interrupted_tip_edits_revert_to_the_last_confirmed_contact() {
        let mut player = Player::new();
        player.frame(&[KeyCode::KeyE], false, Vec2::Y * 48.);
        player.frame(&[], false, Vec2::ZERO);
        let saved = player.controls().tip();
        for interrupt in [KeyCode::KeyO, KeyCode::KeyM, KeyCode::F3] {
            player.frame(&[KeyCode::KeyE], false, Vec2::X * 80.);
            assert!(player.controls().adjusting_tip());
            player.key(interrupt);
            assert!(!player.controls().adjusting_tip());
            assert_eq!(player.controls().tip(), saved);
            if player.controls().overview {
                player.key(KeyCode::KeyO);
            }
            if player.controls().placement.is_some() {
                player.key(KeyCode::Escape);
            }
        }
        player.frame(&[KeyCode::KeyE], false, Vec2::X * 80.);
        player
            .app
            .world_mut()
            .get_mut::<Window>(player.window)
            .unwrap()
            .focused = false;
        player.frame(&[], false, Vec2::ZERO);
        assert!(!player.controls().engaged);
        assert_eq!(player.controls().tip(), saved);
    }

    #[test]
    fn drag_zoom_preserves_aim_and_ignores_recapture_clicks_and_strokes() {
        let mut player = Player::new();
        player.key(KeyCode::Escape);
        player.frame(&[], true, Vec2::splat(25.0));
        assert!(player.controls().engaged);
        assert_eq!(player.controls().zoom, 1.);
        player.frame(&[], false, Vec2::ZERO);
        player.frame(&[KeyCode::ControlLeft], true, Vec2::ZERO);
        assert_eq!(player.controls().zoom, 1.);
        player.frame(&[], true, Vec2::new(150., -160.));
        let mid = player.controls().zoom;
        assert!((mid - std::f32::consts::SQRT_2).abs() < 1e-5);
        player.frame(&[], true, Vec2::new(0., -400.));
        assert_eq!(player.controls().zoom, 2.);
        player.frame(&[], true, Vec2::new(100., 920.));
        assert_eq!(player.controls().zoom, 0.5);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(player.controls().yaw, 0.);
        assert_eq!(player.controls().elevation, DEFAULT_ELEVATION);
        assert_eq!(player.controls().distance, DEFAULT_DISTANCE);
        player.frame(&[KeyCode::KeyS], true, Vec2::new(0., 32.));
        assert!(player.controls().withdrawal().unwrap() > 0.);
        player.key(KeyCode::KeyO);
        player.frame(&[], true, Vec2::splat(100.));
        player.key(KeyCode::KeyO);
        assert_eq!(player.controls().zoom, 0.5);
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
    fn held_v_can_fly_before_and_after_striking_without_changing_aim_or_tip() {
        use KeyCode::*;
        let mut player = Player::new();
        player.frame(&[], true, Vec2::Y * -70.);
        player.frame(&[], false, Vec2::ZERO);
        player.frame(&[], false, Vec2::new(110., 55.));
        player.frame(&[KeyE], false, Vec2::new(40., -60.));
        player.frame(&[], false, Vec2::ZERO);
        let tip = player.controls().tip();
        let zoom = player.controls().zoom;
        let pose = |p: &Player| *p.app.world().get::<Transform>(p.camera).unwrap();
        let original = pose(&player);
        let ball = player.ball("1");
        player.key(KeyV);
        let wide = pose(&player);
        assert_ne!(wide, original);
        player.frame(
            &[KeyV, KeyS, KeyE, KeyM, KeyT, F3, KeyB],
            true,
            Vec2::new(130., 250.),
        );
        let moved = pose(&player);
        assert_ne!(wide.translation, moved.translation);
        assert_ne!(wide.rotation, moved.rotation);
        assert!(player.controls().placement.is_none() && player.controls().withdrawal().is_none());
        assert!(!player.controls().adjusting_tip() && player.controls().last_shot.is_none());
        assert_eq!(player.ball("1"), ball);
        assert_eq!(
            player.app.world().resource::<Settings>().cue(),
            CueKind::Chinese
        );
        player.frame(&[], false, Vec2::splat(200.));
        assert_eq!(pose(&player), original);
        assert_eq!(player.controls().zoom, zoom);
        assert_eq!(player.controls().tip(), tip);
        assert!(player.controls().observer.is_none());
        player.key(KeyT);
        let shot = player.controls().last_shot.unwrap();
        player.key(KeyV);
        let cue = player.ball("cue");
        player.frame(&[KeyV, KeyW, KeyD], false, Vec2::splat(-60.));
        assert_ne!(player.ball("cue"), cue);
        assert_ne!(pose(&player), wide);
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(pose(&player), original);
        assert_eq!(
            player.app.world().resource::<Session>().active_command(),
            Some(shot)
        );
    }

    #[test]
    fn v_restores_the_overview_cursor_and_cancels_on_focus_loss() {
        use KeyCode::*;
        let mut player = Player::new();
        player.overview();
        let grab = |p: &Player| {
            p.app
                .world()
                .get::<CursorOptions>(p.window)
                .unwrap()
                .grab_mode
        };
        player.key(KeyV);
        assert_eq!(grab(&player), CursorGrabMode::Locked);
        assert!(!player.controls().overhead());
        player.frame(&[], false, Vec2::ZERO);
        assert!(player.controls().overhead());
        assert_eq!(grab(&player), CursorGrabMode::None);
        player.key(KeyO);
        player.key(KeyV);
        player
            .app
            .world_mut()
            .get_mut::<Window>(player.window)
            .unwrap()
            .focused = false;
        player.held_motion(Vec2::splat(50.));
        assert!(!player.controls().engaged && player.controls().observer.is_none());
        assert_eq!(grab(&player), CursorGrabMode::None);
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
        player.key(KeyR);
        let (clip, _) = player.app.world().resource::<Replay>().active().unwrap();
        assert!(clip.pose("15", 0.).is_some());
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
        assert!((forward - pulled * 0.60).abs() < 1e-6);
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
        assert_eq!(clip.shot, shot);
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
        assert!(fresh.pots.is_empty() && fresh.shot != shot);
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
        player.key(KeyCode::KeyT);
        player.key(KeyCode::KeyR);
        assert!(player.app.world().resource::<Replay>().queued);
        player.key(KeyCode::KeyR);
        assert!(!player.app.world().resource::<Replay>().queued);
        player.key(KeyCode::KeyR);
        for _ in 0..250 {
            player.frame(&[], false, Vec2::ZERO);
            if player.app.world().resource::<Replay>().active().is_some() {
                break;
            }
        }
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
        let before = state.camera.pose();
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
            true,
            Vec2::new(90., -20.),
        );
        let world = player.app.world();
        let state = world.resource::<Replay>().player.as_ref().unwrap();
        assert_eq!(state.time, at);
        let after = *world.get::<Transform>(player.camera).unwrap();
        assert_ne!(before.translation, after.translation);
        assert_ne!(before.rotation, after.rotation);
        assert_eq!(after, state.camera.pose());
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
        player.key(KeyCode::KeyV);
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
        assert!(view.camera.pose().translation.y < bed && !view.paused);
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
        assert_eq!(player.controls().zoom, 1.);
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
        let mut push = |dy| stroke.advance(dy, 0.01, CueKind::Chinese, 3.0);
        assert_eq!(push(-15.0), None);
        assert_eq!(push(32.0), None);
        assert_eq!(push(-16.0), None);
        let speed = push(-24.0).unwrap();
        assert!((speed - 2.88).abs() < 1e-5);
        assert_eq!(push(-8.0), None);
    }

    #[test]
    fn a_missed_mouse_packet_or_a_final_flick_cannot_replace_the_whole_stroke() {
        let contact = |motion: &[f32]| {
            let mut stroke = Stroke::default();
            stroke.advance(40., 0.009, CueKind::Chinese, 12.);
            motion
                .iter()
                .find_map(|&y| stroke.advance(y, 0.009, CueKind::Chinese, 12.))
                .unwrap()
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
    fn long_strokes_add_power_but_short_touches_and_table_limits_still_work() {
        let strike = |cue: CueKind, pull: f32, hand_speed: f32, fps: f32, cloth_limit: f32| {
            let limit = CueSpeeds::default().limit(cue, cloth_limit);
            let dt = 1. / fps;
            let mut stroke = Stroke::default();
            assert!(stroke.advance(pull, dt, cue, limit).is_none());
            let distance = stroke.withdrawal();
            let speed = (0..500)
                .find_map(|_| stroke.advance(-hand_speed * dt, dt, cue, limit))
                .unwrap();
            (distance, speed)
        };
        for fps in [30., 60., 144., 240.] {
            for cue in [CueKind::Chinese, CueKind::Break] {
                let (_, short) = strike(cue, 40., 200., fps, 12.);
                let (_, long) = strike(cue, 400., 200., fps, 12.);
                assert!((short - long).abs() < 0.0001);
            }
            for cue in [CueKind::Chinese, CueKind::Snooker, CueKind::American] {
                let (_, soft) = strike(cue, 40., 800., fps, 12.);
                assert!((soft - 1.2).abs() < 1e-5);
                let (draw, hard) = strike(cue, 400., 2000., fps, 12.);
                assert_eq!(draw, 0.45);
                assert!((hard - 4.5).abs() < 1e-5);
                assert_eq!(strike(cue, 400., 4000., fps, 12.).1, 6.5);
            }
            let (draw, hard) = strike(CueKind::Break, 400., 2000., fps, 12.);
            assert_eq!(draw, 0.55);
            assert!((hard - 10.98).abs() < 1e-5);
            assert_eq!(strike(CueKind::Break, 400., 4000., fps, 12.).1, 12.);
            assert_eq!(strike(CueKind::Break, 400., 4000., fps, 3.5).1, 3.5);
        }
    }

    #[test]
    fn manual_and_test_shots_use_the_active_cues_saved_speed_limit() {
        use KeyCode::*;
        let mut player = Player::new();
        let path = std::env::temp_dir().join(format!("pool-cue-speeds-{}.ron", std::process::id()));
        let profile = path.with_extension("player.ron");
        std::fs::write(&profile, "(cue_speeds_mps: {Chinese: 8.0, Break: 1.5})").unwrap();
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
    fn b_borrows_the_break_cue_for_one_successful_stroke_and_replays_it() {
        use KeyCode::*;
        let mut player = Player::new();
        let cue = |p: &Player| p.app.world().resource::<Settings>().cue();
        player.key(KeyB);
        assert_eq!(cue(&player), CueKind::Break);
        player.key(KeyB);
        assert_eq!(cue(&player), CueKind::Chinese);
        player.key(KeyB);
        player.frame(&[KeyS], false, Vec2::Y * 400.);
        assert_eq!(player.controls().withdrawal(), Some(0.55));
        player.frame(&[], false, Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Break);
        player.frame(&[KeyS], false, Vec2::Y * 400.);
        for _ in 0..4 {
            player.held_motion(Vec2::NEG_Y * 80.);
        }
        assert_eq!(player.controls().last_shot.unwrap().speed_mps, 12.);
        let world = player.app.world_mut();
        for _ in 0..6000 {
            if world.resource::<Session>().phase() == SessionPhase::Ready {
                break;
            }
            world.run_schedule(FixedUpdate);
        }
        player.held_motion(Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Break);
        assert!(player.controls().holding_cue());
        let clip = player.clip();
        assert_eq!(clip.cue, CueKind::Break);
        assert_eq!(clip.shot.speed_mps, 12.);
        let push_time = 0.55 / (80. * 0.0018 / 0.020);
        assert!((clip.cue_gap(clip.strike_time() - push_time) - 0.559).abs() < 1e-5);
        player.frame(&[KeyT, ShiftLeft], false, Vec2::ZERO);
        assert_eq!(cue(&player), CueKind::Chinese);
        assert_eq!(player.controls().last_shot.unwrap().speed_mps, 4.5);
        player.reset_layout();
        player.frame(&[KeyB, KeyT, ShiftLeft], false, Vec2::ZERO);
        assert_eq!(player.controls().last_shot.unwrap().speed_mps, 11.);
    }

    #[test]
    fn equal_forward_speed_has_the_same_power_at_different_frame_rates() {
        let strike = |dt: f32| {
            let mut stroke = Stroke::default();
            stroke.advance(36.0, dt, CueKind::Chinese, 4.0);
            (0..20)
                .find_map(|_| stroke.advance(-900.0 * dt, dt, CueKind::Chinese, 4.0))
                .unwrap()
        };
        assert!((strike(1.0 / 144.0) - strike(1.0 / 45.0)).abs() < 0.0001);
    }
}

use crate::settings::{Aim, Settings};
use bevy::{
    ecs::system::SystemParam,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit},
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use billiards_domain::{Point, ShotCommand};
use billiards_game::{Session, SessionPhase};

// At address the eye is about 0.84 m behind the cue ball and 0.20 m above the cloth.
const DEFAULT_ELEVATION: f32 = 11.7_f32.to_radians();
const DEFAULT_DISTANCE: f32 = 0.86;

/// Distances are metres along the horizontal cue axis. The timer is used only
/// for converting the player's forward hand motion into a cue speed.
#[derive(Default)]
struct Stroke {
    withdrawn: f32,
    peak: f32,
    forward_speed: Option<f32>,
}

impl Stroke {
    fn advance(&mut self, dy: f32, dt: f32, max_speed: f32) -> Option<f32> {
        const METRES_PER_PIXEL: f32 = 0.0015;
        let distance = dy * METRES_PER_PIXEL;
        let next = (self.withdrawn + distance).clamp(0.0, 0.32);
        let contact = self.peak >= 0.009 && self.withdrawn > 0.0 && next == 0.0;
        // Estimate the speed as the tip arrives, so a single noisy last
        // mouse packet doesn't determine the power. A reversal starts over.
        if distance >= 0.0 {
            self.forward_speed = None;
        } else {
            let speed = -distance / dt.max(0.001);
            let elapsed = dt * (self.withdrawn / -distance).min(1.0);
            let previous = self.forward_speed.unwrap_or(speed);
            self.forward_speed = Some(speed + (previous - speed) * (-elapsed / 0.018).exp());
        }
        self.peak = self.peak.max(next);
        self.withdrawn = next;
        contact.then(|| {
            self.forward_speed
                .unwrap()
                .clamp(0.05_f32.min(max_speed), max_speed)
        })
    }
}

/// Integrate a first-order filter of angular velocity over the real frame
/// interval. Unapplied displacement is carried forward in radians, so splitting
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
        let travel = delta * scale * 0.001;
        if aim.smoothing_ms <= 0.0 || dt <= 0.0 {
            self.pending = Vec2::ZERO;
            return travel;
        }
        let ratio = 1000.0 * dt / aim.smoothing_ms;
        let decay = (-ratio).exp();
        let next = self.pending * decay + travel * (-(-ratio).exp_m1() / ratio);
        let applied = self.pending + travel - next;
        self.pending = next;
        applied
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    Wide,
    Normal,
    Close,
}

#[derive(Resource)]
pub struct Controls {
    pub yaw: f32,
    pub elevation: f32,
    pub distance: f32,
    pub zoom: Zoom,
    pub overview: bool,
    pub engaged: bool,
    pub help: bool,
    pub fine: bool,
    filter: AimFilter,
    pub last_speed: Option<f32>,
    generation: Option<u64>,
    stroke: Option<Stroke>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            elevation: DEFAULT_ELEVATION,
            distance: DEFAULT_DISTANCE,
            zoom: Zoom::Normal,
            overview: false,
            engaged: true,
            help: false,
            fine: false,
            filter: AimFilter::default(),
            last_speed: None,
            generation: None,
            stroke: None,
        }
    }
}

impl Controls {
    pub fn direction(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin())
    }

    pub fn withdrawal(&self) -> Option<f32> {
        self.stroke.as_ref().map(|stroke| stroke.withdrawn)
    }

    fn align(&mut self, session: &Session) {
        let aim = session.setup().practice.aim;
        self.yaw = aim.z.atan2(aim.x);
        self.elevation = DEFAULT_ELEVATION;
        self.distance = DEFAULT_DISTANCE;
        self.stroke = None;
        self.last_speed = None;
        self.fine = false;
        self.filter = AimFilter::default();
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

pub fn read_input(
    input: Pointer,
    time: Res<Time<Real>>,
    window: Single<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut controls: ResMut<Controls>,
    mut settings: ResMut<Settings>,
    mut session: ResMut<Session>,
) {
    let (window, mut cursor) = window.into_inner();
    let configuring = settings.draft.is_some() || settings.consumed;
    let left_click = input.buttons.just_pressed(MouseButton::Left);
    // The click that recaptures the mouse after Esc or focus loss only resumes input.
    let zoom_click = left_click && controls.engaged;
    if !window.focused || (!configuring && input.keys.just_pressed(KeyCode::Escape)) {
        controls.engaged = false;
        controls.stroke = None;
    } else if !configuring && left_click {
        controls.engaged = true;
    }
    let grab = if controls.engaged && settings.draft.is_none() {
        CursorGrabMode::Locked
    } else {
        CursorGrabMode::None
    };
    let grab_changed = cursor.grab_mode != grab;
    if grab_changed {
        cursor.grab_mode = grab;
        cursor.visible = grab == CursorGrabMode::None;
    }

    let new_setup = controls.generation != Some(session.generation());
    if new_setup {
        settings.apply_to(&mut session);
        controls.align(&session);
    }
    if !controls.engaged || configuring {
        controls.stroke = None;
        controls.filter = AimFilter::default();
        controls.fine = false;
        controls.help = false;
        return;
    }
    let count = session.practice_count();
    let current = session.practice_index();
    let selection = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
    ]
    .into_iter()
    .position(|key| input.keys.just_pressed(key))
    .or_else(|| {
        input
            .keys
            .just_pressed(KeyCode::BracketRight)
            .then(|| (current + 1) % count)
    })
    .or_else(|| {
        input
            .keys
            .just_pressed(KeyCode::BracketLeft)
            .then(|| (current + count - 1) % count)
    });
    if let Some(index) = selection {
        if session.select(index) {
            settings.apply_to(&mut session);
            controls.align(&session);
            info!("Selected practice {}", session.setup().practice.id);
        }
        return;
    }
    if input.keys.just_pressed(KeyCode::KeyR) {
        session.reset();
        controls.align(&session);
        info!("Reset practice {}", session.setup().practice.id);
        return;
    }
    if input.keys.just_pressed(KeyCode::KeyO) {
        controls.overview = !controls.overview;
        controls.stroke = None;
        info!("Overview {}", controls.overview);
    }
    if input.keys.just_pressed(KeyCode::KeyC) && controls.stroke.is_none() {
        settings.cycle_cue();
    }
    controls.help = input.keys.pressed(KeyCode::KeyH);
    let test_stroke = input.keys.just_pressed(KeyCode::KeyT);
    if (controls.overview && !test_stroke) || session.phase() != SessionPhase::Ready {
        controls.stroke = None;
        controls.filter = AimFilter::default();
        controls.fine = false;
        return;
    }
    if !controls.overview {
        if zoom_click {
            let ctrl = input
                .keys
                .any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
            controls.zoom = match controls.zoom {
                Zoom::Normal if ctrl => Zoom::Close,
                Zoom::Normal => Zoom::Wide,
                Zoom::Wide | Zoom::Close => Zoom::Normal,
            };
        }
        if input.keys.just_pressed(KeyCode::KeyS) {
            controls.stroke = Some(Stroke::default());
        }
    }
    if !input.keys.pressed(KeyCode::KeyS) {
        controls.stroke = None;
    }
    // Ignore click jitter when aiming, but never drop part of a stroke.
    let delta = if new_setup || grab_changed || (left_click && controls.stroke.is_none()) {
        Vec2::ZERO
    } else {
        input.motion.delta
    };
    let aim = settings.aim();
    let shift = input
        .keys
        .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let fine = shift || input.buttons.pressed(MouseButton::Right);
    let stroking = input.keys.pressed(KeyCode::KeyS);
    if fine != controls.fine || stroking || grab_changed {
        // Lock the direction actually on screen as soon as the stroke begins.
        controls.filter = AimFilter::default();
    }
    controls.fine = fine && !stroking;
    let max_speed = session.setup().cloth.max_speed_mps;
    let speed = if let Some(stroke) = &mut controls.stroke {
        stroke.advance(delta.y * aim.stroke_scale, time.delta_secs(), max_speed)
    } else if !stroking && test_stroke {
        // Repeatable reference strokes for comparing settings after a reset.
        Some(max_speed.min(if shift { 4.5 } else { 2.0 }))
    } else if !stroking {
        let angles = controls.filter.advance(delta, time.delta_secs(), aim, fine);
        controls.yaw += angles.x;
        if controls.yaw.abs() > std::f32::consts::TAU {
            controls.yaw %= std::f32::consts::TAU;
        }
        controls.elevation = (controls.elevation + angles.y).clamp(0.12, 1.12);
        let lines = match input.wheel.unit {
            MouseScrollUnit::Line => input.wheel.delta.y,
            MouseScrollUnit::Pixel => input.wheel.delta.y / 100.0,
        };
        controls.distance = (controls.distance - lines * 0.065).clamp(0.55, 2.60);
        None
    } else {
        None
    };
    if let Some(speed) = speed {
        let dir = controls.direction();
        if session.shoot(ShotCommand {
            direction: Point { x: dir.x, z: dir.z },
            speed_mps: speed,
        }) {
            controls.last_speed = Some(speed);
            info!(
                "Strike practice={} speed_mps={speed:.2} x={:.3} z={:.3}",
                session.setup().practice.id,
                dir.x,
                dir.z
            );
        }
        controls.filter = AimFilter::default();
        controls.stroke = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_deliberate_click_in_cue_view_changes_zoom() {
        let path = crate::bundled_file("catalog.ron");
        let catalog = billiards_domain::Catalog::load(&path).unwrap();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, billiards_game::GamePlugin::new(catalog)))
            .init_resource::<Controls>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(20),
            ))
            .insert_resource(Settings::load(&path))
            .add_systems(
                Update,
                (crate::panel::input, read_input, crate::scene::update_view).chain(),
            );
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        app.world_mut()
            .spawn((crate::scene::Cue, Transform::default(), Visibility::Visible));
        app.world_mut().spawn((
            Window {
                focused: true,
                ..default()
            },
            PrimaryWindow,
        ));
        app.update();

        let fov = |app: &App| match app.world().get::<Projection>(camera).unwrap() {
            Projection::Perspective(lens) => lens.fov,
            _ => panic!("Expected the cue view"),
        };
        let normal_fov = fov(&app);
        let frame = |app: &mut App, key: Option<KeyCode>, click: bool| {
            if let Some(key) = key {
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(key);
            }
            if click {
                app.world_mut()
                    .resource_mut::<ButtonInput<MouseButton>>()
                    .press(MouseButton::Left);
            }
            app.update();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .reset_all();
            app.world().resource::<Controls>().zoom
        };

        assert_eq!(frame(&mut app, Some(KeyCode::Escape), false), Zoom::Normal);
        assert_eq!(frame(&mut app, None, true), Zoom::Normal); // Recapture only.
        assert!(app.world().resource::<Controls>().engaged);
        assert_eq!(frame(&mut app, Some(KeyCode::F2), true), Zoom::Normal);
        assert_eq!(frame(&mut app, Some(KeyCode::Escape), true), Zoom::Normal);

        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta
            .y = -2.;
        frame(&mut app, None, false);
        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta = Vec2::ZERO;
        let distance = app.world().resource::<Controls>().distance;
        assert_eq!(frame(&mut app, None, true), Zoom::Wide);
        assert_eq!(frame(&mut app, None, true), Zoom::Normal);
        assert_eq!(app.world().resource::<Controls>().distance, distance);
        assert_eq!(
            frame(&mut app, Some(KeyCode::ControlLeft), true),
            Zoom::Close
        );
        assert_eq!(frame(&mut app, Some(KeyCode::KeyT), false), Zoom::Close);
        assert_eq!(frame(&mut app, Some(KeyCode::KeyR), false), Zoom::Close);
        assert_eq!(frame(&mut app, None, true), Zoom::Normal);

        // Zooming during a backswing must preserve the hand movement.
        app.world_mut()
            .resource_mut::<AccumulatedMouseMotion>()
            .delta
            .y = 32.;
        assert_eq!(frame(&mut app, Some(KeyCode::KeyS), true), Zoom::Wide);
        assert!(app.world().resource::<Controls>().withdrawal().unwrap() > 0.);
        app.world_mut()
            .resource_mut::<AccumulatedMouseMotion>()
            .delta = Vec2::ZERO;
        for _ in 0..10 {
            app.update();
        }
        let wide_fov = fov(&app);
        assert!(wide_fov > normal_fov);
        assert_eq!(frame(&mut app, Some(KeyCode::KeyO), false), Zoom::Wide);
        assert_eq!(frame(&mut app, None, true), Zoom::Wide);
        // Check the first frame after switching back, before a second zoom
        // animation could hide a transient return to the default lens.
        for key in [KeyCode::KeyO, KeyCode::KeyR, KeyCode::Digit2, KeyCode::KeyT] {
            assert_eq!(frame(&mut app, Some(key), false), Zoom::Wide);
            assert_eq!(fov(&app), wide_fov);
        }
        assert_eq!(
            app.world().resource::<Session>().phase(),
            SessionPhase::InMotion
        );
        assert_eq!(frame(&mut app, None, true), Zoom::Wide);
        assert_eq!(fov(&app), wide_fov);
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
        assert_eq!(stroke.advance(-15.0, 0.01, 3.0), None);
        assert_eq!(stroke.advance(32.0, 0.01, 3.0), None);
        assert_eq!(stroke.advance(-16.0, 0.01, 3.0), None);
        let speed = stroke.advance(-24.0, 0.01, 3.0).unwrap();
        assert!((2.70..2.85).contains(&speed));
        assert_eq!(stroke.advance(-8.0, 0.01, 3.0), None);
    }

    #[test]
    fn equal_forward_speed_has_the_same_power_at_different_frame_rates() {
        let strike = |dt: f32| {
            let mut stroke = Stroke::default();
            stroke.advance(36.0, dt, 4.0);
            (0..20)
                .find_map(|_| stroke.advance(-900.0 * dt, dt, 4.0))
                .unwrap()
        };
        assert!((strike(1.0 / 144.0) - strike(1.0 / 45.0)).abs() < 0.0001);
    }
}

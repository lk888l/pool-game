use bevy::{
    ecs::system::SystemParam,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll},
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use billiards_domain::{Point, ShotCommand};
use billiards_game::{Session, SessionPhase};

// At address the eye is about 0.80 m behind the cue ball and 0.35 m above the cloth.
const DEFAULT_ELEVATION: f32 = 22.0_f32.to_radians();
const DEFAULT_DISTANCE: f32 = 0.86;

/// Distances are metres along the horizontal cue axis. The timer is used only
/// for converting the player's forward hand motion into a cue speed.
#[derive(Default)]
struct Stroke {
    withdrawn: f32,
    peak: f32,
}

impl Stroke {
    fn advance(&mut self, dy: f32, dt: f32, max_speed: f32) -> Option<f32> {
        const METRES_PER_PIXEL: f32 = 0.0015;
        let distance = dy * METRES_PER_PIXEL;
        let next = (self.withdrawn + distance).clamp(0.0, 0.32);
        let contact = self.peak >= 0.009 && self.withdrawn > 0.0 && next == 0.0;
        self.peak = self.peak.max(next);
        self.withdrawn = next;
        contact.then(|| (-distance / dt.max(0.001)).clamp(0.05_f32.min(max_speed), max_speed))
    }
}

#[derive(Resource)]
pub struct Controls {
    pub yaw: f32,
    pub elevation: f32,
    pub distance: f32,
    pub overview: bool,
    pub engaged: bool,
    pub help: bool,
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
            overview: false,
            engaged: true,
            help: false,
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
    mut session: ResMut<Session>,
) {
    let (window, mut cursor) = window.into_inner();
    if !window.focused || input.keys.just_pressed(KeyCode::Escape) {
        controls.engaged = false;
        controls.stroke = None;
    } else if input.buttons.just_pressed(MouseButton::Left) {
        controls.engaged = true;
    }
    let grab = if controls.engaged {
        CursorGrabMode::Locked
    } else {
        CursorGrabMode::None
    };
    let grab_changed = cursor.grab_mode != grab;
    if grab_changed {
        cursor.grab_mode = grab;
        cursor.visible = !controls.engaged;
    }

    let new_setup = controls.generation != Some(session.generation());
    if new_setup {
        controls.align(&session);
    }
    if !controls.engaged {
        return;
    }
    let count = session.practice_count();
    let current = session.practice_index();
    let selection = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3]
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
    controls.help = input.keys.pressed(KeyCode::KeyH);
    if controls.overview || session.phase() != SessionPhase::Ready {
        controls.stroke = None;
        return;
    }
    if input.keys.just_pressed(KeyCode::KeyS) {
        controls.stroke = Some(Stroke::default());
    }
    if !input.keys.pressed(KeyCode::KeyS) {
        controls.stroke = None;
    }
    // Resizing or grabbing the cursor can generate a large synthetic delta.
    let delta = if new_setup || grab_changed || input.buttons.just_pressed(MouseButton::Left) {
        Vec2::ZERO
    } else {
        input.motion.delta
    };
    if let Some(stroke) = &mut controls.stroke {
        if let Some(speed) = stroke.advance(
            delta.y,
            time.delta_secs(),
            session.setup().cloth.max_speed_mps,
        ) {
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
            controls.stroke = None;
        }
    } else if !input.keys.pressed(KeyCode::KeyS) {
        controls.yaw += delta.x * 0.0027;
        controls.elevation = (controls.elevation + delta.y * 0.0025).clamp(0.12, 1.12);
        controls.distance = (controls.distance - input.wheel.delta.y * 0.08).clamp(0.65, 2.60);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_requires_a_backswing_and_is_emitted_once() {
        let mut stroke = Stroke::default();
        assert_eq!(stroke.advance(-15.0, 0.01, 3.0), None);
        assert_eq!(stroke.advance(32.0, 0.01, 3.0), None);
        assert_eq!(stroke.advance(-16.0, 0.01, 3.0), None);
        assert_eq!(stroke.advance(-24.0, 0.01, 3.0), Some(3.0));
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

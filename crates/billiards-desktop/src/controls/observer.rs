use super::{AimFilter, Pointer};
use crate::{
    camera::{self, OrbitCamera, ShotCamera},
    settings::Aim,
};
use bevy::prelude::*;
use billiards_domain::TableSpec;

/// A fresh W press takes over the live camera at its current pivot. Once
/// the player has control, automatic tracking cannot move it underneath them.
pub(super) enum ShotView {
    Follow(ShotCamera),
    Wide {
        observer: Observer,
        returning: Option<(OrbitCamera, f32)>,
    },
}

impl ShotView {
    pub(super) fn camera(&self) -> OrbitCamera {
        match self {
            Self::Follow(shot) => shot.view,
            Self::Wide { observer, .. } => observer.camera,
        }
    }

    pub(super) fn widen(&mut self) {
        if let Self::Follow(shot) = self {
            let mut observer = Observer::new(shot.view);
            observer.camera.zoom = camera::MIN_ZOOM;
            observer.zoom_locked = true;
            *self = Self::Wide {
                observer,
                returning: None,
            };
        }
    }

    pub(super) fn restore(&mut self, address: OrbitCamera, dt: f32) -> bool {
        match self {
            Self::Follow(shot) => shot.restore(address, dt),
            Self::Wide {
                observer,
                returning,
            } => {
                let (from, elapsed) = returning.get_or_insert((observer.camera, 0.));
                *elapsed += dt;
                if *elapsed >= 0.5 {
                    return true;
                }
                let t = *elapsed / 0.5;
                let t = t * t * (3. - 2. * t);
                // Take the short way back, even after crossing the yaw wrap.
                let delta = address.yaw - from.yaw;
                let turn = delta.sin().atan2(delta.cos());
                observer.camera = OrbitCamera::cue(
                    from.focus.lerp(address.focus, t),
                    from.yaw + turn * t,
                    from.elevation.lerp(address.elevation, t),
                    from.distance.lerp(address.distance, t),
                    from.zoom * (address.zoom / from.zoom).powf(t),
                );
                false
            }
        }
    }
}

/// Live observation and replay never share pending input, even when replay
/// temporarily covers an active live observer.
pub struct Observer {
    pub camera: OrbitCamera,
    pub zooming: bool,
    zoom_locked: bool,
    fine: bool,
    filter: AimFilter,
}

impl Observer {
    pub fn new(camera: OrbitCamera) -> Self {
        Self {
            camera,
            zooming: false,
            zoom_locked: false,
            fine: false,
            filter: default(),
        }
    }

    pub(super) fn stop_motion(&mut self) {
        self.filter = default();
        self.zooming = false;
        self.fine = false;
    }

    /// Only a change to the visible camera can replace the remembered view.
    /// Tapping V, clicking without dragging and pressing against a limit cannot.
    pub(super) fn adjust(&mut self, input: &Pointer, table: &TableSpec, aim: Aim, dt: f32) -> bool {
        use KeyCode::*;
        let before = self.camera;
        let delta = input.motion.delta;
        let shift = input.keys.any_pressed([ShiftLeft, ShiftRight]);
        if input.keys.pressed(KeyV) {
            self.stop_motion();
            if delta != Vec2::ZERO {
                self.camera.pan(table, delta, shift);
            }
        } else if !self.zoom_locked
            && (input.buttons.just_pressed(MouseButton::Left) || self.zooming)
        {
            self.stop_motion();
            self.zooming = input.buttons.pressed(MouseButton::Left);
            if self.zooming {
                self.camera.zoom = camera::drag_zoom(self.camera.zoom, delta.y);
            }
        } else {
            let fine = shift || input.buttons.pressed(MouseButton::Right);
            if self.fine != fine {
                self.filter = default();
                self.fine = fine;
            }
            let angles = self.filter.advance(delta, dt, aim, fine);
            if angles != Vec2::ZERO {
                (self.camera.yaw, self.camera.elevation) =
                    camera::rotate(self.camera.yaw, self.camera.elevation, angles);
            }
        }
        let lines = input.scroll_lines();
        if lines != 0. {
            self.camera.dolly(lines);
        }
        self.camera != before
    }
}

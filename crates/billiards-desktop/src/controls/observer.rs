use super::{AimFilter, Pointer};
use crate::{
    camera::{self, OrbitCamera},
    settings::Aim,
};
use bevy::prelude::*;
use billiards_domain::TableSpec;

/// Live observation and replay never share pending input, even when replay
/// temporarily covers an active live observer.
pub struct Observer {
    pub camera: OrbitCamera,
    pub zooming: bool,
    fine: bool,
    filter: AimFilter,
}

impl Observer {
    pub fn new(camera: OrbitCamera) -> Self {
        Self {
            camera,
            zooming: false,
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
        } else if input.buttons.just_pressed(MouseButton::Left) || self.zooming {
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

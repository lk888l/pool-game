//! Ball previews are local to the player. Only a valid drop changes the simulation.
use bevy::{ecs::system::SystemParam, prelude::*, ui::RelativeCursorPosition};
use billiards_domain::{BallId, Point};
use billiards_game::{Rack, Session};
use billiards_sim::SimState;

use super::{Controls, Pointer};
use crate::hud::{PocketBall, RackButton};

enum Gesture {
    // Hold M. Relative input in cue view can travel past the field of view.
    Cue {
        target: Point,
    },
    Pressed {
        start: Vec2,
        offset: Point,
        dragged: bool,
    },
    Selected,
}

pub struct Placement {
    pub id: BallId,
    pub preview: Option<Point>,
    pub blocked: Option<Point>,
    gesture: Gesture,
}

impl Placement {
    pub fn moving_cue(&self) -> bool {
        matches!(self.gesture, Gesture::Cue { .. })
    }
}

#[derive(SystemParam)]
pub struct TableInput<'w, 's> {
    pub(super) sim: ResMut<'w, SimState>,
    camera: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<Camera3d>>,
    tray: Query<'w, 's, (&'static PocketBall, &'static RelativeCursorPosition)>,
    racks: Query<'w, 's, (&'static RackButton, &'static RelativeCursorPosition)>,
}

impl TableInput<'_, '_> {
    pub(super) fn requested_rack(&self, input: &Pointer, practice: bool) -> Option<Rack> {
        use KeyCode::*;
        for rack in Rack::ALL
            .into_iter()
            .filter(|r| r.is_practice() == practice)
        {
            let shortcut = match rack {
                Rack::ChineseEight => [Digit8, Numpad8],
                Rack::Nine => [Digit9, Numpad9],
                Rack::Six => [Digit6, Numpad6],
                Rack::Four => [Digit4, Numpad4],
                Rack::SnakeHorizontal => [Digit1, Numpad1],
                Rack::SnakeVertical => [Digit2, Numpad2],
            };
            if input.keys.any_just_pressed(shortcut) {
                return Some(rack);
            }
        }
        if !input.buttons.just_pressed(MouseButton::Left) {
            return None;
        }
        // Hover data can still describe the previous page on a transition.
        self.racks
            .iter()
            .find(|(button, cursor)| button.0.is_practice() == practice && cursor.cursor_over())
            .map(|(button, _)| button.0)
    }

    fn table_point(&self, cursor: Vec2) -> Option<Point> {
        let (camera, transform) = self.camera.single().ok()?;
        // In the orthographic overhead view every ray is parallel to -Y.
        let ray = camera.viewport_to_world(transform, cursor).ok()?;
        Some(Point::new(ray.origin.x, ray.origin.z))
    }

    fn pick(&self, start: Vec2, radius: f32) -> Option<Placement> {
        let picked = self.tray.iter().find(|(item, pos)| {
            pos.cursor_over() && self.sim.balls.get(&item.0).is_some_and(|b| b.removed())
        });
        let (id, offset, preview) = if let Some((item, _)) = picked {
            (item.0.clone(), Point::default(), None)
        } else {
            let at = self.table_point(start)?;
            let (id, ball) = self
                .sim
                .balls
                .iter()
                .filter(|(_, b)| !b.removed() && (b.position - at).length() <= radius)
                .min_by(|(_, a), (_, b)| {
                    (a.position - at)
                        .length()
                        .total_cmp(&(b.position - at).length())
                })?;
            (id.clone(), ball.position - at, Some(ball.position))
        };
        Some(Placement {
            id,
            preview,
            blocked: None,
            gesture: Gesture::Pressed {
                start,
                offset,
                dragged: false,
            },
        })
    }

    pub(super) fn edit(
        &mut self,
        controls: &mut Controls,
        session: &mut Session,
        input: &Pointer,
        cursor: Option<Vec2>,
    ) {
        let current = controls.placement.take();
        if session.reset_pending()
            || input.keys.just_pressed(KeyCode::Escape)
            || input.buttons.just_pressed(MouseButton::Right)
        {
            return;
        }
        let setup = session.setup();
        let click = input.buttons.just_pressed(MouseButton::Left);
        let start_cue = input.keys.just_pressed(KeyCode::KeyM)
            && !current.as_ref().is_some_and(Placement::moving_cue);
        let mut placement = if start_cue {
            let id = &setup.practice.cue_ball().id;
            let Some(ball) = self.sim.balls.get(id).filter(|b| !b.removed()) else {
                return;
            };
            Placement {
                id: id.clone(),
                preview: Some(ball.position),
                blocked: None,
                gesture: Gesture::Cue {
                    target: ball.position,
                },
            }
        } else if let Some(placement) = current {
            placement
        } else {
            if controls.overview
                && click
                && !input.keys.pressed(KeyCode::KeyM)
                && let Some(start) = cursor
            {
                controls.placement = self.pick(start, setup.table.ball_radius_m);
            }
            return;
        };

        // Commit the last visible preview exactly once. Motion arriving in
        // the release frame belongs to neither placement nor normal aiming.
        if placement.moving_cue() && !input.keys.pressed(KeyCode::KeyM) {
            if let Some(at) = placement.preview
                && self.sim.balls[&placement.id].position != at
            {
                session.place_ball(&mut self.sim, &placement.id, at);
            }
            return;
        }
        let mut finish = false;
        let candidate = match &mut placement.gesture {
            Gesture::Cue { .. } if controls.overview => cursor.and_then(|p| self.table_point(p)),
            Gesture::Cue { target } => {
                let dir = controls.direction();
                let delta = input.motion.delta;
                let fine = input
                    .keys
                    .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
                let speed = if fine { 0.0003 } else { 0.0015 };
                let side = Point::new(-dir.z, dir.x);
                let forward = Point::new(dir.x, dir.z);
                *target = *target + (side * delta.x - forward * delta.y) * speed;
                let table = &setup.table;
                let x = table.length_m * 0.5 - table.ball_radius_m;
                let z = table.width_m * 0.5 - table.ball_radius_m;
                target.x = target.x.clamp(-x, x);
                target.z = target.z.clamp(-z, z);
                Some(*target)
            }
            Gesture::Pressed {
                start,
                offset,
                dragged,
            } => {
                *dragged |= cursor.is_some_and(|p| p.distance_squared(*start) > 9.0);
                let at = cursor
                    .and_then(|p| self.table_point(p))
                    .map(|p| p + *offset);
                if !input.buttons.pressed(MouseButton::Left) {
                    if *dragged || cursor.is_none() {
                        finish = true;
                    } else {
                        // A short click picks up the ball. Click again to set it down.
                        placement.gesture = Gesture::Selected;
                    }
                }
                at
            }
            Gesture::Selected => {
                finish = click;
                cursor.and_then(|p| self.table_point(p))
            }
        };
        let can_place = |at| self.sim.can_place(&placement.id, at);
        placement.preview = match candidate {
            Some(at) if can_place(at) => Some(at),
            // A large relative motion can reach a pocket cutout or a cluster in
            // one frame. Stop the visible cue at its boundary, but let the
            // virtual target cross it so the player can reach the far side.
            Some(mut blocked) if !controls.overview => {
                let mut free = placement.preview.expect("cue starts on the table");
                for _ in 0..16 {
                    if (blocked - free).length() < 0.0001 {
                        break;
                    }
                    let mid = (free + blocked) * 0.5;
                    if can_place(mid) {
                        free = mid;
                    } else {
                        blocked = mid;
                    }
                }
                Some(free)
            }
            _ => None,
        };
        placement.blocked = candidate.filter(|_| placement.preview.is_none());
        if finish {
            if let Some(at) = placement.preview {
                session.place_ball(&mut self.sim, &placement.id, at);
            }
        } else {
            controls.placement = Some(placement);
        }
    }
}

//! Mouse travel, visual tip gap and speed at contact for one S gesture.
use std::collections::VecDeque;

use bevy::{
    ecs::system::SystemParam,
    input::{ButtonState, mouse::MouseMotion},
    prelude::*,
    window::WindowEvent,
};

use crate::{replay::StrokeTrace, settings::CueKind};

pub(crate) const ADDRESS_GAP_M: f32 = 0.009;
const MIN_DRAW_M: f64 = 0.009;
const CONTACT_EPS_M: f64 = 1e-7;
const WINDOW: f64 = 0.036;
const FAST_WINDOW: f64 = 0.018;

#[derive(SystemParam)]
pub(super) struct StrokeEvents<'w, 's> {
    ordered: MessageReader<'w, 's, WindowEvent>,
    mouse: MessageReader<'w, 's, MouseMotion>,
    packets: Local<'s, Vec<f32>>,
}

pub(super) struct StrokeFrame<'a> {
    pub packets: &'a [f32],
    pub count: usize,
    pub released: bool,
}

impl StrokeEvents<'_, '_> {
    /// Drain even while another mode owns the mouse. The ordered window stream
    /// lets a push just before key-up count, but never one just after it.
    pub fn read(&mut self, active: bool, keys: &ButtonInput<KeyCode>, dy: f32) -> StrokeFrame<'_> {
        let down = keys.pressed(KeyCode::KeyS);
        let mut start = 0;
        let mut end = None;
        let packets = &mut *self.packets;
        packets.clear();
        if active || keys.just_pressed(KeyCode::KeyS) {
            for event in self.ordered.read() {
                match event {
                    WindowEvent::MouseMotion(motion) => packets.push(motion.delta.y),
                    WindowEvent::KeyboardInput(key)
                        if key.key_code == KeyCode::KeyS && !key.repeat && end.is_none() =>
                    {
                        match key.state {
                            ButtonState::Pressed if !active => start = packets.len(),
                            ButtonState::Released => end = Some(packets.len()),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            // Winit publishes each movement to both streams. Other hosts may
            // supply just MouseMotion or only the accumulated frame delta.
            if packets.is_empty() && end.is_none() && down {
                packets.extend(self.mouse.read().map(|m| m.delta.y));
                if packets.is_empty() {
                    packets.push(dy);
                }
            }
        }
        self.ordered.clear();
        self.mouse.clear();
        let released = end.is_some() || !down || keys.just_released(KeyCode::KeyS);
        let stop = end.unwrap_or(if released { start } else { packets.len() });
        StrokeFrame {
            packets: &packets[start..stop],
            count: packets.len().max(1),
            released,
        }
    }
}

#[derive(Default)]
pub(super) struct Stroke {
    withdrawn: f64,
    max_draw: f64,
    drive_draw: f64,
    reverse: f64,
    forward: VecDeque<(f64, f64)>,
    duration: f64,
    pub trace: StrokeTrace,
}

impl Stroke {
    pub fn withdrawal(&self) -> f32 {
        self.withdrawn as f32
    }

    // The initial gap is visual only. Spread it over the return stroke so
    // the hand can return exactly to its origin without a 9 mm tip jump.
    pub fn gap(&self) -> f32 {
        let fraction = if self.armed() {
            (self.withdrawn / self.max_draw) as f32
        } else {
            1.
        };
        self.withdrawal() + ADDRESS_GAP_M * fraction
    }

    fn armed(&self) -> bool {
        self.max_draw + CONTACT_EPS_M >= MIN_DRAW_M
    }

    pub fn advance(&mut self, dy: f32, dt: f32, cue: CueKind, cloth_limit: f32) -> Option<f32> {
        let distance = dy as f64
            * if cue == CueKind::Break {
                0.0018
            } else {
                0.0015
            };
        let mut next = (self.withdrawn + distance).clamp(0., cue.backswing_m() as f64);
        let contact = self.armed() && distance < 0. && self.withdrawn > 0. && next <= CONTACT_EPS_M;
        let dt = (dt as f64).max(1e-6);
        let elapsed = if contact {
            next = 0.;
            // Ignore travel and time beyond contact, including a final flick.
            dt * (self.withdrawn / -distance).min(1.)
        } else {
            dt
        };

        self.max_draw = self.max_draw.max(next);
        if distance > 0. {
            self.reverse += next - self.withdrawn;
            // A deliberate reversal may span several high-rate mouse reports.
            if self.reverse > 0.002 {
                self.forward.clear();
                self.duration = 0.;
            }
        } else if distance < 0. {
            self.reverse = 0.;
            if self.forward.is_empty() {
                self.drive_draw = self.withdrawn;
            }
        }
        if (distance < 0. && self.withdrawn > 0.) || !self.forward.is_empty() {
            self.forward.push_back((self.withdrawn - next, elapsed));
            self.duration += elapsed;
            while let Some(&(_, t)) = self.forward.front() {
                if self.duration - t < WINDOW {
                    break;
                }
                self.duration -= t;
                self.forward.pop_front();
            }
        }
        self.withdrawn = next;
        self.trace.sample(elapsed as f32, self.gap());
        contact.then(|| self.launch_speed(cue, cloth_limit))
    }

    fn travel(&self, window: f64) -> f64 {
        let mut remaining = window;
        let mut travel = 0.;
        for &(dx, dt) in self.forward.iter().rev() {
            if dt >= remaining {
                return travel + dx * (remaining / dt);
            }
            travel += dx;
            remaining -= dt;
        }
        travel
    }

    fn launch_speed(&self, cue: CueKind, cloth_limit: f32) -> f32 {
        let time = self.duration.min(WINDOW);
        let travel = self.travel(time);
        let base = travel / time;
        let mut speed = base;
        if base as f32 > 0.5 && time > FAST_WINDOW {
            let last = self.travel(FAST_WINDOW);
            let recent = last / FAST_WINDOW;
            let early = (travel - last) / (time - FAST_WINDOW);
            // Require two faster forward reports. One isolated jump or a
            // packet catching up after a pause cannot trigger the boost.
            if recent > base
                && self.forward.len() >= 2
                && self
                    .forward
                    .iter()
                    .rev()
                    .take(2)
                    .all(|&(dx, dt)| dx > (early.max(0.) + 1e-6) * dt)
            {
                speed += (0.5 * (recent - base)).min(0.20 * base);
            }
        }
        // Use the unboosted speed for the long-draw multiplier, so the new
        // acceleration bonus is capped at 20% even on the break cue.
        let smooth = |x: f64| {
            let t = x.clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        let draw = smooth((self.drive_draw - 0.10) / 0.30);
        let fast = smooth((base - 0.5) / 2.5);
        let gain = 1. + draw * fast * if cue == CueKind::Break { 2.05 } else { 0.5 };
        let max_speed = cue.speed_limit(cloth_limit);
        ((speed * gain) as f32).clamp(0.05_f32.min(max_speed), max_speed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_draws_are_safe_and_the_tip_can_reach_contact_in_single_counts() {
        for cue in CueKind::ALL {
            let mut stroke = Stroke::default();
            let min = if cue == CueKind::Break { 5. } else { 6. };
            for dy in [-(min + 2.), min - 1., -(min - 1.)] {
                assert_eq!(stroke.advance(dy, 0.010, cue, 12.), None);
            }
            assert_eq!(stroke.gap(), ADDRESS_GAP_M);
            assert!(stroke.advance(min, 0.010, cue, 12.).is_none());
            assert!((stroke.gap() - 0.018).abs() < 1e-6);
            assert!(stroke.advance(-min, 0.010, cue, 12.).is_some());
            assert_eq!(stroke.gap(), 0.);

            let mut stroke = Stroke::default();
            stroke.advance(20., 0.010, cue, 12.);
            let peak = stroke.gap();
            for i in 1..=20 {
                let hit = stroke.advance(-1., 0.010, cue, 12.);
                assert_eq!(hit.is_some(), i == 20);
                assert!((stroke.gap() - peak * (20 - i) as f32 / 20.).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn only_sustained_acceleration_gets_the_capped_terminal_bonus() {
        let push = |counts: [f32; 4]| {
            let mut stroke = Stroke::default();
            stroke.advance(counts.iter().sum(), 0.009, CueKind::Chinese, 12.);
            counts
                .into_iter()
                .find_map(|n| stroke.advance(-n, 0.009, CueKind::Chinese, 12.))
                .unwrap()
        };
        // 54 mm in 36 ms. A sustained 2 m/s finish adds half of 2 - 1.5.
        for (counts, speed) in [
            ([9., 9., 9., 9.], 1.5),
            ([6., 6., 12., 12.], 1.75),
            ([2., 2., 16., 16.], 1.8),
            ([6., 6., 6., 18.], 1.5),
            ([6., 6., 0., 24.], 1.5),
            ([12., 12., 6., 6.], 1.5),
            ([1., 1., 5., 5.], 0.5),
        ] {
            let actual = push(counts);
            assert!((actual - speed).abs() < 1e-5, "{counts:?}: {actual}");
        }
    }
}

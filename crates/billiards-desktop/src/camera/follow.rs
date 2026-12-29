//! Temporary framing for a live shot. The player's aim, the cue and the
//! recorded camera all keep their original position and magnification.
use super::{MIN_ZOOM, NEAR_M, OrbitCamera};
use bevy::prelude::*;

// Fractions of the full viewport, measured from the cue ball's position
// at address. At a steep angle that position is below the screen centre.
const START: Vec2 = Vec2::new(0.12, 0.08);
const STOP: Vec2 = Vec2::new(0.07, 0.05);
const MAX_PAN_MPS: f32 = 1.;
const PAN_HALF_LIFE: f32 = 0.16;
const MAX_ZOOM_STOPS_PER_SEC: f32 = 1.25;

pub struct ShotCamera {
    pub view: OrbitCamera,
    initial_zoom: f32,
    target_zoom: f32,
    panning: bool,
    velocity: Vec3,
    returning: Option<(OrbitCamera, f32)>,
}

impl ShotCamera {
    pub fn new(view: OrbitCamera) -> Self {
        Self {
            view,
            initial_zoom: view.zoom,
            target_zoom: view.zoom,
            panning: false,
            velocity: Vec3::ZERO,
            returning: None,
        }
    }

    /// Releasing W after contact restores the player's lens without losing
    /// the pan. Let that exact magnification reach the screen before tracking.
    pub fn sync_zoom(&mut self, zoom: f32) -> bool {
        if self.initial_zoom == zoom {
            return false;
        }
        self.view.zoom = zoom;
        self.initial_zoom = zoom;
        self.target_zoom = zoom;
        self.returning = None;
        true
    }

    fn screen_offset(&self, ball: Vec3, aspect: f32) -> Vec2 {
        let eye = self.view.pose();
        let rotation = eye.rotation.inverse();
        let project = |point: Vec3| {
            let p = rotation * (point - eye.translation);
            p.xy() / (-p.z).max(NEAR_M)
        };
        (project(ball) - project(self.view.focus))
            / (2. * self.view.tan_half_fov() * Vec2::new(aspect.max(0.01), 1.))
    }

    // Below 1x a zoom physically moves the eye. A return towards the
    // player can add this motion to the pan, or cancel part of it out.
    fn travel(from: OrbitCamera, to: OrbitCamera) -> f32 {
        let pan = from.focus.distance(to.focus);
        if from.zoom == to.zoom || from.zoom.min(to.zoom) >= 1. {
            return pan;
        }
        pan.max(from.pose().translation.distance(to.pose().translation))
    }

    fn step(&mut self, target: OrbitCamera, dt: f32) -> bool {
        let travel = Self::travel(self.view, target);
        let limit = MAX_PAN_MPS * dt;
        if travel <= limit {
            self.view = target;
            return true;
        }
        let t = limit / travel;
        self.view.focus = self.view.focus.lerp(target.focus, t);
        // Interpolate the distance multiplier, which is linear in metres.
        let arm = |zoom: f32| zoom.min(1.).recip();
        if self.view.zoom.min(target.zoom) < 1. && self.view.zoom != target.zoom {
            self.view.zoom = arm(self.view.zoom).lerp(arm(target.zoom), t).recip();
        } else {
            self.view.zoom = self.view.zoom.lerp(target.zoom, t);
        }
        false
    }

    pub fn follow(&mut self, position: Vec2, aspect: f32, dt: f32) {
        let ball = Vec3::new(position.x, self.view.focus.y, position.y);
        let offset = self.screen_offset(ball, aspect).abs();
        let outer = (offset / START).max_element();
        let inner = (offset / STOP).max_element();
        if outer > 1. {
            self.panning = true;
            // Retain the widest framing requested this shot. Crossing the
            // centre after a bank must not start another zoom in and out.
            let zoom = self.initial_zoom / (1. + 0.16 * (outer - 1.));
            self.target_zoom = self.target_zoom.min(zoom.max(MIN_ZOOM));
        } else if inner <= 1. {
            self.panning = false;
        }

        // Ease into a pan and brake through reversals, even when the ball
        // changes direction in a single simulation tick.
        let desired = if self.panning {
            // Close only the gap outside the inner frame. Chasing the centre
            // makes a slow roll repeatedly overtake a stopped camera.
            let gap = (ball - self.view.focus) * (1. - inner.recip());
            (gap * (std::f32::consts::LN_2 / PAN_HALF_LIFE)).clamp_length_max(MAX_PAN_MPS)
        } else {
            Vec3::ZERO
        };
        let old = self.velocity;
        self.velocity = old.lerp(desired, 1. - (-dt / 0.07).exp());
        if self.velocity.length_squared() < 1e-8 {
            self.velocity = Vec3::ZERO;
        }
        let mut target = self.view;
        target.focus += (old + self.velocity) * (0.5 * dt);

        // Limit the rate in stops per second so even a very tight shot
        // opens up gradually. The normal cue lens handles the 1x transition.
        let zoom = self.view.zoom;
        let next = zoom.lerp(self.target_zoom, 1. - (-dt / 0.28).exp());
        target.zoom = next.max(zoom * (-MAX_ZOOM_STOPS_PER_SEC * dt).exp2());
        self.step(target, dt);
    }

    /// Ease back to the actual resting ball (including a re-spotted cue).
    /// Smoothstep's peak derivative is 1.5, so extend a long return to
    /// respect the same speed limit as the pan.
    pub fn restore(&mut self, address: OrbitCamera, dt: f32) -> bool {
        let (from, elapsed) = self.returning.get_or_insert((self.view, 0.));
        *elapsed += dt;
        let travel = Self::travel(*from, address);
        let stops = (address.zoom / from.zoom).log2();
        let duration = 0.5_f32
            .max(1.5 * travel / MAX_PAN_MPS)
            .max(1.5 * stops / MAX_ZOOM_STOPS_PER_SEC);
        let mut target = address;
        if *elapsed < duration {
            let t = *elapsed / duration;
            let t = t * t * (3. - 2. * t);
            target.focus = from.focus.lerp(address.focus, t);
            target.zoom = from.zoom * (stops * t).exp2();
        }
        target.zoom = target
            .zoom
            .min(self.view.zoom * (MAX_ZOOM_STOPS_PER_SEC * dt).exp2());
        self.step(target, dt) && self.view == address
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_speed(before: OrbitCamera, after: OrbitCamera, dt: f32) {
        let limit = MAX_PAN_MPS * dt + 1e-6;
        assert!(before.focus.distance(after.focus) <= limit);
        assert!(before.pose().translation.distance(after.pose().translation) <= limit);
        assert!((after.zoom / before.zoom).log2().abs() <= MAX_ZOOM_STOPS_PER_SEC * dt + 1e-6);
    }

    #[test]
    fn dead_zone_uses_the_projected_pivot_and_has_hysteresis() {
        for aspect in [0.75, 1.6, 16. / 9., 2.4] {
            for zoom in [MIN_ZOOM, 0.6, 1., 2.] {
                let view = OrbitCamera::cue(Vec3::Y, 0., 1.12, 1.25, zoom);
                let mut shot = ShotCamera::new(view);
                let eye = view.pose();
                let depth = (view.focus - eye.translation).dot(*eye.forward());
                let width = 2. * depth * view.tan_half_fov() * aspect;
                let lateral =
                    |view: OrbitCamera, fraction| view.focus.xz() + Vec2::Y * width * fraction;
                for _ in 0..30 {
                    shot.follow(lateral(view, 0.11), aspect, 1. / 60.);
                }
                assert_eq!(shot.view, view);
                shot.follow(lateral(view, 0.13), aspect, 1. / 60.);
                assert!(shot.panning && shot.view.focus.z > 0.);
                shot.follow(lateral(shot.view, 0.09), aspect, 1. / 60.);
                assert!(shot.panning);
                shot.follow(lateral(shot.view, 0.06), aspect, 1. / 60.);
                assert!(!shot.panning);
                shot.follow(lateral(shot.view, -0.09), aspect, 1. / 60.);
                assert!(!shot.panning);
            }
        }
    }

    #[test]
    fn a_steady_slow_roll_needs_only_one_pan() {
        for direction in [Vec2::X, Vec2::Y] {
            let mut shot = ShotCamera::new(OrbitCamera::address(Vec3::Y, 0.));
            let mut starts = 0;
            for frame in 1..=240 {
                let t = frame as f32 / 60.;
                let active = shot.panning;
                shot.follow(direction * (0.25 * t), 16. / 9., 1. / 60.);
                if !active && shot.panning {
                    starts += 1;
                }
            }
            assert_eq!(starts, 1);
            assert!(shot.view.focus.xz().dot(direction) > 0.65);
        }
    }

    #[test]
    fn a_draw_and_its_dolly_share_the_speed_limit_in_both_directions() {
        for zoom in [0.6, 1., 2.] {
            let address = OrbitCamera::cue(Vec3::Y, 0., 0.4, 1.25, zoom);
            let mut shot = ShotCamera::new(address);
            let dt = 1. / 60.;
            for _ in 0..45 {
                let before = shot.view;
                shot.follow(-Vec2::X, 1.6, dt);
                check_speed(before, shot.view, dt);
                assert!(shot.view.zoom <= before.zoom);
            }
            assert!(shot.view.focus.x < -0.1 && shot.view.zoom < zoom);
            for _ in 0..240 {
                let before = shot.view;
                let finished = shot.restore(address, dt);
                check_speed(before, shot.view, dt);
                if finished {
                    break;
                }
            }
            assert_eq!(shot.view, address);
        }
    }

    #[test]
    fn a_fast_bank_brakes_without_turning_or_pumping_the_zoom() {
        let mut samples = Vec::new();
        for fps in [30, 60, 144] {
            let dt = 1. / fps as f32;
            let start = OrbitCamera::cue(Vec3::Y, 0., 0.35, 0.8, 2.);
            let mut shot = ShotCamera::new(start);
            let mut samples_at_fps = Vec::new();
            for frame in 1..=2 * fps {
                let t = frame as f32 * dt;
                let ball = Vec2::new(t.min(1.), (0.6 - (t - 0.5).abs() * 1.2).max(-0.55));
                let before = shot.view;
                shot.follow(ball, 1.6, dt);
                let view = shot.view;
                assert_eq!(
                    (view.yaw, view.elevation, view.focus.y),
                    (start.yaw, start.elevation, 1.)
                );
                check_speed(before, view, dt);
                assert!((MIN_ZOOM..=before.zoom).contains(&view.zoom));
                if frame % (fps / 2) == 0 {
                    samples_at_fps.push(view);
                }
            }
            assert!(samples_at_fps[0].focus.z > 0.1);
            assert!(shot.view.focus.z < -0.3 && shot.view.zoom < 1.9);
            samples.push(samples_at_fps);

            let mut address = start;
            address.focus = Vec3::new(-1., 1., 0.);
            for _ in 0..5 * fps {
                let before = shot.view;
                let finished = shot.restore(address, dt);
                check_speed(before, shot.view, dt);
                assert!((before.zoom..=address.zoom).contains(&shot.view.zoom));
                if finished {
                    break;
                }
            }
            assert_eq!(shot.view, address);
        }
        for views in &samples[..2] {
            for (v, reference) in views.iter().zip(&samples[2]) {
                assert!(
                    v.focus.distance(reference.focus) < 0.035,
                    "{v:?} vs {reference:?}"
                );
                assert!(
                    (v.zoom - reference.zoom).abs() < 0.04,
                    "{v:?} vs {reference:?}"
                );
            }
        }
    }
}

//! Visual response after the single physical strike. Live view and replay
//! evaluate the same function of time, including partial mouse reports.
use crate::impact::CueImpact;

const FOLLOW_SECONDS: f32 = 0.135;
pub(crate) const MAX_TRAVEL_M: f32 = 0.125;
const VIBRATION_SECONDS: f64 = 0.120;
const INPUT_SECONDS: f64 = 0.120;
const DAMPING_SECONDS: f64 = 0.020;
const DEAD_ZONE_M: f64 = 0.002;

#[derive(Default, Clone, Copy)]
struct Sample {
    time: f64,
    target: f64,
    filtered: f64,
}

impl Sample {
    /// Exact solution for a linearly moving target, including the case where
    /// the hand has stopped. No frame-rate-dependent damping or integration.
    fn to(self, time: f64, target: f64) -> Self {
        let dt = (time - self.time).max(0.);
        let filtered = if dt < 1e-9 {
            self.filtered
        } else {
            let a = -(-dt / DAMPING_SECONDS).exp_m1();
            self.filtered
                + (self.target - self.filtered) * a
                + (target - self.target) * (1. - a * DAMPING_SECONDS / dt)
        };
        Self {
            time,
            target,
            filtered,
        }
    }
}

/// Only the first 120 ms need recording. Holding S for minutes costs no more.
#[derive(Default)]
pub struct Delivery {
    pub shaft_mps: f32,
    hand_m: f64,
    samples: Vec<Sample>,
}

impl Delivery {
    pub fn push(&mut self, start: f64, end: f64, forward_m: f64) {
        if start >= INPUT_SECONDS || forward_m == 0. {
            return;
        }
        let fraction = if end > INPUT_SECONDS {
            (INPUT_SECONDS - start) / (end - start)
        } else {
            1.
        };
        self.hand_m += forward_m * fraction;
        // Take the high-water mark of signed travel. Tremor and pulling the
        // mouse back cannot ratchet up the distance or drag the cue backwards.
        let target = ((self.hand_m - DEAD_ZONE_M) * 0.20).min(0.060);
        let mut prev = self.samples.last().copied().unwrap_or_default();
        if target <= prev.target {
            return;
        }
        if start > prev.time {
            prev = prev.to(start, prev.target);
            self.samples.push(prev);
        }
        self.samples
            .push(prev.to(end.clamp(0., INPUT_SECONDS), target));
    }

    fn extra(&self, t: f64) -> f32 {
        if t >= INPUT_SECONDS + 6. * DAMPING_SECONDS {
            return self.samples.last().map_or(0., |s| s.target as f32);
        }
        let i = self.samples.partition_point(|s| s.time <= t);
        let prev = if i == 0 {
            Sample::default()
        } else {
            self.samples[i - 1]
        };
        let target = self.samples.get(i).map_or(prev.target, |next| {
            prev.target + (next.target - prev.target) * (t - prev.time) / (next.time - prev.time)
        });
        prev.to(t, target).filtered as f32
    }
}

/// A small damped rotation about the tip, in radians. Evaluate from the shot
/// clock so seeking and slow playback show exactly the same oscillation.
pub fn vibration(elapsed: f64, impact: CueImpact) -> f32 {
    if impact.flex.peak_m > 0. || !(0.0..VIBRATION_SECONDS).contains(&elapsed) {
        return 0.;
    }
    let t = elapsed as f32;
    let stiffness = impact.profile.stiffness();
    let phase = std::f32::consts::TAU * (8. + 5. * stiffness) * t;
    let fade = (1. - (elapsed / VIBRATION_SECONDS).powi(2)).powi(2) as f32;
    0.0008 * impact.vibration_strength() * phase.sin() * (-t * (10. + 8. * stiffness)).exp() * fade
}

pub fn travel(elapsed: f64, impact: CueImpact, clearance: f32, hand: Option<&Delivery>) -> f32 {
    let residual = impact.residual_cue_mps;
    let speed = hand.map_or(residual, |hand| residual.min(0.80 * hand.shaft_mps));
    let available = clearance.clamp(0., MAX_TRAVEL_M);
    if elapsed <= 0. || speed <= 0. || available <= 0. {
        return 0.;
    }
    // Preserve initial velocity but brake sooner for a fast or low stroke.
    // Reserve some of the available height for a deliberate extension.
    let duration = FOLLOW_SECONDS
        * (1.
            + 0.36 * (0.5 - impact.profile.stiffness())
            + 0.10 * (impact.profile.tip.contact_time_ms() - 1.5)
            + 0.08 * impact.flex.excitation());
    let room = available * 0.80;
    let reach = room * (speed * duration / (3. * room)).tanh();
    let t = (elapsed as f32 / duration).min(1.);
    let base = reach * (1. - (1. - t).powf(speed * duration / reach));
    let Some(hand) = hand else { return base };
    // Open the extension gradually, so even a very large overshoot in a
    // single packet cannot erase the slowdown at contact.
    let u = (elapsed as f32 / 0.080).min(1.);
    let extra = (0.5 * reach).min(0.025).min(available - reach) * u * u * (3. - 2. * u);
    if extra <= 0. {
        base
    } else {
        base + extra * (hand.extra(elapsed) / extra).tanh()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{CueKind, CueProfile, TipHardness};
    use billiards_domain::{CUE_MASS_KG, Point, ShotCommand};

    #[test]
    fn momentum_and_incoming_motion_both_constrain_the_first_millisecond() {
        let shot = ShotCommand::centered(Point::new(1., 0.), 1.2);
        for mass in [0.145, 0.165, 0.175] {
            let incoming = shot.speed_mps * (1. + mass / CUE_MASS_KG) / 1.73;
            let cue = CueKind::Chinese;
            let impact = CueImpact::new(shot, cue, cue.default_profile(), mass, 1.);
            let out = impact.residual_cue_mps;
            assert!(
                (incoming * CUE_MASS_KG - out * CUE_MASS_KG - mass * shot.speed_mps).abs() < 1e-6
            );
            assert!((shot.speed_mps - out - 0.73 * incoming).abs() < 1e-6);
            for shaft in [0.1, 0.5, 1.5] {
                let mut hand = Delivery {
                    shaft_mps: shaft,
                    ..Default::default()
                };
                hand.push(0., 0.001, 1.);
                let first = travel(0.001, impact, 0.15, Some(&hand)) * 1000.;
                let limit = out.min(shaft * 0.80);
                assert!(
                    (first - limit).abs() < 0.01 && first < shaft,
                    "{first} / {limit}"
                );
            }
        }
    }

    #[test]
    fn equal_speed_shots_change_force_and_follow_through_but_keep_the_same_impulse() {
        let cue = CueKind::Chinese;
        let shot = ShotCommand::centered(Point::new(1., 0.), 2.);
        for hardness in CueProfile::MIN..=CueProfile::MAX {
            let mut previous = f32::INFINITY;
            for (tip, force) in TipHardness::ALL.into_iter().zip([173.6842, 220., 300.]) {
                let impact = CueImpact::new(shot, cue, CueProfile::new(hardness, tip), 0.165, 1.);
                assert!((impact.impulse_ns - 0.330).abs() < 1e-6);
                assert!((impact.mean_force_n() - force).abs() < 0.001);
                let reach = travel(0.25, impact, 0.15, None);
                assert!(reach > 0. && reach < previous);
                previous = reach;
                assert_eq!(vibration(-0.001, impact), 0.);
                assert_eq!(vibration(0., impact), 0.);
                assert!(vibration(0.02, impact) > 0.);
                assert_eq!(vibration(0.12, impact), 0.);
                assert_eq!(vibration(10., impact), 0.);
                for ms in 1..120 {
                    assert!(vibration(ms as f64 * 0.001, impact).abs() <= 0.0008);
                }
            }
        }
    }

    #[test]
    fn extra_travel_filters_tremor_scales_with_time_and_ignores_retraction() {
        let mut hand = Delivery::default();
        for i in 0..30 {
            let start = i as f64 * 0.001;
            hand.push(
                start,
                start + 0.001,
                if i % 2 == 0 { 0.0015 } else { -0.0015 },
            );
        }
        assert_eq!(hand.extra(0.035), 0.);
        hand.push(0.04, 0.08, 0.052);
        let end = hand.extra(0.5);
        assert!((end - 0.01).abs() < 1e-6);
        let ratio = (end - hand.extra(0.100)) / (end - hand.extra(0.080));
        assert!((ratio - (-1_f32).exp()).abs() < 1e-5);
        hand.push(0.08, 0.1, -0.4);
        hand.push(0.1, 0.11, 0.4);
        hand.push(0.12, 0.14, 1.);
        assert_eq!(hand.extra(0.5), end);
        let mut slow = Delivery::default();
        slow.push(0.1, 0.14, 0.104);
        assert!((slow.extra(1.) - end).abs() < 1e-6);
        assert!(slow.extra(0.11) > 0. && slow.extra(0.1) == 0.);
    }
}

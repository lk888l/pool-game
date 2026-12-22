//! Visual response after the single physical strike. Live view and replay
//! evaluate the same function of time, including partial mouse reports.
use billiards_domain::{CUE_MASS_KG, ShotCommand};

const CUE_RESTITUTION: f32 = 0.73;
const FOLLOW_SECONDS: f32 = 0.135;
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

/// Infer incident cue speed from the same offset factor that went into the
/// shot. Momentum transferred to the ball then gives the residual cue speed.
/// The user's actual incoming motion can only lower the displayed speed.
fn residual(shot: ShotCommand, mass: f32, hand: Option<&Delivery>) -> f32 {
    let ratio = mass / CUE_MASS_KG;
    let incident =
        shot.speed_mps / shot.tip.speed_factor(mass) * (1. + ratio) / (1. + CUE_RESTITUTION);
    let speed = (incident - ratio * shot.speed_mps).max(0.);
    hand.map_or(speed, |hand| speed.min(0.80 * hand.shaft_mps))
}

pub fn travel(
    elapsed: f64,
    shot: ShotCommand,
    mass: f32,
    clearance: f32,
    hand: Option<&Delivery>,
) -> f32 {
    let speed = residual(shot, mass, hand);
    let available = clearance.clamp(0., 0.125);
    if elapsed <= 0. || speed <= 0. || available <= 0. {
        return 0.;
    }
    // Preserve initial velocity but brake sooner for a fast or low stroke.
    // Reserve some of the available height for a deliberate extension.
    let room = available * 0.80;
    let reach = room * (speed * FOLLOW_SECONDS / (3. * room)).tanh();
    let t = (elapsed as f32 / FOLLOW_SECONDS).min(1.);
    let base = reach * (1. - (1. - t).powf(speed * FOLLOW_SECONDS / reach));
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
    use billiards_domain::Point;

    #[test]
    fn momentum_and_incoming_motion_both_constrain_the_first_millisecond() {
        let shot = ShotCommand::centered(Point::new(1., 0.), 1.2);
        for mass in [0.145, 0.165, 0.175] {
            let incoming = shot.speed_mps * (1. + mass / CUE_MASS_KG) / 1.73;
            let out = residual(shot, mass, None);
            assert!(
                (incoming * CUE_MASS_KG - out * CUE_MASS_KG - mass * shot.speed_mps).abs() < 1e-6
            );
            assert!((shot.speed_mps - out - CUE_RESTITUTION * incoming).abs() < 1e-6);
            for shaft in [0.1, 0.5, 1.5] {
                let mut hand = Delivery {
                    shaft_mps: shaft,
                    ..Default::default()
                };
                hand.push(0., 0.001, 1.);
                let first = travel(0.001, shot, mass, 0.15, Some(&hand)) * 1000.;
                let limit = out.min(shaft * 0.80);
                assert!(
                    (first - limit).abs() < 0.01 && first < shaft,
                    "{first} / {limit}"
                );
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

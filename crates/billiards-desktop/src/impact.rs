//! Calibration of hand speed to ball speed, and the immutable response of a
//! single strike. The simulator receives only the final, offset-adjusted shot.
use bevy::prelude::Message;
use billiards_domain::ShotCommand;

use crate::{
    flex::SnookerFlex,
    settings::{CueKind, CueProfile, TipHardness},
};

impl TipHardness {
    fn efficiency(self) -> f64 {
        match self {
            Self::Soft => 0.985,
            Self::Medium => 1.,
            Self::Hard => 1.015,
        }
    }

    /// Feedback time scale only. No delay or second impulse is applied.
    pub fn contact_time_ms(self) -> f32 {
        match self {
            Self::Soft => 1.9,
            Self::Medium => 1.5,
            Self::Hard => 1.1,
        }
    }
}

impl CueProfile {
    /// Small gameplay adjustments in percent at half, natural and double
    /// hand speed. These are tuning points, not material measurements.
    pub fn transfer_ratio(self, cue: CueKind, hand_ratio: f64) -> f64 {
        const PERCENT: [[f64; 3]; 7] = [
            [2.0, -1.5, -3.0],
            [1.5, -0.5, -2.0],
            [1.0, 0.5, -1.0],
            [0.0, 0.0, 0.0],
            [-1.0, -0.5, 1.0],
            [-2.0, -1.0, 1.5],
            [-3.0, -1.5, 2.0],
        ];
        let [light, natural, firm] = PERCENT[(self.hardness - Self::MIN) as usize];
        let (a, b, t) = if hand_ratio < 1. {
            (light, natural, 2. * hand_ratio - 1.)
        } else {
            (natural, firm, hand_ratio - 1.)
        };
        let t = t.clamp(0., 1.);
        let percent = a + (b - a) * t * t * (3. - 2. * t);
        // The existing break curve already assumes a hard tip.
        let tip = self.tip.efficiency() / cue.default_profile().tip.efficiency();
        (1. + 0.01 * percent) * tip
    }

    pub fn stiffness(self) -> f32 {
        (self.hardness - Self::MIN) as f32 / (Self::MAX - Self::MIN) as f32
    }
}

/// Captured on acceptance. Sent once at the first physics step, then only
/// when forward playback crosses the original contact instant.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct CueImpact {
    pub shot: ShotCommand,
    pub cue: CueKind,
    pub profile: CueProfile,
    pub flex: SnookerFlex,
    pub transfer_ratio: f32,
    pub impulse_ns: f32,
    pub residual_cue_mps: f32,
}

impl CueImpact {
    pub fn new(
        shot: ShotCommand,
        cue: CueKind,
        profile: CueProfile,
        mass: f32,
        transfer_ratio: f32,
    ) -> Self {
        // Undo both gains for the visual incident speed. Momentum lost to
        // the ball uses its actual speed. Fixed-speed commands have unit gain.
        let ratio = mass / cue.mass_kg();
        let center = shot.speed_mps / shot.tip.speed_factor_for_cue(mass, cue.mass_kg());
        let incident = center * (1. + ratio) / (1.73 * transfer_ratio);
        let impulse_ns = mass * shot.speed_mps;
        Self {
            shot,
            cue,
            profile,
            flex: SnookerFlex::default(),
            transfer_ratio,
            impulse_ns,
            residual_cue_mps: (incident - impulse_ns / cue.mass_kg()).max(0.),
        }
    }

    /// Mean axial contact force proxy, not a peak or a hand force.
    pub fn mean_force_n(self) -> f32 {
        self.impulse_ns * 1000. / self.profile.tip.contact_time_ms()
    }

    pub fn vibration_strength(self) -> f32 {
        let force = self.mean_force_n();
        (force / (force + 220.)).sqrt() * (1. - 0.55 * self.profile.stiffness())
    }

    pub fn bend_m(self, elapsed: f64) -> f32 {
        self.flex
            .ring_m(elapsed, self.profile.stiffness(), self.mean_force_n())
    }

    pub fn side_bend_m(self, elapsed: f64) -> f32 {
        if self.cue != CueKind::Snooker {
            return 0.;
        }
        SnookerFlex::side_ring_m(
            elapsed,
            self.profile.stiffness(),
            self.impulse_ns,
            self.shot.tip.side,
            self.shot.elevation_rad,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::{CueTipOffset, Point};

    fn side_hit(hardness: u8, side: f32) -> CueImpact {
        let shot = ShotCommand {
            tip: CueTipOffset { side, height: 0. },
            ..ShotCommand::centered(Point::new(1., 0.), 4.5)
        };
        CueImpact::new(
            shot,
            CueKind::Snooker,
            CueProfile::new(hardness, TipHardness::Medium),
            0.165,
            1.,
        )
    }

    #[test]
    fn snooker_side_swing_has_mirrored_peaks_and_returns_to_rest() {
        for h in CueProfile::MIN..=CueProfile::MAX {
            let right = side_hit(h, 0.5);
            let left = side_hit(h, -0.5);
            let duration = 0.160 - 0.010 * f64::from(h - CueProfile::MIN);
            let peak = 0.002 - (f32::from(h) - 6.) * 0.0002;
            for (ms, weight) in [(0., 0.), (20., 1.), (65., -0.25), (100., 0.045), (130., 0.)] {
                let t = duration * ms / 130.;
                let a = right.side_bend_m(t);
                assert!((a - peak * weight).abs() < 1e-8, "h={h} t={t} side={a}");
                assert_eq!(a, -left.side_bend_m(t));
                // Both derivatives vanish at each turning point.
                for dt in [-0.00001, 0.00001] {
                    assert!((right.side_bend_m(t + dt) - a).abs() < 5e-9);
                }
            }
            assert_eq!(right.side_bend_m(-0.001), 0.);
            assert_eq!(right.side_bend_m(duration + 1e-6), 0.);
            for fps in [30, 60, 144] {
                // Contact can occur anywhere between frames. Even the
                // least favourable phase must capture the initial excursion.
                for phase in 0..32 {
                    let max = (0..=fps)
                        .map(|i| {
                            let time = (f64::from(i) + f64::from(phase) / 32.) / f64::from(fps);
                            right.side_bend_m(time)
                        })
                        .fold(0_f32, f32::max);
                    assert!(max > 0.1 * peak && max <= peak + 1e-8);
                }
            }
        }
    }

    #[test]
    fn snooker_side_bend_uses_delivered_impulse_and_offset_independently_of_preload() {
        let mut hit = side_hit(6, 0.5);
        let peak = |hit: CueImpact| hit.side_bend_m(0.020);
        assert!((peak(hit) - 0.002).abs() < 1e-8);
        hit.profile.bend_mm = Some(0.);
        hit.shot.squirt_scale = 0.;
        assert_eq!(peak(hit), peak(side_hit(6, 0.5)));
        hit.shot.tip = CueTipOffset {
            side: 0.3,
            height: -0.4,
        };
        assert!((peak(hit) - 0.0012).abs() < 1e-8);
        hit.flex = SnookerFlex {
            peak_m: 0.006,
            release: 1.,
        };
        assert!((peak(hit) - 0.0012).abs() < 1e-8);
        for (deg, weight) in [(7_f32, 1.), (13.5, 0.5), (20., 0.), (65., 0.)] {
            hit.shot.elevation_rad = deg.to_radians();
            assert!((peak(hit) - weight * 0.0012).abs() < 1e-8);
        }
        hit = side_hit(6, 0.5);
        let mut previous = 0.;
        for i in 0..=100 {
            hit.impulse_ns = i as f32 * 0.01;
            let amount = peak(hit);
            assert!(amount >= previous && amount <= 0.002001);
            if i <= 5 {
                assert_eq!(amount, 0.);
            }
            if i >= 70 {
                assert!((amount - 0.002).abs() < 1e-8);
            }
            previous = amount;
        }
        for cue in CueKind::ALL {
            hit.cue = cue;
            assert_eq!(peak(hit) != 0., cue == CueKind::Snooker);
        }
        for height in [-0.5, 0., 0.5] {
            let mut centred = side_hit(6, 0.);
            centred.shot.tip.height = height;
            assert_eq!(peak(centred), 0.);
        }
    }
}

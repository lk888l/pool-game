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
}

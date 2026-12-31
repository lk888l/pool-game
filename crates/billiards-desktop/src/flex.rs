//! Flex of the 9.5 mm ash cue. Distances are in metres. These are
//! game calibration points, not measurements of wood or of a player's force.
use crate::settings::CueProfile;
use billiards_domain::CueTipOffset;

fn smooth(x: f64) -> f32 {
    let t = x.clamp(0., 1.);
    (t * t * (3. - 2. * t)) as f32
}

/// A stroke keeps its own supports and amount of bend. Use the distance a
/// calibrated hand would move in 100 ms, independent of the travel slider.
/// Position, not the number or arrival rate of reports, determines the shape.
#[derive(Default)]
pub(crate) struct Loading {
    limit_m: f32,
    full_draw_m: f64,
    turning_point_m: f64,
    turning_bend_m: f32,
    drawing: bool,
    stopped_s: f64,
    pub bend_m: f32,
}

impl Loading {
    pub fn new(limit_m: f32, natural_mps: f64) -> Self {
        Self {
            limit_m: limit_m.min(SnookerFlex::MAX_M),
            full_draw_m: natural_mps * 0.100,
            drawing: true,
            ..Self::default()
        }
    }

    pub fn advance(&mut self, from: f64, to: f64, dt: f64, reverse: f64) {
        if self.limit_m == 0. {
            return;
        }
        if from == to {
            self.stopped_s += dt;
            return;
        }
        // A small tremor on the way in retraces the same curve. On a real
        // reversal start from the current bend, never bank the previous pull.
        if !self.drawing && to > from && reverse > 0.002 {
            // The first two millimetres may span several mouse reports. Use
            // the actual reversal, independent of which packet crossed it.
            let low = (to - reverse).max(0.);
            self.turning_bend_m = self.unload(low);
            self.turning_point_m = low;
            self.drawing = true;
        } else if to < from && (self.drawing || self.stopped_s >= 0.056) {
            self.turning_point_m = from;
            self.turning_bend_m = self.bend_m;
            self.drawing = false;
        }
        self.stopped_s = 0.;
        self.bend_m = if self.drawing {
            let draw = (to - self.turning_point_m) / self.full_draw_m;
            self.turning_bend_m
                + (self.limit_m - self.turning_bend_m) * smooth((draw - 0.20) / 0.80)
        } else {
            self.unload(to)
        };
    }

    fn unload(&self, at: f64) -> f32 {
        if self.turning_point_m > 0. {
            self.turning_bend_m * smooth(at / self.turning_point_m)
        } else {
            0.
        }
    }

    pub fn peak_m(&self) -> f32 {
        self.turning_bend_m
    }
}

/// Vertical preload at the one contact. A fixed-speed, direct or unpressed
/// strike has no preload, but can still excite the tip sideways.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SnookerFlex {
    pub peak_m: f32,
    pub release: f32,
}

impl SnookerFlex {
    pub const MAX_M: f32 = CueProfile::MAX_BEND_MM / 1000.;

    fn elevation_scale(angle: f32) -> f32 {
        1. - smooth(((angle.to_degrees() - 7.) / 13.) as f64)
    }

    pub fn capacity(profile: CueProfile, angle: f32) -> f32 {
        profile.snooker_bend_mm() / 1000. * Self::elevation_scale(angle)
    }

    pub fn at_contact(peak_m: f32, rates: [f64; 3], drive_s: f64) -> Self {
        if peak_m == 0. {
            return Self::default();
        }
        // A settled push above half speed releases the stored bend. Compare
        // nested 56, 28 and 14 ms windows. A single late flick can hide in
        // the long average even when almost all the last 28 ms was one spike.
        let [ratio, recent, finish] = rates;
        let tempo = recent / ratio.max(1e-9);
        let tail = finish / recent.max(1e-9);
        let sustained = smooth((drive_s - 0.012) / 0.034)
            * smooth((tempo - 0.65) / 0.25)
            * smooth((2. - tempo) / 0.50)
            * smooth((tail - 0.25) / 0.35)
            // At least 90% of that travel in the final half is a flick.
            * smooth((1.80 - tail) / 0.30);
        Self {
            peak_m,
            release: smooth((ratio - 0.5) / 1.5) * sustained,
        }
    }

    pub fn gain(self, profile: CueProfile) -> f64 {
        // Preserve the calibrated ceiling of each shaft. Beyond it the
        // extra bend still affects wood resonance, travel and vibration.
        let max = 0.005 * f64::from((10 - profile.hardness).min(6));
        1. + (5. * f64::from(self.peak_m)).min(max) * f64::from(self.release)
    }

    /// Normalized excitation of the shaft, including a little of the contact
    /// vibration on a quiet push where the extra axial transfer is zero.
    pub fn excitation(self) -> f32 {
        self.peak_m / Self::MAX_M * (0.25 + 0.75 * self.release)
    }

    fn ring_duration(stiffness: f32) -> f32 {
        0.160 - 0.060 * stiffness
    }

    /// Visual displacement to the player's right. The scales use only the
    /// delivered shot, so a T strike and an S strike need no separate clocks
    /// or extra replay samples. The shaft is straight at the instant of impact.
    pub fn side_ring_m(
        elapsed: f64,
        stiffness: f32,
        impulse_ns: f32,
        side: f32,
        angle: f32,
    ) -> f32 {
        let duration = Self::ring_duration(stiffness);
        if side == 0. || impulse_ns <= 0.05 || elapsed <= 0. || elapsed as f32 >= duration {
            return 0.;
        }
        let english = (side / CueTipOffset::MAX_RADIUS).clamp(-1., 1.);
        let strength = smooth(((impulse_ns - 0.05) / 0.65) as f64);
        let peak =
            (0.0026 - 0.0012 * stiffness) * english * strength * Self::elevation_scale(angle);
        // Time in milliseconds on the default 6/4 cue. Each extremum has a
        // horizontal tangent, including the final return to the rest pose.
        let ms = 130. * elapsed / f64::from(duration);
        let mut from = (0., 0.);
        for (end, value) in [(20., 1.), (65., -0.25), (100., 0.045), (130., 0.)] {
            if ms <= end {
                let t = smooth((ms - from.0) / (end - from.0));
                return peak * (from.1 + (value - from.1) * t);
            }
            from = (end, value);
        }
        0.
    }

    /// Begin straight at contact, spring upward, then dissipate. Time is
    /// relative to impact, so pause, seek and slow motion are deterministic.
    pub fn ring_m(self, elapsed: f64, stiffness: f32, force_n: f32) -> f32 {
        let t = elapsed as f32;
        let duration = Self::ring_duration(stiffness);
        if self.peak_m == 0. || !(0. ..duration).contains(&t) {
            return 0.;
        }
        let phase = std::f32::consts::TAU * (12. + 6. * stiffness) * t;
        let fade = (1. - (t / duration).powi(2)).powi(2);
        let impulse = (force_n / (force_n + 180.)).sqrt();
        -0.003
            * self.excitation()
            * impulse
            * phase.sin()
            * (-t * (12. + 10. * stiffness)).exp()
            * fade
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::TipHardness;

    #[test]
    fn stiffness_and_elevation_bound_transfer_and_ring_time() {
        let mut last = SnookerFlex::MAX_M;
        for hardness in CueProfile::MIN..=CueProfile::MAX {
            let profile = CueProfile::new(hardness, TipHardness::Medium);
            let full = SnookerFlex::capacity(profile, 0.);
            assert!(full <= last);
            assert!((1000. * full - (10.5 - f32::from(hardness)).min(6.)).abs() < 1e-5);
            last = full;
            let mut prev = full;
            for n in 0..=300 {
                let value = SnookerFlex::capacity(profile, (n as f32 / 10.).to_radians());
                assert!(value <= prev && value >= 0.);
                if n <= 70 {
                    assert_eq!(value, full);
                } else if n >= 200 {
                    assert_eq!(value, 0.);
                }
                prev = value;
            }
            let flex = SnookerFlex::at_contact(full, [2.; 3], 0.1);
            assert!(flex.gain(profile) <= 1.03);
            assert!(
                (flex.gain(profile) - 1. - f64::from((10 - hardness).min(6)) * 0.005).abs() < 1e-7
            );
            let ring = |s| flex.ring_m(s, profile.stiffness(), 500.);
            assert_eq!(ring(0.), 0.);
            assert!(ring(0.015) < 0. && ring(0.045) > 0.);
            // Decrement by ten milliseconds per hardness step (160..100 ms).
            let duration = 0.160 - 0.010 * f64::from(hardness - CueProfile::MIN);
            assert!(ring(duration * 0.80).abs() < 0.0001);
            assert_eq!(ring(duration + 1e-6), 0.);
            assert_eq!(ring(0.160), 0.);
        }
    }

    #[test]
    fn the_last_pull_is_independent_of_packet_splitting_and_cannot_ratchet() {
        let pull = |steps| {
            let mut pressure = Loading::new(0.004, 1.);
            pressure.advance(0., 0.08, 0.080, 0.08);
            let initial = pressure.bend_m;
            pressure.advance(0.08, 0.08, 60., 0.);
            assert_eq!(pressure.bend_m, initial);
            for _ in 0..10 {
                pressure.advance(0.08, 0.03, 0.02, 0.);
                for i in 0..steps {
                    let step = 0.05 / steps as f64;
                    let from = 0.03 + i as f64 * step;
                    pressure.advance(from, from + step, step, (i + 1) as f64 * step);
                }
                assert!(pressure.bend_m <= initial);
            }
            pressure.advance(0.08, 0., 0.060, 0.);
            assert_eq!(pressure.bend_m, 0.);
            pressure.peak_m()
        };
        for split in [2, 5, 20, 100, 200] {
            assert!((pull(1) - pull(split)).abs() < 1e-8);
        }
    }
}

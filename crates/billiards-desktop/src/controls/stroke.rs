//! Mouse travel, visual tip gap and speed at contact for one S gesture.
use std::collections::VecDeque;

use bevy::{
    ecs::system::SystemParam,
    input::{ButtonState, mouse::MouseMotion},
    prelude::*,
    window::WindowEvent,
};

use crate::{
    flex::{Loading, SnookerFlex},
    replay::StrokeTrace,
    settings::{Aim, CueKind, CueProfile, StrokePowerMode},
};

pub(crate) const ADDRESS_GAP_M: f32 = 0.009;
const MIN_DRAW_M: f64 = 0.009;
const CONTACT_EPS_M: f64 = 1e-7;
const WINDOW: f64 = 0.056;
const RECENT: f64 = 0.028;
const SHORT: f64 = 0.012;

#[derive(SystemParam)]
pub(super) struct StrokeEvents<'w, 's> {
    ordered: MessageReader<'w, 's, WindowEvent>,
    mouse: MessageReader<'w, 's, MouseMotion>,
    packets: Local<'s, Vec<f32>>,
}

pub(super) struct StrokeFrame<'a> {
    pub packets: &'a [f32],
    start: usize,
    pub count: usize,
    pub released: bool,
    pub release_phase: f64,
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
            start,
            count: packets.len().max(1),
            released,
            release_phase: end
                .filter(|_| !packets.is_empty())
                .map_or(1., |i| i as f64 / packets.len() as f64),
        }
    }
}

/// The window stream has order but no hardware timestamps. Keep even the
/// reports outside S in the time scale, including any overshoot after impact.
impl StrokeFrame<'_> {
    pub fn drive(&self, stroke: &mut Stroke, dt: f32, cue: CueKind, aim: Aim) -> Option<Contact> {
        let step = dt / self.count as f32;
        for (index, &dy) in self.packets.iter().enumerate() {
            if let Some(mut hit) = stroke.advance(dy, step, cue, aim.stroke_scale) {
                hit.phase = ((self.start + index) as f64 + hit.phase) / self.count as f64;
                return Some(hit);
            }
        }
        None
    }

    /// Consume only the part of the gesture after impact, up to S-up.
    pub fn after(&self, phase: f64, mut consume: impl FnMut(f64, f64, f32)) {
        let n = self.count as f64;
        for (i, &dy) in self.packets.iter().enumerate() {
            let i = (self.start + i) as f64;
            let lo = phase.max(i / n);
            let hi = (i + 1.) / n;
            if hi > lo {
                consume(lo, hi, dy * ((hi - lo) * n) as f32);
            }
        }
    }
}

pub(super) fn metres_per_count(cue: CueKind, scale: f32) -> f64 {
    scale as f64
        * if cue == CueKind::Break {
            0.0018
        } else {
            0.0015
        }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Contact {
    pub phase: f64,
    pub counts_per_sec: f32,
    pub shaft_mps: f32,
    pub drive_time: f64,
    drive_draw: f64,
    peak_m: f32,
    recent_cps: f64,
    finish_cps: f64,
}

fn smooth(x: f64) -> f64 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Monotone cubic Hermite interpolation. Weighted harmonic slopes keep the
// touch range shallow without kinks on either side of the natural stroke.
fn response(x: f64) -> f64 {
    const POINTS: [(f64, f64); 8] = [
        (0., 0.),
        (0.25, 0.22),
        (0.5, 0.50),
        (1., 1.20),
        (1.15, 1.41),
        (1.5, 2.40),
        (2., 4.50),
        (3., 7.50),
    ];
    if x >= 3. {
        return 7.5 + 3. * (x - 3.);
    }
    let width = |i: usize| POINTS[i + 1].0 - POINTS[i].0;
    let slope = |i: usize| (POINTS[i + 1].1 - POINTS[i].1) / width(i);
    let tangent = |i| {
        if i == 0 {
            return slope(0);
        }
        if i == POINTS.len() - 1 {
            return 3.;
        }
        let a = 2. * width(i) + width(i - 1);
        let b = width(i) + 2. * width(i - 1);
        (a + b) / (a / slope(i - 1) + b / slope(i))
    };
    let i = POINTS.partition_point(|&(at, _)| at <= x).saturating_sub(1);
    let (at, y) = POINTS[i];
    let t = (x - at) / width(i);
    y + (POINTS[i + 1].1 - y) * smooth(t)
        + width(i) * t * (1. - t) * ((1. - t) * tangent(i) - t * tangent(i + 1))
}

pub(super) struct CenterLaunch {
    pub speed_mps: f32,
    pub transfer_ratio: f32,
    pub flex: SnookerFlex,
}

fn center_launch(
    cue: CueKind,
    profile: CueProfile,
    ratio: f64,
    drive_draw: f64,
    limit: f32,
    flex: SnookerFlex,
) -> CenterLaunch {
    let mut speed = response(ratio);
    if cue == CueKind::Break {
        speed += 6.5 * smooth((ratio - 1.1) / 0.9) * smooth((drive_draw - 0.10) / 0.30);
    }
    // Preserve the existing hand calibration for standard cues. The
    // lighter jump cue transfers less linear momentum at equal hand speed.
    let reference_mass = 0.165;
    speed *= (1. + reference_mass / billiards_domain::CUE_MASS_KG as f64)
        / (1. + reference_mass / cue.mass_kg() as f64);
    let transfer = profile.transfer_ratio(cue, ratio) * flex.gain(profile);
    speed *= transfer;
    // Blend the identity into a flat ceiling over +/-10%. The neutral
    // 1.2 m/s reference stays linear unless the actual limit is lower.
    let cap = limit as f64;
    let knee = (0.10 * cap).min((cap - 1.2).max(0.));
    if speed >= cap + knee {
        speed = cap;
    } else if speed > cap - knee {
        speed -= (speed - cap + knee).powi(2) / (4. * knee);
    }
    CenterLaunch {
        speed_mps: (speed as f32).clamp(0.05_f32.min(limit), limit),
        transfer_ratio: transfer as f32,
        flex,
    }
}

/// A full, uninterrupted S stroke on an open table, below the lift limit.
pub(crate) fn preview_speeds(cue: CueKind, profile: CueProfile, limit: f32) -> [f32; 3] {
    [0.5, 1., 2.].map(|ratio| {
        let flex = if cue == CueKind::Snooker {
            SnookerFlex::at_contact(SnookerFlex::capacity(profile, 0.), [ratio; 3], 0.1)
        } else {
            SnookerFlex::default()
        };
        // At full draw both modes have the same ceiling.
        center_launch(cue, profile, ratio, cue.backswing_m() as f64, limit, flex).speed_mps
    })
}

impl Contact {
    pub fn launch(self, cue: CueKind, profile: CueProfile, aim: Aim, limit: f32) -> CenterLaunch {
        let natural_cps = aim.natural_cps as f64;
        let ratio = self.counts_per_sec as f64 / natural_cps;
        let flex = if cue == CueKind::Snooker {
            SnookerFlex::at_contact(
                self.peak_m,
                [
                    ratio,
                    self.recent_cps / natural_cps,
                    self.finish_cps / natural_cps,
                ],
                self.drive_time,
            )
        } else {
            SnookerFlex::default()
        };
        let mut launch = center_launch(cue, profile, ratio, self.drive_draw, limit, flex);
        if aim.stroke_power_mode == StrokePowerMode::Strict {
            // Cap the last forward stroke after all cue gains and the normal
            // soft limit, before the off-centre hit reduces the speed.
            let fraction = self.drive_draw / cue.backswing_m() as f64;
            launch.speed_mps = launch.speed_mps.min((limit as f64 * fraction) as f32);
        }
        launch
    }
}

#[derive(Default)]
pub(super) struct Stroke {
    withdrawn: f64,
    max_draw: f64,
    drive_draw: f64,
    reverse: f64,
    // Signed travel in raw mouse counts and real elapsed seconds.
    forward: VecDeque<(f64, f64)>,
    duration: f64,
    pub pressure: Loading,
    pub trace: StrokeTrace,
}

impl Stroke {
    pub fn manual(aim: Aim, limit_m: f32) -> Self {
        let natural = metres_per_count(CueKind::Snooker, aim.stroke_scale) * aim.natural_cps as f64;
        Self {
            pressure: Loading::new(limit_m, natural),
            ..Self::default()
        }
    }

    pub fn withdrawal(&self) -> f32 {
        self.withdrawn as f32
    }

    // The initial gap is visual only. Zero slope at both ends means the
    // extra 9 mm does not double tip speed at contact on a very short draw.
    pub fn gap(&self) -> f32 {
        let fraction = if self.armed() {
            smooth(self.withdrawn / self.max_draw) as f32
        } else {
            1.
        };
        self.withdrawal() + ADDRESS_GAP_M * fraction
    }

    fn armed(&self) -> bool {
        self.max_draw + CONTACT_EPS_M >= MIN_DRAW_M
    }

    pub fn advance(&mut self, dy: f32, dt: f32, cue: CueKind, scale: f32) -> Option<Contact> {
        let gain = metres_per_count(cue, scale);
        let distance = dy as f64 * gain;
        let mut next = (self.withdrawn + distance).clamp(0., cue.backswing_m() as f64);
        let contact = self.armed() && distance < 0. && self.withdrawn > 0. && next <= CONTACT_EPS_M;
        let phase = if contact {
            next = 0.;
            (self.withdrawn / -distance).min(1.)
        } else {
            1.
        };
        let elapsed = (dt as f64).max(1e-6) * phase;

        self.max_draw = self.max_draw.max(next);
        if distance > 0. {
            self.reverse += next - self.withdrawn;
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
            self.forward
                .push_back(((self.withdrawn - next) / gain, elapsed));
            self.duration += elapsed;
            while let Some(&(_, t)) = self.forward.front() {
                if self.duration - t < WINDOW {
                    break;
                }
                self.duration -= t;
                self.forward.pop_front();
            }
        }
        self.pressure
            .advance(self.withdrawn, next, elapsed, self.reverse);
        self.withdrawn = next;
        self.trace
            .sample(elapsed as f32, self.gap(), self.pressure.bend_m);
        contact.then(|| {
            let recent = self.rate(RECENT);
            let rate = self.rate(WINDOW).min(1.5 * recent);
            Contact {
                phase,
                counts_per_sec: rate as f32,
                // A very slow final report must never make the tip speed up
                // on contact, even if the preceding 28 ms were much faster.
                shaft_mps: (recent * gain).min(-distance / (dt as f64).max(1e-6)) as f32,
                drive_draw: self.drive_draw,
                drive_time: self.duration.min(WINDOW),
                peak_m: self.pressure.peak_m(),
                recent_cps: recent,
                finish_cps: if cue == CueKind::Snooker {
                    self.rate(RECENT * 0.5)
                } else {
                    0.
                },
            }
        })
    }

    fn rate(&self, window: f64) -> f64 {
        let mut remaining = window;
        let mut counts = 0.;
        for &(dx, dt) in self.forward.iter().rev() {
            if dt >= remaining {
                counts += dx * (remaining / dt);
                break;
            }
            counts += dx;
            remaining -= dt;
        }
        // A continuous time floor limits tiny flicks without treating all
        // sub-window strokes of the same length as equally powerful.
        let t = self.duration.min(window);
        let effective = (SHORT * SHORT + (1. - (SHORT / window).powi(2)) * t * t).sqrt();
        counts.max(0.) / effective
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::tests::reference_aim;
    use crate::settings::TipHardness;

    fn strict_aim() -> Aim {
        Aim {
            stroke_power_mode: StrokePowerMode::Strict,
            ..reference_aim()
        }
    }

    #[test]
    fn strict_power_caps_the_existing_curve_after_all_cue_gains() {
        for cue in CueKind::PLAYABLE {
            let profile = cue.default_profile();
            let limit = crate::settings::CueSpeeds::default().limit(cue, 12.);
            for (ratio, american_speed) in
                [(0.5, 0.5_f32), (1., 1.2), (1.5, 2.4), (2., 4.5), (3., 6.5)]
            {
                let mut s = Stroke::manual(strict_aim(), SnookerFlex::capacity(profile, 0.));
                s.advance(400., 0.2, cue, 1.);
                let full = s.advance(-400., 0.4 / ratio, cue, 1.).unwrap();
                let old = full.launch(cue, profile, reference_aim(), limit);
                assert_eq!(
                    full.launch(cue, profile, strict_aim(), limit).speed_mps,
                    old.speed_mps
                );

                // Hold measured hand speed constant, including on draws shorter
                // than the 56 ms window. The raw gesture is tested separately.
                let mut previous = 0.;
                for fraction in [0.1, 0.2, 0.3, 0.5, 0.8, 1.] {
                    let hit = Contact {
                        drive_draw: full.drive_draw * fraction,
                        ..full
                    };
                    let original = hit.launch(cue, profile, reference_aim(), limit);
                    let strict = hit.launch(cue, profile, strict_aim(), limit);
                    let cap = limit * fraction as f32;
                    assert!((strict.speed_mps - original.speed_mps.min(cap)).abs() < 1e-6);
                    assert!(strict.speed_mps >= previous);
                    assert_eq!(strict.flex, original.flex);
                    assert_eq!(strict.transfer_ratio, original.transfer_ratio);
                    previous = strict.speed_mps;
                    if cue == CueKind::American {
                        assert!((strict.speed_mps - american_speed.min(cap)).abs() < 1e-5);
                    }
                }
            }
        }
    }

    #[test]
    fn strict_power_locks_the_last_drive_across_pauses_and_ignores_tremors() {
        let cue = CueKind::American;
        let speed = |packets: &[(f32, f32)], limit| {
            let mut stroke = Stroke::manual(strict_aim(), 0.);
            let hit = packets
                .iter()
                .find_map(|&(dy, dt)| stroke.advance(dy, dt, cue, 1.))
                .unwrap();
            hit.launch(cue, cue.default_profile(), strict_aim(), limit)
                .speed_mps
        };
        // 22.5 cm pull. A 1.5 mm reversal retains that cap. A second
        // 1.5 mm packet starts a new drive from 18 mm behind the ball.
        let tremor = [(150., 0.2), (-140., 0.02), (1., 0.001), (-11., 0.001)];
        assert!((speed(&tremor, 6.5) - 3.25).abs() < 1e-6);
        let retry = [
            (150., 0.2),
            (-140., 0.02),
            (1., 0.001),
            (1., 0.001),
            (0., 2.),
            (-90., 0.003),
        ];
        assert!((speed(&retry, 6.5) - 0.26).abs() < 1e-6);
        let flick = [(30., 0.1), (0., 3.), (-90., 0.003)];
        assert!((speed(&flick, 6.5) - 0.65).abs() < 1e-6);
        // Even the old minimum speed may not override the draw cap.
        assert!((speed(&flick, 0.1) - 0.01).abs() < 1e-6);
        let brake = [(300., 0.2), (-299., 0.08), (-1., 0.1)];
        assert_eq!(speed(&brake, 6.5), 0.05);
    }

    #[test]
    fn previews_match_full_strokes_for_all_profiles_and_stock_tips_are_counted_once() {
        use TipHardness::*;
        for (cue, expected) in [
            (CueKind::Chinese, [0.5, 1.2, 4.5]),
            (CueKind::Snooker, [0.5, 1.2062222, 4.59]),
            (CueKind::American, [0.5, 1.2, 4.5]),
            (CueKind::Break, [0.485, 1.182, 11.18325]),
            (CueKind::Jump, [0.40395972, 0.98449564, 3.8230414]),
        ] {
            let limit = crate::settings::CueSpeeds::default().limit(cue, 12.);
            let stock = preview_speeds(cue, cue.default_profile(), limit);
            for (actual, expected) in stock.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-6, "{cue:?} {actual}");
            }
            for hardness in CueProfile::MIN..=CueProfile::MAX {
                let mut previous = [0.; 3];
                for tip in [Soft, Medium, Hard] {
                    let profile = CueProfile::new(hardness, tip);
                    let speeds = preview_speeds(cue, profile, limit);
                    for (i, cps) in [500., 1000., 2000.].into_iter().enumerate() {
                        let mut stroke = if cue == CueKind::Snooker {
                            Stroke::manual(reference_aim(), SnookerFlex::capacity(profile, 0.))
                        } else {
                            Stroke::default()
                        };
                        stroke.advance(280., 0.2, cue, 1.);
                        let contact = stroke.advance(-280., 280. / cps, cue, 1.).unwrap();
                        let launch = contact.launch(cue, profile, reference_aim(), limit);
                        assert!((launch.speed_mps - speeds[i]).abs() < 2e-6);
                        assert!(speeds[i] > previous[i]);
                    }
                    previous = speeds;
                }
            }
        }
    }

    #[test]
    fn small_draws_are_safe_and_the_tip_can_reach_contact_in_single_counts() {
        for cue in CueKind::ALL {
            let mut stroke = Stroke::default();
            let min = if cue == CueKind::Break { 5. } else { 6. };
            for dy in [-(min + 2.), min - 1., -(min - 1.)] {
                assert!(stroke.advance(dy, 0.010, cue, 1.).is_none());
            }
            assert_eq!(stroke.gap(), ADDRESS_GAP_M);
            assert!(stroke.advance(min, 0.010, cue, 1.).is_none());
            assert!((stroke.gap() - 0.018).abs() < 1e-6);
            assert!(stroke.advance(-min, 0.010, cue, 1.).is_some());
            assert_eq!(stroke.gap(), 0.);
            let mut stroke = Stroke::default();
            stroke.advance(20., 0.010, cue, 1.);
            let mut prev = stroke.gap();
            for i in 1..=20 {
                let hit = stroke.advance(-1., 0.010, cue, 1.);
                assert_eq!(hit.is_some(), i == 20);
                assert!(stroke.gap() < prev);
                prev = stroke.gap();
            }
            assert_eq!(stroke.gap(), 0.);
        }
    }

    #[test]
    fn splitting_the_same_motion_cannot_change_power() {
        let push = |split: usize| {
            let mut stroke = Stroke::default();
            let cue = CueKind::Chinese;
            stroke.advance(36., 0.009, cue, 1.);
            [6., 6., 6., 18.]
                .into_iter()
                .flat_map(|n| std::iter::repeat_n(n, split))
                .find_map(|n| stroke.advance(-n / split as f32, 0.009 / split as f32, cue, 1.))
                .unwrap()
                .launch(cue, cue.default_profile(), reference_aim(), 6.5)
                .speed_mps
        };
        for split in [2, 3, 9, 18, 36] {
            assert!((push(1) - push(split)).abs() < 1e-5);
        }
    }

    #[test]
    fn travel_gain_is_independent_of_power_and_the_tip_reaches_contact_at_hand_speed() {
        let cue = CueKind::Snooker;
        for gain in [0.25, 0.55, 1., 2.] {
            let aim = Aim {
                stroke_scale: gain,
                ..reference_aim()
            };
            let mut s = Stroke::manual(aim, 0.004);
            s.advance(100., 0.1, cue, gain);
            let draw = 0.150 * gain;
            assert!((s.withdrawal() - draw).abs() < 1e-6);
            s.advance(-99.9, 0.0999, cue, gain);
            assert!((s.gap() - 0.001 * draw).abs() < 1e-7);
            let hit = s.advance(-1., 0.001, cue, gain).unwrap();
            assert!(
                (hit.launch(cue, cue.default_profile(), aim, 6.5).speed_mps - 1.2062222).abs()
                    < 1e-5
            );
            assert!((hit.shaft_mps - gain * 1.5).abs() < 1e-5);
        }
        let mut s = Stroke::default();
        s.advance(50., 0.12, cue, 1.);
        s.advance(-49., 0.02, cue, 1.);
        assert!(s.advance(-1., 0.02, cue, 1.).unwrap().shaft_mps <= 0.07501);
    }

    #[test]
    fn contact_fraction_splits_reports_without_charging_overshoot_or_release_to_the_shot() {
        let frame = StrokeFrame {
            packets: &[30., -20., -20., -12.],
            start: 1,
            count: 6,
            released: true,
            release_phase: 5. / 6.,
        };
        let hit = frame
            .drive(
                &mut Stroke::default(),
                0.060,
                CueKind::Chinese,
                Aim::default(),
            )
            .unwrap();
        assert!((hit.phase - 3.5 / 6.).abs() < 1e-6);
        assert!((hit.drive_time - 0.015).abs() < 1e-6);
        let mut rest = 0.;
        frame.after(hit.phase, |lo, hi, dy| {
            assert!(lo >= hit.phase && hi <= 5. / 6.);
            rest += dy;
        });
        assert!((rest + 22_f32).abs() < 1e-5);
    }

    #[test]
    fn natural_push_is_repeatable_across_integer_reports_and_render_frames() {
        let cue = CueKind::Snooker;
        let aim = reference_aim();
        let mut contacts = vec![];
        // A 120-count push, with arbitrary report phase and sub-count
        // position. Stationary HID reports do not generate motion events.
        for fps in [30., 60., 144., 240.] {
            let frame_ms = 1000. / fps;
            for hz in [125., 500., 1000.] {
                for phase in 0..32 {
                    for offset in [0., 0.25, 0.5, 0.75] {
                        let mut s = Stroke::manual(aim, 0.0045);
                        s.advance(120., 0.2, cue, 1.);
                        let mut count = 0.;
                        let interval = 1000. / hz;
                        let mut next: f64 = interval * (phase as f64 + 0.5) / 32.;
                        for frame in 1..=64 {
                            let mut reports = vec![];
                            while next < frame as f64 * frame_ms {
                                let x = (next + offset).floor();
                                if x > count {
                                    reports.push((count - x) as f32);
                                }
                                count = x;
                                next += interval;
                            }
                            if reports.is_empty() {
                                reports.push(0.);
                            }
                            let dt = frame_ms as f32 * 0.001 / reports.len() as f32;
                            if let Some(hit) = reports
                                .into_iter()
                                .find_map(|dy| s.advance(dy, dt, cue, 1.))
                            {
                                assert_eq!(hit.peak_m, 0.0045);
                                contacts.push(hit);
                                break;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(contacts.len(), 1536);
        let n = contacts.len() as f32;
        for cue in CueKind::ALL {
            for profile in CueProfile::all() {
                let target = preview_speeds(cue, profile, 12.)[1];
                let mut speeds: Vec<_> = contacts
                    .iter()
                    .map(|&hit| {
                        // The reporting and timing are identical for each cue.
                        let draw = 120. * metres_per_count(cue, 1.);
                        Contact {
                            drive_draw: draw,
                            peak_m: if cue == CueKind::Snooker {
                                SnookerFlex::capacity(profile, 0.)
                            } else {
                                0.
                            },
                            ..hit
                        }
                        .launch(cue, profile, aim, 12.)
                        .speed_mps
                    })
                    .collect();
                speeds.sort_by(f32::total_cmp);
                let mean = speeds.iter().sum::<f32>() / n;
                let sigma = (speeds.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n).sqrt();
                if profile == cue.default_profile() {
                    eprintln!(
                        "{cue:?}  mean {mean:.5}  SD {sigma:.5}  range {:.5}..{:.5}",
                        speeds[0],
                        speeds.last().unwrap()
                    );
                }
                assert!(speeds.iter().all(|v| (v - target).abs() <= 0.20));
                assert!(
                    (mean - target).abs() < 0.01 && sigma < 0.05,
                    "{cue:?} {profile:?} {mean} {sigma}"
                );
            }
        }
    }

    #[test]
    fn snooker_calibrated_hand_and_travel_preserve_pressure_across_report_rates() {
        let cue = CueKind::Snooker;
        let aim = Aim {
            natural_cps: 1085.089,
            stroke_scale: 0.55,
            ..default()
        };
        for ratio in [0.5, 1., 1.5, 2., 4.] {
            let target = match ratio {
                0.5 => 0.5,
                1. => 1.2062222,
                1.5 => 2.4355556,
                2. => 4.59,
                _ => 7.5,
            };
            let mut speeds = Vec::new();
            for fps in [30., 60., 144., 240.] {
                for hz in [125., 500., 1000.] {
                    for phase in 0..32 {
                        let mut s = Stroke::manual(aim, 0.0045);
                        let mut at = (phase as f64 + 0.5) / (32. * hz);
                        let mut prev = 0.;
                        let mut hit = None;
                        // Integer packets on a calibrated 200-count stroke.
                        // Include empty render frames and the final overshoot.
                        for frame in 1..=200 {
                            let mut packets = Vec::new();
                            while at < frame as f64 / fps {
                                let hand = at * aim.natural_cps as f64;
                                let y = if hand < 200. {
                                    hand
                                } else {
                                    200. - ratio * (hand - 280.).max(0.)
                                }
                                .round();
                                if y != prev {
                                    packets.push((y - prev) as f32);
                                }
                                prev = y;
                                at += 1. / hz;
                            }
                            if packets.is_empty() {
                                packets.push(0.);
                            }
                            hit = StrokeFrame {
                                packets: &packets,
                                start: 0,
                                count: packets.len(),
                                released: false,
                                release_phase: 1.,
                            }
                            .drive(&mut s, (1. / fps) as f32, cue, aim);
                            if hit.is_some() {
                                break;
                            }
                        }
                        let hit = hit.unwrap();
                        let launch = hit.launch(cue, cue.default_profile(), aim, 7.5);
                        let strict = hit.launch(
                            cue,
                            cue.default_profile(),
                            Aim {
                                stroke_power_mode: StrokePowerMode::Strict,
                                ..aim
                            },
                            7.5,
                        );
                        // 200 counts at 0.55 travel = 16.5 cm of the 45 cm stroke.
                        assert!((strict.speed_mps - launch.speed_mps.min(2.75)).abs() < 1e-5);
                        assert_eq!(launch.flex.peak_m, 0.0045);
                        assert!(
                            launch.speed_mps <= 7.5
                                && launch.flex.gain(cue.default_profile()) <= 1.020001
                        );
                        speeds.push(launch.speed_mps);
                    }
                }
            }
            let mean = speeds.iter().sum::<f32>() / speeds.len() as f32;
            let sd = (speeds.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / speeds.len() as f32)
                .sqrt();
            eprintln!(
                "Local S {ratio}x, n={} mean {mean:.5} SD {sd:.5}",
                speeds.len()
            );
            assert!((mean - target).abs() < 0.015 * target && sd < 0.10 * target);
        }
    }

    #[test]
    fn snooker_rejects_flicks_braking_and_interrupted_drives() {
        let cue = CueKind::Snooker;
        let aim = reference_aim();
        let flex = |push: &[(f32, f32)]| {
            let mut s = Stroke::manual(aim, 0.004);
            s.advance(120., 0.2, cue, 1.);
            let hit = push
                .iter()
                .find_map(|&(dy, dt)| s.advance(dy, dt, cue, 1.))
                .unwrap();
            hit.launch(cue, cue.default_profile(), aim, 7.5).flex
        };
        let normal = flex(&[(-120., 0.060)]);
        let profile = cue.default_profile();
        assert_eq!(normal, flex(&[(0., 50.), (-120., 0.060)]));
        assert_eq!(normal.release, 1.);
        assert_eq!(flex(&[(-120., 0.006)]).gain(profile), 1.);
        assert_eq!(
            flex(&[(-55., 0.035), (-3., 0.020), (-62., 0.005)]).gain(profile),
            1.
        );
        assert_eq!(flex(&[(-118., 0.046), (-2., 0.014)]).gain(profile), 1.);
        let resumed = flex(&[(-90., 0.045), (0., 1.), (-30., 0.015)]);
        assert!(resumed.peak_m < normal.peak_m * 0.2 && resumed.gain(profile) < 1.001);
    }

    #[test]
    fn short_strokes_keep_their_speed_resolution_and_a_pause_sheds_momentum() {
        let cue = CueKind::Snooker;
        let short = |ms: f32| {
            let mut s = Stroke::default();
            s.advance(20., 0.02, cue, 1.);
            s.advance(-20., ms * 0.001, cue, 1.)
                .unwrap()
                .launch(cue, cue.default_profile(), reference_aim(), 6.5)
                .speed_mps
        };
        for (time, expected) in [(40., 0.49), (20., 1.02), (10., 1.74)] {
            assert!((short(time) - expected).abs() < 0.01);
        }
        let mut s = Stroke::default();
        for n in [81., -80., 0., 0.] {
            s.advance(n, 0.02, cue, 1.);
        }
        assert_eq!(
            s.advance(-1., 0.005, cue, 1.)
                .unwrap()
                .launch(cue, cue.default_profile(), reference_aim(), 6.5)
                .speed_mps,
            0.05
        );
    }

    #[test]
    fn power_is_monotone_through_each_anchor_and_smooth_limit() {
        for (x, mps) in [
            (0.25, 0.22),
            (0.5, 0.5),
            (1., 1.2),
            (1.15, 1.41),
            (1.5, 2.4),
            (2., 4.5),
            (3., 7.5),
        ] {
            assert!((response(x) - mps).abs() < 1e-8);
        }
        for cue in CueKind::ALL {
            for profile in CueProfile::all() {
                for limit in [0.03, 0.1, 1.2, 1.21, 3.5, 6.5, 12.] {
                    let mut prev = 0.;
                    // Reach the flat part above 110% of the highest limit
                    // even with the least efficient shaft/tip pair.
                    for n in 0..=7000 {
                        let ratio = n as f64 / 1000.;
                        let flex = if cue == CueKind::Snooker {
                            SnookerFlex::at_contact(
                                SnookerFlex::capacity(profile, 0.),
                                [ratio; 3],
                                0.1,
                            )
                        } else {
                            default()
                        };
                        let v = center_launch(cue, profile, ratio, 0.42, limit, flex).speed_mps;
                        assert!(v >= prev && v <= limit, "{cue:?} {profile:?} {n} {limit}");
                        prev = v;
                    }
                    assert_eq!(prev, limit);
                }
            }
        }
    }
}

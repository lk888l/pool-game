//! Fixed-stride mono transients. Split and measure the adjacent velocity
//! layers once. A loaded snooker stroke also mixes a cached wood response.
use std::{f32::consts::TAU, sync::Arc};

use bevy::prelude::*;
use billiards_domain::CueTipOffset;
use billiards_sim::{Impact, ImpactKind};

use super::{LENGTH, RATE};
use crate::impact::CueImpact;

pub(super) const VARIANTS: usize = 4;
const LAYERS: usize = 3;
const BYTES: usize = LENGTH * 2 * VARIANTS * LAYERS;

#[derive(Clone, Copy)]
enum Material {
    Cue,
    Ball,
    Cushion,
    Cloth,
    Jaw,
    Lip,
    Bed,
    Lining,
    Return,
}

type Recording = &'static [u8; BYTES];

impl Material {
    const ALL: [Self; 9] = [
        Self::Cue,
        Self::Ball,
        Self::Cushion,
        Self::Cloth,
        Self::Jaw,
        Self::Lip,
        Self::Bed,
        Self::Lining,
        Self::Return,
    ];

    fn samples(self) -> Recording {
        match self {
            Self::Cue => include_bytes!("../../../../assets/audio/cue.pcm"),
            Self::Ball => include_bytes!("../../../../assets/audio/ball.pcm"),
            Self::Cushion => include_bytes!("../../../../assets/audio/cushion.pcm"),
            Self::Cloth => include_bytes!("../../../../assets/audio/cloth.pcm"),
            Self::Jaw => include_bytes!("../../../../assets/audio/jaw.pcm"),
            Self::Lip => include_bytes!("../../../../assets/audio/lip.pcm"),
            Self::Bed => include_bytes!("../../../../assets/audio/bed.pcm"),
            Self::Lining => include_bytes!("../../../../assets/audio/lining.pcm"),
            Self::Return => include_bytes!("../../../../assets/audio/return.pcm"),
        }
    }
}

struct Pair {
    frames: Box<[Vec4]>,
    power: Mat4,
}

impl Pair {
    fn new(data: Recording, index: usize) -> Self {
        let mut low = Vec2::ZERO;
        let mut power = Mat4::ZERO;
        let frames = (0..LENGTH)
            .map(|i| {
                let read = |take: usize| {
                    let p = (take * LENGTH + i) * 2;
                    i16::from_le_bytes([data[p], data[p + 1]]) as f32 / 32768.
                };
                let dry = Vec2::new(read(index), read(index + VARIANTS));
                // A complementary split. At unity brightness the original
                // transients sum exactly, including their leading edges.
                low += 0.19 * (dry - low);
                let high = dry - low;
                let v = Vec4::new(low.x, high.x, low.y, high.y);
                power += Mat4::from_cols(v * v.x, v * v.y, v * v.z, v * v.w);
                v
            })
            .collect();
        Self { frames, power }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Voice {
    pair: usize,
    mix: Vec4,
    wood: Vec2,
    wood_start: usize,
    pub gain: Vec2,
}

#[derive(Resource, Clone)]
pub(crate) struct Bank {
    pairs: Arc<[Pair]>,
    wood: Arc<[Vec2]>,
}

// Short, stiff and long, springy ash modes. The slow onset leaves the
// leather attack to the recording. Build once, outside the audio thread.
fn ash_response() -> Arc<[Vec2]> {
    let mut seed = 0xb117_a2d5u32;
    let mut low = 0.;
    (0..LENGTH)
        .map(|i| {
            let t = i as f32 * (1000. / RATE as f32);
            let decay = |ms: f32| (-t / ms).exp();
            let mode = |hz: f32, ms: f32| (TAU * 0.001 * hz * t).sin() * decay(ms);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            low += 0.09 * ((seed >> 8) as f32 / 8388608. - 1. - low);
            let envelope =
                (1. - decay(3.5)) * ((LENGTH - 1 - i) as f32 / (RATE as f32 * 0.012)).min(1.);
            let wood = |base, tail| {
                (0.20 * mode(base, tail)
                    + 0.11 * mode(2.23 * base, tail * 0.68)
                    + 0.06 * mode(3.74 * base, tail * 0.42)
                    + 0.18 * low * decay(tail * 0.54))
                    * envelope
            };
            Vec2::new(wood(371., 24.), wood(281., 40.))
        })
        .collect()
}

impl Default for Bank {
    fn default() -> Self {
        Self {
            pairs: Material::ALL
                .into_iter()
                .flat_map(|material| {
                    (0..VARIANTS * (LAYERS - 1)).map(move |i| Pair::new(material.samples(), i))
                })
                .collect(),
            wood: ash_response(),
        }
    }
}

/// Table coordinates are relative to the cloth. Cue anchors are already
/// world positions. A missing listener (offline mono review) stays centered.
#[derive(Default, Clone, Copy)]
pub(crate) struct Listener {
    pub camera: Option<Transform>,
    pub height: f32,
}

impl Listener {
    fn at(self, source: Vec3) -> (Vec2, f32) {
        let Some(camera) = self.camera else {
            return (Vec2::ONE, 1.);
        };
        let v = source - camera.translation;
        let distance = v.length();
        let side = v.dot(*camera.right()) / distance.max(0.65);
        let pan = 0.56 * side.clamp(-1., 1.);
        let far = (distance - 0.75).clamp(0., 5.);
        let amp = 1. / (1. + 0.13 * far);
        (
            amp * Vec2::new((1. - pan).sqrt(), (1. + pan).sqrt()),
            1. - 0.053 * far,
        )
    }
}

impl Bank {
    pub(super) fn sample(&self, voice: Voice, offset: usize) -> Vec2 {
        let mut sample = self.pairs[voice.pair].frames[offset].dot(voice.mix);
        if offset >= voice.wood_start {
            sample += self.wood[offset - voice.wood_start].dot(voice.wood);
        }
        voice.gain * sample
    }

    fn voice(
        &self,
        material: Material,
        take: u32,
        layer: f32,
        amplitude: f32,
        tone: f32,
        spatial: (Vec2, f32),
    ) -> Voice {
        let layer = layer.clamp(0., 2.);
        let lower = (layer as usize).min(LAYERS - 2);
        let pair = (material as usize * (LAYERS - 1) + lower) * VARIANTS + take as usize % VARIANTS;
        let t = layer - lower as f32;
        let high = tone * spatial.1;
        let mix = Vec4::new(1. - t, (1. - t) * high, t, t * high);
        // Account for phase and spectral overlap, so fading between two
        // different attacks never introduces a dip in the force curve.
        let energy = mix.dot(self.pairs[pair].power * mix);
        let mix = mix * (3.45 / energy.sqrt());
        Voice {
            pair,
            mix,
            wood: Vec2::ZERO,
            wood_start: LENGTH,
            gain: spatial.0 * amplitude,
        }
    }

    pub(crate) fn cue(&self, hit: CueImpact, take: u32, ear: Listener, anchor: Vec3) -> Voice {
        let speed = hit.shot.speed_mps;
        let tip = hit.shot.tip;
        let offset = (tip.side.hypot(tip.height) / CueTipOffset::MAX_RADIUS).min(1.);
        let stiffness = hit.profile.stiffness();
        let hard = (1.9 - hit.profile.tip.contact_time_ms()) / 0.8;
        let force = hit.mean_force_n();
        let bite = force / (force + 240.);
        let small = (10.5 - hit.cue.tip_mm()) / 3.;
        let light = 1. - hit.cue.mass_kg() / billiards_domain::CUE_MASS_KG;
        let tone = 0.37
            + 0.58 * hard
            + 0.38 * stiffness
            + 0.48 * bite
            + 0.21 * small
            + 0.40 * light
            + 0.20 * offset
            - 0.12 * hit.vibration_strength();
        // On ordinary pots the tip is several dB behind the first ball
        // contact. A firm stroke closes the gap, especially on a thin cut.
        let gain = 1.62 * (speed / (speed + 7.)).powf(1.29) * (1. - 0.09 * offset);
        // Reach the middle layer at a normal 2 m/s stroke. Give a gentle
        // nudge its own attack even with a hard tip or a very stiff shaft.
        // Reserve the full top layer for a break, above normal potting speed.
        let layer = if speed < 2. {
            (speed - 0.45) / 1.55
        } else {
            1. + (speed - 2.) / 6.
        };
        let mut voice = self.voice(Material::Cue, take, layer, gain, tone, ear.at(anchor));
        let excitation = hit.flex.excitation();
        if excitation > 0. {
            // Takes and velocity layers have different leading silence.
            voice.wood_start = self.pairs[voice.pair]
                .frames
                .iter()
                .position(|frame| frame.dot(voice.mix) != 0.)
                .unwrap_or(LENGTH);
            // Trade a little of the click for the lower, longer shaft modes.
            // One voice keeps the attack, pan and room timing identical.
            let low = 1. - 0.06 * excitation;
            let high = 1. - 0.18 * excitation;
            voice.mix *= Vec4::new(low, high, low, high);
            voice.wood =
                Vec2::new(stiffness, 1. - stiffness) * (0.55 * excitation * (0.5 + 0.5 * bite));
        }
        voice
    }

    pub(crate) fn contact(&self, hit: &Impact, take: u32, ear: Listener) -> Option<Voice> {
        let j = hit.impulse_ns;
        if j < 0.003 || !j.is_finite() {
            return None;
        }
        let response = |k: f32| j / (j + k);
        let (material, layer, gain, tone) = match hit.kind {
            ImpactKind::Ball(_) => {
                let p = response(0.26);
                (
                    Material::Ball,
                    4. * p - 1.,
                    // Keep glancing contacts below the tip even at the
                    // same cue speed. Full hits retain their original level.
                    1.30 * p.powf(1.05) * (0.68 + 0.64 * p).min(1.),
                    0.77 + 0.45 * p,
                )
            }
            ImpactKind::PocketLining => {
                // A fast pot hits the leather hard enough to dominate the
                // shot. A ball just clearing the shelf may never touch it.
                let p = response(0.30);
                (Material::Lining, 3.5 * p - 0.65, 1.78 * p.powf(1.17), 0.95)
            }
            ImpactKind::ReturnRail => {
                let p = response(0.36);
                (Material::Return, 4. * p - 1., 0.16 * p, 0.90)
            }
            ImpactKind::Cushion | ImpactKind::Jaw | ImpactKind::PocketLip => {
                let v = hit.incoming.xz();
                let out = hit.outgoing.xz();
                let delta = v - out;
                // Straight cushions are axis-aligned. Remove the tangential
                // friction impulse before estimating the incidence angle.
                // On the curved jaw and lip use the measured deflection.
                let n = if hit.kind == ImpactKind::Cushion {
                    if delta.x.abs() > delta.y.abs() {
                        Vec2::X * delta.x.signum()
                    } else {
                        Vec2::Y * delta.y.signum()
                    }
                } else {
                    delta.normalize_or_zero()
                };
                let vn = v.dot(n);
                let (incidence, rebound) = if vn > 0.01 {
                    ((vn / v.length()).min(1.), (-out.dot(n) / vn).clamp(0., 1.))
                } else {
                    // A frozen ball can receive its entire impulse through
                    // another ball after first touching the rubber.
                    (1., 0.7)
                };
                let p = response(0.51);
                let (material, color) = match hit.kind {
                    ImpactKind::Jaw => (Material::Jaw, 1.15),
                    ImpactKind::PocketLip => (Material::Lip, 1.),
                    _ if incidence < 0.28 => (Material::Cloth, 0.90),
                    _ => (Material::Cushion, 0.74),
                };
                let level = if hit.kind == ImpactKind::Cushion {
                    0.56
                } else {
                    0.84
                };
                let gain =
                    level * p.powf(1.12) * (0.53 + 0.47 * incidence) * (0.84 + 0.21 * rebound);
                (
                    material,
                    3.2 * p - 0.48,
                    gain,
                    color * (0.65 + 0.34 * rebound + 0.27 * p),
                )
            }
            ImpactKind::Bed | ImpactKind::RailTop if hit.incoming.y < -0.15 => {
                let p = response(0.39);
                (Material::Bed, 2.6 * p, 0.55 * p, 0.80)
            }
            _ => return None,
        };
        // Derived from the contact itself, independent of frame grouping
        // and of which other events the replay has skipped over.
        let frame = (hit.time_secs() * RATE as f64).round() as u32;
        let other = match &hit.kind {
            ImpactKind::Ball(id) => id.as_str(),
            _ => "",
        };
        let id = hit
            .ball
            .bytes()
            .chain(other.bytes())
            .fold(frame, |a, b| a.rotate_left(5) ^ b as u32);
        let variant = take.wrapping_add(id.wrapping_mul(0x9e37_79b9) >> 16);
        let world = hit.position + Vec3::Y * ear.height;
        Some(self.voice(material, variant, layer, gain, tone, ear.at(world)))
    }
}

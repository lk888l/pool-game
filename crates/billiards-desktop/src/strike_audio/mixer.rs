//! Shared 48 kHz renderer for live play, replay and the capture tools.
use bevy::prelude::*;

use super::{
    LENGTH,
    bank::{Bank, Voice},
};

const POLYPHONY: usize = 48;
const SCHEDULED: usize = 512;
const MS: usize = super::RATE as usize / 1000;
const LOOKAHEAD: usize = 32;
const CEILING: f32 = 0.94;

struct Playing {
    voice: Voice,
    offset: usize,
    attack: f32,
}

/// Four delay lines packed into a single ring. The lengths differ so that
/// successive passes through the room do not reinforce a single pitch.
struct Delay {
    frames: Box<[Vec4]>,
    lengths: [usize; 4],
    index: usize,
}

impl Delay {
    fn new(lengths: [usize; 4]) -> Self {
        let size = lengths.into_iter().max().unwrap().next_power_of_two();
        Self {
            frames: vec![Vec4::ZERO; size].into_boxed_slice(),
            lengths,
            index: 0,
        }
    }

    fn read(&self) -> Vec4 {
        let tap = |i: usize| {
            self.frames[self.index.wrapping_sub(self.lengths[i]) & (self.frames.len() - 1)][i]
        };
        Vec4::new(tap(0), tap(1), tap(2), tap(3))
    }

    fn write(&mut self, input: Vec4) {
        self.frames[self.index] = input;
        self.index = (self.index + 1) & (self.frames.len() - 1);
    }

    fn diffuse(&mut self, input: Vec4) -> Vec4 {
        // All-pass section: scatter the arrival without colouring the source.
        let past = self.read();
        let x = input + past * 0.62;
        self.write(x);
        past - x * 0.62
    }
}

/// A normalized Hadamard matrix redistributes energy between the four paths.
fn scatter(v: Vec4) -> Vec4 {
    let a = v.x + v.y;
    let b = v.x - v.y;
    let c = v.z + v.w;
    let d = v.z - v.w;
    Vec4::new(a + c, b + d, a - c, b - d) * 0.5
}

/// The samples contain the contact and very early reflections. One stereo
/// room for the whole table lets the tail overlap the next contact naturally.
struct Room {
    first: Delay,
    second: Delay,
    walls: Delay,
    filtered: Vec4,
    remaining: usize,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            first: Delay::new([47, 73, 109, 151]),
            second: Delay::new([139, 197, 251, 311]),
            walls: Delay::new([521, 683, 809, 947]),
            filtered: Vec4::ZERO,
            remaining: 0,
        }
    }
}

impl Room {
    fn clear(&mut self) {
        for delay in [&mut self.first, &mut self.second, &mut self.walls] {
            delay.frames.fill(Vec4::ZERO);
        }
        self.filtered = Vec4::ZERO;
        self.remaining = 0;
    }

    fn reflect(&mut self, dry: Vec2) -> Vec2 {
        if dry != Vec2::ZERO {
            self.remaining = super::RATE as usize / 2;
        } else if self.remaining > 1 {
            self.remaining -= 1;
        } else {
            if self.remaining == 1 {
                self.clear();
            }
            return dry;
        }
        let incoming = Vec4::new(dry.x, dry.y, -dry.y, dry.x);
        let spread = self.first.diffuse(incoming);
        let diffuse = self.second.diffuse(scatter(spread));
        self.filtered += (self.walls.read() - self.filtered) * 0.65;
        // Longer paths lose more energy. Low-pass damping on each pass
        // keeps the bright ball click concentrated in the direct sound.
        let gain = Vec4::new(0.84, 0.81, 0.78, 0.75);
        self.walls.write(diffuse + scatter(self.filtered * gain));
        // Keep the direct sound dominant at the table, especially between
        // the tip and the first ball contact on a short shot.
        dry + (self.filtered.xy() + self.filtered.zw()) * 0.19
    }
}

/// The first wave through a tight rack can exceed full scale within a
/// fraction of a millisecond. Turn down the whole wavefront, keeping both
/// channels linked and the shape of each crest intact.
struct Limiter {
    delay: [(Vec2, f32); LOOKAHEAD],
    index: usize,
    gain: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            delay: [(Vec2::ZERO, 1.); LOOKAHEAD],
            index: 0,
            gain: 1.,
        }
    }
}

impl Limiter {
    fn process(&mut self, input: Vec2) -> Vec2 {
        // Recover over about 4 ms. Plan a short ramp into any new peak
        // across the buffered 2/3 ms. Overlapping ramps take the lower gain.
        self.gain = if self.gain > 0.99999 {
            1.
        } else {
            self.gain + (1. - self.gain) * 0.005
        };
        let peak = input.abs().max_element();
        if peak * self.gain > CEILING {
            self.gain = CEILING / peak;
            let step = (1. - self.gain) / LOOKAHEAD as f32;
            for i in 1..LOOKAHEAD {
                let slot = (self.index + LOOKAHEAD - i) % LOOKAHEAD;
                let (_, gain) = &mut self.delay[slot];
                *gain = gain.min(self.gain + i as f32 * step);
            }
        }
        let (frame, gain) = std::mem::replace(&mut self.delay[self.index], (input, self.gain));
        self.index = (self.index + 1) % LOOKAHEAD;
        frame * gain
    }
}

pub(crate) struct Mixer {
    /// Absolute sample frame of the next stereo pair.
    pub cursor: u64,
    pending: Vec<(u64, Voice)>,
    playing: Vec<Playing>,
    pressure: f32,
    room: Room,
    limiter: Limiter,
}

impl Default for Mixer {
    fn default() -> Self {
        Self {
            cursor: 0,
            pending: Vec::with_capacity(SCHEDULED),
            playing: Vec::with_capacity(POLYPHONY),
            pressure: 0.,
            room: Room::default(),
            limiter: Limiter::default(),
        }
    }
}

impl Mixer {
    pub fn clear(&mut self) {
        self.pending.clear();
        self.playing.clear();
        self.pressure = 0.;
        self.room.clear();
        self.limiter = Limiter::default();
    }

    pub fn schedule(&mut self, at: u64, voice: Voice) {
        // A rail can finish compressing after a later ball contact has
        // already been reported. Sort by first touch, also across batches.
        if self.pending.len() < SCHEDULED {
            let i = self.pending.partition_point(|(time, _)| *time > at);
            self.pending.insert(i, (at, voice));
        }
    }

    fn start(&mut self, mut voice: Voice) {
        // In a tight rack the wavefronts add coherently. The softer, more
        // diffuse bodies need much less attenuation than those first peaks.
        let weight = voice.gain.length_squared() * 0.5;
        let body = 1. + 0.025 * self.pressure;
        let attack = body / (1. + self.pressure);
        voice.gain /= body;
        self.pressure += weight;
        if self.playing.len() == POLYPHONY {
            // Steal a quiet tail first. All storage stays bounded on the
            // audio thread, even for a tightly racked opening shot.
            let (i, _) = self
                .playing
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| {
                    (p.voice.gain.length_squared() / (1. + p.offset as f32)).to_bits()
                })
                .unwrap();
            self.playing.swap_remove(i);
        }
        self.playing.push(Playing {
            voice,
            offset: 0,
            attack,
        });
    }

    pub fn next(&mut self, bank: &Bank) -> Vec2 {
        while self
            .pending
            .last()
            .is_some_and(|(time, _)| *time <= self.cursor)
        {
            let (_, voice) = self.pending.pop().unwrap();
            self.start(voice);
        }
        self.cursor += 1;
        if self.playing.is_empty() && self.room.remaining == 0 {
            return Vec2::ZERO;
        }
        self.pressure = if self.pressure > 1e-6 {
            self.pressure * 0.988
        } else {
            0.
        };
        let mut dry = Vec2::ZERO;
        self.playing.retain_mut(|p| {
            let mut sample = bank.sample(p.voice, p.offset);
            // Let the tail through over 1–3 ms, after the resin click.
            if p.offset < 3 * MS && p.attack < 1. {
                let t = p.offset.saturating_sub(MS) as f32 / (2 * MS) as f32;
                sample *= p.attack + t * (1. - p.attack);
            }
            dry += sample;
            p.offset += 1;
            p.offset < LENGTH
        });
        let out = self.room.reflect(dry);
        if self.room.remaining == 0 {
            // Discard the sub-audible end of the room with the delay line.
            self.limiter = Limiter::default();
            return Vec2::ZERO;
        }
        self.limiter.process(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_passes_quiet_samples_unchanged_and_links_both_channels_on_peaks() {
        let mut limiter = Limiter::default();
        let dry = Vec2::new(0.42, -0.21);
        for _ in 0..LOOKAHEAD {
            assert_eq!(limiter.process(dry), Vec2::ZERO);
        }
        assert_eq!(limiter.process(dry), dry);

        let hot = Vec2::new(-0.5, 2.);
        assert_eq!(limiter.process(hot), dry);
        let mut last = dry.x;
        for _ in 1..LOOKAHEAD {
            let v = limiter.process(dry);
            assert!(v.x < last && last - v.x < 0.01);
            assert_eq!(v.y, -0.5 * v.x);
            last = v.x;
        }
        assert_eq!(limiter.process(dry), hot * (CEILING / 2.));
        last = dry.x * (CEILING / 2.);
        for _ in 0..3000 {
            let v = limiter.process(dry);
            assert!(v.x >= last && v.x <= dry.x);
            last = v.x;
        }
        assert_eq!(limiter.process(dry), dry);
    }
}

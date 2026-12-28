//! A single stereo stream. Render frames deliver completed physics events;
//! the output clock places their attacks at the original contact times.
mod bank;
mod mixer;

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bevy::{
    audio::{AddAudioSource, ChannelCount, SampleRate, Source},
    prelude::*,
};
use billiards_game::Session;
use billiards_sim::HZ;
use crossbeam_queue::ArrayQueue;

use crate::{
    impact::CueImpact,
    replay::{Replay, TableImpact},
    settings::Settings,
};

use bank::Voice;
pub(crate) use bank::{Bank, Listener};
pub(crate) use mixer::Mixer;

const RATE: u32 = 48_000;
const LENGTH: usize = RATE as usize * 110 / 1000;
const POLL_FRAMES: u64 = 32;

pub struct StrikeAudioPlugin;

impl Plugin for StrikeAudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Bank>()
            .init_resource::<Output>()
            .add_audio_source::<StrikeSound>()
            .add_systems(Startup, connect)
            .add_systems(Update, play.after(crate::scene::update_view))
            .add_systems(Last, remove_unplayed);
    }
}

enum Command {
    Clear,
    Volume(f32),
    Trigger(u64, Voice),
}

struct Bus {
    clock: AtomicU64,
    queue: ArrayQueue<Command>,
}

#[derive(Resource, Clone)]
struct Output(Arc<Bus>);

impl Default for Output {
    fn default() -> Self {
        Self(Arc::new(Bus {
            clock: AtomicU64::new(0),
            queue: ArrayQueue::new(1024),
        }))
    }
}

#[derive(Asset, TypePath, Clone)]
struct StrikeSound {
    bank: Bank,
    output: Output,
}

fn connect(
    mut commands: Commands,
    mut audio: ResMut<Assets<StrikeSound>>,
    bank: Res<Bank>,
    output: Res<Output>,
) {
    let stream = StrikeSound {
        bank: bank.clone(),
        output: output.clone(),
    };
    commands.spawn((AudioPlayer(audio.add(stream)), PlaybackSettings::ONCE));
}

// The asset is available immediately. With no output device, PostUpdate
// cannot attach a sink. Retire the sole player without queuing more audio.
fn remove_unplayed(
    mut commands: Commands,
    unplayed: Query<Entity, (With<AudioPlayer<StrikeSound>>, Without<AudioSink>)>,
) {
    for entity in &unplayed {
        commands.entity(entity).despawn();
        commands.remove_resource::<Output>();
    }
}

struct Samples {
    sound: StrikeSound,
    mixer: Mixer,
    right: Option<f32>,
    volume: f32,
}

impl Decodable for StrikeSound {
    type Decoder = Samples;
    fn decoder(&self) -> Samples {
        Samples {
            sound: self.clone(),
            mixer: Mixer::default(),
            right: None,
            volume: 0.,
        }
    }
}

impl Iterator for Samples {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if let Some(right) = self.right.take() {
            return Some(right);
        }
        if self.mixer.cursor.is_multiple_of(POLL_FRAMES) {
            let bus = &self.sound.output.0;
            bus.clock.store(self.mixer.cursor, Ordering::Relaxed);
            while let Some(cmd) = bus.queue.pop() {
                match cmd {
                    Command::Clear => self.mixer.clear(),
                    Command::Volume(volume) => self.volume = volume,
                    Command::Trigger(at, voice) => self.mixer.schedule(at, voice),
                }
            }
        }
        let frame = self.mixer.next(&self.sound.bank) * self.volume;
        self.right = Some(frame.y);
        Some(frame.x)
    }
}

impl Source for Samples {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Shot {
    generation: u64,
    take: u32,
    replaying: bool,
}

#[derive(Default)]
struct Timeline {
    shot: Option<Shot>,
    time: f64,
    speed: f64,
    origin: i64,
    volume: f32,
    batch: Vec<(f64, Voice)>,
}

impl Timeline {
    fn frame(&self, seconds: f64) -> i64 {
        self.origin + (seconds * RATE as f64 / self.speed).round() as i64
    }

    fn sync(&mut self, shot: Shot, now: f64, speed: f64, dt: f64, cursor: u64) -> bool {
        let changed = self.shot != Some(shot);
        if !changed && self.speed != speed {
            // Pivot the clock at the last played boundary. Transients
            // already queued keep their pitch and original spacing.
            let last = self.frame(self.time);
            self.speed = speed;
            self.origin += last - self.frame(self.time);
        }
        self.shot = Some(shot);
        self.time = now;
        self.speed = speed;
        // Allow rubber to decompress before the integrated impulse arrives.
        // Four ticks include the fixed-step remainder and the queue poll.
        // Replay already knows the final impulse at the first touch.
        let ticks = if shot.replaying { 1. } else { 4. };
        let lead = (dt.clamp(1. / 120., 0.25) + ticks / HZ) * RATE as f64;
        let ahead = self.frame(now) - cursor as i64;
        if changed || ahead < 0 || ahead > (lead + 0.050 * RATE as f64) as i64 {
            self.origin += lead.round() as i64 - ahead;
        }
        changed
    }

    fn stop(&mut self, bus: &Bus) {
        if self.shot.take().is_some() {
            bus.queue.force_push(Command::Clear);
        }
    }

    fn submit(&mut self, bus: &Bus) {
        let Some(first) = self.batch.iter().map(|(time, _)| self.frame(*time)).min() else {
            return;
        };
        // A frame hitch can exceed the normal lookahead. Move that entire
        // interval together so a late double kiss still has two attacks.
        let earliest = bus.clock.load(Ordering::Relaxed) + 2 * POLL_FRAMES;
        self.origin += (earliest as i64 - first).max(0);
        for &(time, voice) in &self.batch {
            let _ = bus
                .queue
                .push(Command::Trigger(self.frame(time) as u64, voice));
        }
        self.batch.clear();
    }
}

fn play(
    (mut strikes, mut contacts): (MessageReader<CueImpact>, MessageReader<TableImpact>),
    (time, fixed): (Res<Time>, Res<Time<Fixed>>),
    (session, settings, replay): (Res<Session>, Res<Settings>, Res<Replay>),
    camera: Query<&Transform, With<Camera3d>>,
    bank: Res<Bank>,
    output: Option<Res<Output>>,
    mut timeline: Local<Timeline>,
) {
    let Some(output) = output else {
        strikes.clear();
        contacts.clear();
        return;
    };
    let bus = &output.0;
    let volume = settings.aim().strike_volume;
    if volume != timeline.volume {
        timeline.volume = volume;
        bus.queue.force_push(Command::Volume(volume));
    }
    let active = replay.active();
    let clip = active.map(|(clip, _)| clip).or(replay.clip.as_ref());
    let Some(clip) = clip.filter(|_| volume > 0. && !session.reset_pending()) else {
        timeline.stop(bus);
        strikes.clear();
        contacts.clear();
        return;
    };
    let (now, speed) = if let Some((_, player)) = active {
        // A pause, seek or jump changes the playhead without crossing
        // contacts. Discard any buffered portion of the previous interval.
        if !player.advancing() {
            timeline.stop(bus);
            strikes.clear();
            contacts.clear();
            return;
        }
        (player.time - clip.strike_time(), player.speed)
    } else {
        (clip.elapsed() + fixed.overstep().as_secs_f64(), 1.)
    };
    let take = clip.audio_take;
    let shot = Shot {
        generation: session.generation(),
        take,
        replaying: active.is_some(),
    };
    let cursor = bus.clock.load(Ordering::Relaxed);
    if timeline.sync(shot, now, speed, time.delta_secs_f64(), cursor) {
        bus.queue.force_push(Command::Clear);
    }
    let listener = Listener {
        camera: camera.single().ok().copied(),
        height: session.setup().table.height_m,
    };
    for &strike in strikes.read() {
        timeline
            .batch
            .push((0., bank.cue(strike, take, listener, clip.anchor)));
    }
    for TableImpact(hit) in contacts.read() {
        if let Some(voice) = bank.contact(hit, take, listener) {
            timeline.batch.push((hit.time_secs(), voice));
        }
    }
    timeline.submit(bus);
}

#[cfg(test)]
mod tests;

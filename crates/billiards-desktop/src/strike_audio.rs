//! A short, original cue impact. All oscillators, filtered noise and early
//! reflections are rendered once. The audio thread just mixes four PCM layers.
use std::{f32::consts::TAU, sync::Arc, time::Duration};

use bevy::{
    audio::{AddAudioSource, ChannelCount, SampleRate, Source, Volume},
    prelude::*,
};
use billiards_domain::CueTipOffset;

use crate::{impact::CueImpact, settings::Settings};

pub struct StrikeAudioPlugin;

impl Plugin for StrikeAudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<StrikeBank>()
            .add_audio_source::<StrikeSound>()
            .add_systems(Update, play);
    }
}

const RATE: u32 = 48_000;
const LENGTH: usize = RATE as usize * 110 / 1000;

#[derive(Resource)]
pub(crate) struct StrikeBank(Arc<[Vec4]>);

impl Default for StrikeBank {
    fn default() -> Self {
        let mut pcm = Vec::with_capacity(LENGTH);
        let mut seed = 0xb117_a2d5u32;
        let (mut low, mut mid, mut high) = (0., 0., 0.);
        for i in 0..LENGTH {
            // Use milliseconds for the short contact and the wood's decay.
            let t = i as f32 * (1000. / RATE as f32);
            let decay = |ms: f32| (-t / ms).exp();
            let mode = |hz: f32, ms: f32| (TAU * 0.001 * hz * t).sin() * decay(ms);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (seed >> 8) as f32 / 8388608. - 1.;
            high += 0.68 * (noise - high);
            mid += 0.30 * (noise - mid);
            low += 0.09 * (noise - low);

            // Leather compression, the ferrule's click, off-axis vibration
            // and chalk, and the hard tip transient respectively.
            let body = 0.37 * mode(335., 5.4)
                + 0.26 * mode(704., 6.7)
                + 0.21 * mode(1031., 3.7)
                + 0.14 * mode(1768., 2.4)
                + 0.11 * mode(216., 12.)
                + 0.55 * low * decay(5.);
            let click = 0.28 * mode(2365., 2.3)
                + 0.19 * mode(3740., 1.3)
                + 0.16 * mode(1281., 5.6)
                + 0.78 * (mid - low) * decay(2.6);
            let edge = 0.13 * mode(512., 10.1)
                + 0.09 * mode(1515., 7.1)
                + 0.38 * (high - mid) * decay(4.9);
            let hard = 0.23 * mode(2985., 2.1)
                + 0.16 * mode(5560., 1.3)
                + 0.56 * (high - low) * decay(1.7);
            let envelope = (1. - decay(0.055)) * ((110. - t) / 12.).min(1.);
            pcm.push(Vec4::new(body, click, edge, hard) * envelope);
        }
        // Faint early returns give a little space without a long reverb tail.
        for i in (0..LENGTH).rev() {
            for (delay, gain) in [(173, 0.105), (357, -0.075), (638, 0.052), (1092, 0.028)] {
                if i >= delay {
                    let bounce = pcm[i - delay];
                    pcm[i] += gain * bounce;
                }
            }
        }
        Self(pcm.into())
    }
}

impl StrikeBank {
    pub(crate) fn sound(&self, impact: CueImpact) -> StrikeSound {
        let speed = impact.shot.speed_mps;
        let tip = impact.shot.tip;
        let offset = (tip.side.hypot(tip.height) / CueTipOffset::MAX_RADIUS).min(1.);
        let power = (speed / (speed + 3.)).sqrt();
        let force = impact.mean_force_n();
        let brightness = force / (force + 220.);
        let stiffness = impact.profile.stiffness();
        let hardness = (1.9 - impact.profile.tip.contact_time_ms()) / 0.8;
        // At a given ball speed a short contact brings out the high transient.
        // A springier shaft leaves more of the lower, longer wood modes.
        // Reserve peak headroom when click and hard-tip transients coincide.
        let gain = 0.74 * power * (1. - 0.14 * hardness * stiffness);
        let mix = Vec4::new(
            1.12 - 0.16 * offset - 0.18 * stiffness - 0.10 * hardness,
            (0.14 + brightness * 1.10) * (0.52 + 0.56 * stiffness + 0.40 * hardness),
            offset * (0.50 + 0.45 * power) + 0.14 * impact.vibration_strength(),
            hardness.powi(2) * (0.35 + 0.55 * brightness),
        ) * gain;
        StrikeSound {
            samples: self.0.clone(),
            mix,
        }
    }
}

#[derive(Asset, TypePath, Clone)]
pub(crate) struct StrikeSound {
    samples: Arc<[Vec4]>,
    mix: Vec4,
}

pub(crate) struct Samples {
    sound: StrikeSound,
    index: usize,
}

impl Decodable for StrikeSound {
    type Decoder = Samples;

    fn decoder(&self) -> Samples {
        Samples {
            sound: self.clone(),
            index: 0,
        }
    }
}

impl Iterator for Samples {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let frame = self.sound.samples.get(self.index)?;
        self.index += 1;
        Some(frame.dot(self.sound.mix))
    }
}

impl Source for Samples {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.sound.samples.len() - self.index)
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(1).unwrap()
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(
            self.sound.samples.len() as f64 / RATE as f64,
        ))
    }
}

fn play(
    mut commands: Commands,
    mut impacts: MessageReader<CueImpact>,
    bank: Res<StrikeBank>,
    settings: Res<Settings>,
    mut sounds: ResMut<Assets<StrikeSound>>,
    unplayed: Query<Entity, (With<AudioPlayer<StrikeSound>>, Without<AudioSink>)>,
) {
    // The source is immediately available. If the previous PostUpdate could
    // not attach a sink (no output device), don't accumulate queued players.
    for entity in &unplayed {
        commands.entity(entity).despawn();
    }
    let volume = settings.aim().strike_volume;
    for &impact in impacts.read() {
        if volume > 0. {
            commands.spawn((
                AudioPlayer(sounds.add(bank.sound(impact))),
                PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{CueKind, CueProfile, TipHardness};
    use billiards_domain::{Point, ShotCommand};

    fn impact(speed: f32, side: f32, cue: CueKind) -> CueImpact {
        let mut shot = ShotCommand::centered(Point::new(1., 0.), speed);
        shot.tip.side = side;
        CueImpact::new(shot, cue, cue.default_profile(), 0.165, 1.)
    }

    #[test]
    fn cached_layers_produce_distinct_finite_unclipped_strikes() {
        let bank = StrikeBank::default();
        let render = |v, side, cue| {
            let sound = bank.sound(impact(v, side, cue));
            assert!(Arc::ptr_eq(&sound.samples, &bank.0));
            let pcm: Vec<_> = sound.decoder().collect();
            assert_eq!(pcm.len(), LENGTH);
            assert_eq!(pcm[0], 0.);
            assert!(pcm[LENGTH - 1].abs() < 0.001);
            pcm
        };
        for cue in [CueKind::Chinese, CueKind::Break] {
            for side in [0., 0.25, 0.5] {
                let mut last = 0.;
                for speed in [0.05, 0.22, 0.50, 1.2, 2.4, 4.5, 6.5, 11., 12., 100.] {
                    let pcm = render(speed, side, cue);
                    let peak = pcm.iter().map(|x| x.abs()).fold(0_f32, f32::max);
                    let energy = pcm.iter().map(|x| x * x).sum::<f32>();
                    eprintln!("{cue:?} {side} {speed} m/s  peak {peak:.3}  energy {energy:.3}");
                    assert!(energy.is_finite() && energy > last && peak < 1.);
                    last = energy;
                }
            }
        }
        let center = render(2., 0., CueKind::Chinese);
        assert_ne!(center, render(2., 0.5, CueKind::Chinese));
        assert_ne!(center, render(2., 0., CueKind::Break));
    }

    #[test]
    fn shaft_and_tip_change_the_spectrum_at_fixed_speed_and_keep_peak_headroom() {
        let bank = StrikeBank::default();
        let mut previous = [0.; 3];
        for hardness in CueProfile::MIN..=CueProfile::MAX {
            let mut softer_tip = 0.;
            for (i, tip) in TipHardness::ALL.into_iter().enumerate() {
                let profile = CueProfile { hardness, tip };
                let render = |speed, side| {
                    let shot = impact(speed, side, CueKind::Chinese);
                    bank.sound(CueImpact { profile, ..shot }).decoder()
                };
                let pcm: Vec<_> = render(2., 0.).collect();
                // Normalized first-difference energy tracks high-frequency
                // content independently of overall volume.
                let energy: f32 = pcm.iter().map(|x| x * x).sum();
                let bright = pcm.windows(2).map(|x| (x[1] - x[0]).powi(2)).sum::<f32>() / energy;
                assert!(
                    bright > previous[i] && bright > softer_tip,
                    "{profile:?} {bright}"
                );
                previous[i] = bright;
                softer_tip = bright;
                for side in [0., 0.5] {
                    for speed in [0.05, 2., 12., 1000.] {
                        assert!(
                            render(speed, side).all(|s| s.abs() < 1.),
                            "{profile:?} {speed} {side}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_output_device_does_not_leave_players_queued_and_zero_volume_is_silent() {
        let path = std::env::temp_dir().join(format!("pool-audio-{}.ron", std::process::id()));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<CueImpact>()
            .init_resource::<StrikeBank>()
            .init_resource::<Assets<StrikeSound>>()
            .insert_resource(Settings::load(&path))
            .add_systems(Update, play);
        let hit = impact(1.2, 0., CueKind::Chinese);
        let mut players = app
            .world_mut()
            .query::<(&AudioPlayer<StrikeSound>, &PlaybackSettings)>();
        app.world_mut().write_message(hit);
        app.update();
        assert_eq!(
            players.single(app.world()).unwrap().1.volume.to_linear(),
            0.65
        );
        app.update();
        assert_eq!(players.iter(app.world()).count(), 0);
        let file = path.with_extension("player.ron");
        std::fs::write(&file, "(aim: (strike_volume: 0.0))").unwrap();
        app.insert_resource(Settings::load(&path));
        std::fs::remove_file(file).unwrap();
        app.world_mut().write_message(hit);
        app.update();
        assert_eq!(players.iter(app.world()).count(), 0);
    }
}

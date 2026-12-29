//! Short sounds for what happens around a call.

use std::{f32::consts::TAU, time::Duration};

use callio_voice::SAMPLE_RATE;

/// How long a note rings, in samples: 350 ms.
const RING: usize = SAMPLE_RATE as usize * 7 / 20;

/// One family of soft bells. Rising notes begin something and falling ones end it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sound {
    /// Tries the output.
    Test,
    /// This client is in the room.
    Entered,
    /// This client is no longer in the room.
    Left,
    /// Someone else came.
    Joined,
    /// Someone else went.
    Departed,
    /// The microphone or the sound was turned on.
    On,
    /// The microphone or the sound was turned off.
    Off,
    /// The user speaks but is muted.
    Unheard,
    /// The connection broke during a call.
    Lost,
    /// The call goes on.
    Restored,
}

impl Sound {
    /// Pitches in hertz, milliseconds from one to the next, and loudness.
    fn score(self) -> (&'static [f32], usize, f32) {
        match self {
            Self::Test => (&[523.25, 783.99], 300, 0.25),
            Self::Entered => (&[523.25, 659.26, 783.99], 80, 0.14),
            Self::Left => (&[783.99, 659.26, 523.25], 80, 0.14),
            Self::Joined => (&[659.26, 880.0], 90, 0.1),
            Self::Departed => (&[880.0, 659.26], 90, 0.1),
            Self::On => (&[987.77], 0, 0.08),
            Self::Off => (&[659.26], 0, 0.08),
            Self::Unheard => (&[783.99, 783.99], 140, 0.14),
            Self::Lost => (&[440.0, 349.23], 160, 0.14),
            Self::Restored => (&[440.0, 659.26], 120, 0.14),
        }
    }

    /// Samples from one note to the next.
    fn gap(self) -> usize {
        self.score().1 * SAMPLE_RATE as usize / 1_000
    }

    fn length(self) -> usize {
        self.gap() * (self.score().0.len() - 1) + RING
    }

    fn sample(self, at: usize) -> f32 {
        let (pitches, _, loudness) = self.score();
        let starts = (0..).step_by(self.gap().max(1));
        let notes = pitches.iter().zip(starts);
        let notes = notes.filter_map(|(pitch, start)| Some(note(*pitch, at.checked_sub(start)?)));
        loudness * notes.sum::<f32>()
    }
}

/// A bell that starts within 5 ms and fades out to nothing, so that nothing clicks.
#[expect(clippy::cast_precision_loss, reason = "positions stay under a second")]
fn note(pitch: f32, at: usize) -> f32 {
    if at >= RING {
        return 0.0;
    }
    let time = at as f32 / SAMPLE_RATE as f32;
    let fade = 1.0 - at as f32 / RING as f32;
    let envelope = (time / 0.005).min(1.0) * (-12.0 * time).exp() * fade;
    let phase = time * pitch * TAU;
    // The octave lets small phone speakers carry it.
    envelope * (phase.sin() + 0.25 * (2.0 * phase).sin()) / 1.25
}

/// An effect that plays.
struct Running {
    samples: Vec<f32>,
    /// The account that plays it, `None` for the user's own.
    user: Option<u32>,
    volume: f32,
    /// Samples played so far.
    at: usize,
}

/// Effects at once. More are only noise.
const EFFECTS: usize = 6;

/// Plays sounds over the voices.
#[derive(Default)]
pub(crate) struct Player {
    /// Each with the samples played so far.
    playing: Vec<(Sound, usize)>,
    effects: Vec<Running>,
}

impl Player {
    /// Starts a sound. One that already plays is enough when several people come at once.
    pub(crate) fn play(&mut self, sound: Sound) {
        if self.playing.iter().all(|(playing, _)| *playing != sound) {
            self.playing.push((sound, 0));
        }
    }

    pub(crate) fn clear(&mut self) {
        self.playing.clear();
        self.effects.clear();
    }

    /// Starts an effect. It takes the place of the oldest one when there are many.
    pub(crate) fn play_effect(&mut self, samples: Vec<f32>, user: Option<u32>, volume: f32) {
        if self.effects.len() == EFFECTS {
            self.effects.remove(0);
        }
        self.effects.push(Running {
            samples,
            user,
            volume,
            at: 0,
        });
    }

    /// Changes how loud the effects of an account are, those that already play too.
    pub(crate) fn set_volume(&mut self, user: u32, volume: f32) {
        for effect in self.effects.iter_mut().filter(|e| e.user == Some(user)) {
            effect.volume = volume;
        }
    }

    pub(crate) fn end_effects(&mut self) {
        self.effects.clear();
    }

    /// Adds the next part of the effects to an interleaved stereo frame.
    pub(crate) fn add_effects_to(&mut self, frame: &mut [f32], volume: f32) {
        let pairs = frame.as_chunks_mut::<2>().0;
        for effect in &mut self.effects {
            let volume = volume.clamp(0.0, 2.0) * effect.volume;
            for (pair, sample) in pairs.iter_mut().zip(&effect.samples[effect.at..]) {
                for channel in pair {
                    *channel = (*channel + volume * sample).clamp(-1.0, 1.0);
                }
            }
            effect.at = (effect.at + pairs.len()).min(effect.samples.len());
        }
        self.effects.retain(|e| e.at < e.samples.len());
    }

    /// Until the last sound ends. Effects belong to a room and end with it.
    pub(crate) fn remaining(&self) -> Duration {
        let left = self.playing.iter().map(|(sound, at)| sound.length() - at);
        let samples = left.max().unwrap_or(0) as u64;
        Duration::from_millis(samples * 1_000 / u64::from(SAMPLE_RATE))
    }

    /// Adds the next part to an interleaved stereo frame.
    pub(crate) fn add_to(&mut self, frame: &mut [f32], volume: f32) {
        let volume = volume.clamp(0.0, 2.0);
        let pairs = frame.as_chunks_mut::<2>().0;
        for (sound, at) in &mut self.playing {
            for (pair, at) in pairs.iter_mut().zip(*at..) {
                let sample = volume * sound.sample(at);
                for channel in pair {
                    *channel = (*channel + sample).clamp(-1.0, 1.0);
                }
            }
            *at += pairs.len();
        }
        self.playing.retain(|(sound, at)| *at < sound.length());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Sound; 10] = [
        Sound::Test,
        Sound::Entered,
        Sound::Left,
        Sound::Joined,
        Sound::Departed,
        Sound::On,
        Sound::Off,
        Sound::Unheard,
        Sound::Lost,
        Sound::Restored,
    ];

    fn render(player: &mut Player) -> Vec<f32> {
        let mut played = Vec::new();
        while !player.remaining().is_zero() {
            let mut frame = [0.0; 960];
            player.add_to(&mut frame, 1.0);
            played.extend(frame.as_chunks::<2>().0.iter().map(|pair| pair[0]));
        }
        played
    }

    #[test]
    fn sounds_are_short_quiet_and_do_not_click() {
        for sound in ALL {
            let mut player = Player::default();
            player.play(sound);
            let played = render(&mut player);
            let peak = played.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            assert!((0.04..0.26).contains(&peak), "{sound:?} peaks at {peak}");
            assert!(played.len() < SAMPLE_RATE as usize * 7 / 10, "{sound:?}");
            assert!(played[0].abs() < 0.001, "{sound:?} starts silent");
            assert!(
                played.last().unwrap().abs() < 0.001,
                "{sound:?} ends silent"
            );
            let step = played.windows(2).map(|w| (w[1] - w[0]).abs());
            let step = step.fold(0.0, f32::max);
            assert!(step < 0.03, "{sound:?} jumps by {step}");
        }
    }

    #[test]
    fn a_volume_also_changes_effects_that_already_play() {
        let mut player = Player::default();
        player.play_effect(vec![0.25; 960], Some(7), 1.0);
        player.play_effect(vec![0.5; 960], None, 1.0);
        let mut next = || {
            let mut frame = [0.0; 480];
            player.add_effects_to(&mut frame, 1.0);
            player.set_volume(7, 0.0);
            frame[0]
        };
        assert_eq!((next(), next()), (0.75, 0.5));
    }

    #[test]
    fn a_sound_that_plays_is_not_doubled() {
        let mut once = Player::default();
        once.play(Sound::Joined);
        let mut twice = Player::default();
        twice.play(Sound::Joined);
        twice.play(Sound::Joined);
        assert_eq!(render(&mut once), render(&mut twice));
    }
}

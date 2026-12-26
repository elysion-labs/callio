//! What everyone in a room hears when someone begins, changes or ends what they play to
//! it. Like effects, every client makes these sounds itself.

use fastrand::Rng;

use crate::synth::{Clip, Filter, Wave, between, fading, held, noise};

/// What happens to the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cue {
    /// The needle goes down and the record gets up to speed.
    Begin,
    /// A scratch, and something else plays.
    Change,
    /// The record slows down until it stands.
    End,
}

/// A chord that sounds open, in hertz.
const CHORD: [f32; 3] = [523.25, 783.99, 987.77];

impl Cue {
    /// The whole sound in mono at the rate of the voices.
    pub(crate) fn samples(self) -> Vec<f32> {
        // Always the same sound.
        let mut random = Rng::with_seed(7);
        let mut clip = Clip::default();
        match self {
            Self::Begin => {
                needle(&mut clip, &mut random, 0.0);
                turn(&mut clip, 0.1, 0.5, |t| 1.0 - fading(t, 0.09));
                for (at, pitch) in [(0.42, CHORD[1]), (0.52, CHORD[2]), (0.62, 1_567.98)] {
                    pluck(&mut clip, at, pitch);
                }
            }
            Self::Change => {
                scratch(&mut clip, &mut random, 0.0, 0.1, (500.0, 2_600.0));
                scratch(&mut clip, &mut random, 0.12, 0.13, (2_800.0, 600.0));
                pluck(&mut clip, 0.27, CHORD[1]);
                pluck(&mut clip, 0.35, 1_174.66);
            }
            Self::End => {
                pluck(&mut clip, 0.0, CHORD[2]);
                turn(&mut clip, 0.0, 0.85, |t| (1.0 - t / 0.85).powf(1.4));
                needle(&mut clip, &mut random, 0.86);
            }
        }
        clip.in_hall(0.5, 0.2).finished()
    }
}

/// The needle touches the record.
fn needle(clip: &mut Clip, random: &mut Rng, at: f32) {
    let (mut body, mut dust) = (Wave::default(), Filter::default());
    clip.add(at, 0.12, |t| {
        let thump = body.sine(70.0 + 90.0 * fading(t, 0.01)) * fading(t, 0.03);
        let dust = dust.around(noise(random), 3_200.0, 1.2) * fading(t, 0.012);
        (t / 0.001).min(1.0) * (0.9 * thump + 0.5 * dust)
    });
    // Some crackle after it.
    for _ in 0..5 {
        let (at, pitch) = (
            at + between(random, 0.06, 0.3),
            between(random, 2_500.0, 5_000.0),
        );
        let mut grain = Filter::default();
        clip.add(at, 0.02, |t| {
            0.35 * grain.around(noise(random), pitch, 2.0) * fading(t, 0.003)
        });
    }
}

/// The chord of a record that turns at `speed`, a share of the right one.
fn turn(clip: &mut Clip, at: f32, length: f32, speed: impl Fn(f32) -> f32) {
    for pitch in CHORD {
        let (mut wave, mut warm) = (Wave::default(), Filter::default());
        clip.add(at, length, |t| {
            let speed = speed(t);
            let sound = warm.below(wave.saw(pitch / 2.0 * speed.max(0.02)), 1_800.0);
            0.3 * sound * speed.min(1.0) * held(t, length, 0.02, 0.12)
        });
    }
}

/// The record is pushed by hand.
fn scratch(clip: &mut Clip, random: &mut Rng, at: f32, length: f32, (from, to): (f32, f32)) {
    let (mut groove, mut tone) = (Filter::default(), Wave::default());
    clip.add(at, length, |t| {
        let pitch = from + (to - from) * t / length;
        let groove = groove.around(noise(random), pitch, 3.0);
        (1.4 * groove + 0.25 * tone.saw(pitch / 4.0)) * held(t, length, 0.01, 0.03)
    });
}

fn pluck(clip: &mut Clip, at: f32, pitch: f32) {
    for (ratio, loudness, time) in [(1.0, 0.7, 0.16), (2.0, 0.2, 0.09), (3.0, 0.08, 0.05)] {
        let mut wave = Wave::default();
        clip.add(at, 0.6, |t| {
            (t / 0.003).min(1.0) * loudness * wave.sine(pitch * ratio) * fading(t, time)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{PEAK, RATE};

    const ALL: [Cue; 3] = [Cue::Begin, Cue::Change, Cue::End];

    #[test]
    #[expect(clippy::cast_precision_loss, reason = "cues are short")]
    fn cues_are_short_and_do_not_click() {
        for cue in ALL {
            let samples = cue.samples();
            let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            assert!((0.2..=PEAK + 0.001).contains(&peak), "{cue:?}: {peak}");
            let seconds = samples.len() as f32 / RATE;
            assert!((0.5..2.0).contains(&seconds), "{cue:?}: {seconds} s");
            assert!(samples[0].abs() < 0.001, "{cue:?} starts silent");
            assert!(samples.last().unwrap().abs() < 0.001, "{cue:?} ends silent");
        }
    }

    /// Writes them as raw 32-bit floats to listen to, like the test of the effects.
    #[test]
    #[ignore = "writes files"]
    fn write_cues() {
        let folder = std::path::PathBuf::from(std::env::var_os("EFFECTS").unwrap());
        for cue in ALL {
            let bytes: Vec<_> = cue.samples().iter().flat_map(|s| s.to_le_bytes()).collect();
            std::fs::write(folder.join(format!("{cue:?}.f32")), bytes).unwrap();
        }
    }
}

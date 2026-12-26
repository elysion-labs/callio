//! What everyone in a room hears when someone begins, changes or ends what they play to
//! it. Like effects, every client makes these sounds itself.

use fastrand::Rng;

use crate::synth::{Clip, Filter, Wave, fading, noise};

/// What happens to what is played. All are soft knocks, short enough to stay out of the
/// way of the music.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cue {
    /// Two knocks that rise.
    Begin,
    /// A single one.
    Change,
    /// Two knocks that fall.
    End,
}

impl Cue {
    /// The whole sound in mono at the rate of the voices.
    pub(crate) fn samples(self) -> Vec<f32> {
        // In hertz, with their loudness.
        let knocks: &[(f32, f32)] = match self {
            Self::Begin => &[(330.0, 0.8), (495.0, 1.0)],
            Self::Change => &[(440.0, 1.0)],
            Self::End => &[(495.0, 0.9), (330.0, 1.0)],
        };
        let mut clip = Clip::default();
        for (at, &(pitch, loudness)) in [0.0, 0.12].into_iter().zip(knocks) {
            knock(&mut clip, at, pitch, loudness);
        }
        clip.in_hall(0.35, 0.12).finished()
    }
}

/// Something soft touches wood.
fn knock(clip: &mut Clip, at: f32, pitch: f32, loudness: f32) {
    let (mut wave, mut air) = (Wave::default(), Filter::default());
    // Always the same sound.
    let mut random = Rng::with_seed(3);
    clip.add(at, 0.2, |t| {
        let body = wave.sine(pitch * (1.0 + 0.5 * fading(t, 0.008))) * fading(t, 0.04);
        let air = air.around(noise(&mut random), 1_800.0, 1.0) * fading(t, 0.005);
        (t / 0.002).min(1.0) * loudness * (body + 0.15 * air)
    });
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
            assert!((0.3..1.0).contains(&seconds), "{cue:?}: {seconds} s");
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

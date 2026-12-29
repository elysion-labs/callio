//! Protection against shrill sounds.

use std::f32::consts::TAU;

use crate::SAMPLE_RATE;

/// Centers of the bands in hertz. They overlap, so that no pitch falls between them.
const CENTERS: [f32; 5] = [3_600.0, 5_000.0, 7_000.0, 9_800.0, 13_700.0];
const WIDTH: f32 = 1.0;
/// How loud a band gets before it is turned down, as a mean: -20 dB. Speech at the usual
/// level reaches it only with its sharpest hisses.
const CEILING: f32 = 0.1;
/// A band is turned down by at most 24 dB.
const FLOOR: f32 = 0.063;
const ATTACK_SECONDS: f32 = 0.002;
const RELEASE_SECONDS: f32 = 0.08;

/// Turns down each part of the high frequencies only while it is too loud.
///
/// Other audio passes unchanged and without delay. Channels share the gain, which keeps
/// the stereo image still.
#[derive(Debug, Clone)]
pub(crate) struct Softener {
    bands: [Band; CENTERS.len()],
    attack: f32,
    release: f32,
}

impl Default for Softener {
    fn default() -> Self {
        Self {
            bands: CENTERS.map(Band::new),
            attack: pace(ATTACK_SECONDS),
            release: pace(RELEASE_SECONDS),
        }
    }
}

impl Softener {
    /// Works on interleaved audio of one or two channels in place.
    pub(crate) fn process(&mut self, audio: &mut [f32], channels: usize) {
        for frame in audio.chunks_mut(channels) {
            for band in &mut self.bands {
                band.process(frame, self.attack, self.release);
            }
            if frame.iter().any(|sample| !sample.is_finite()) {
                // The filters would never recover.
                *self = Self::default();
                frame.fill(0.0);
            }
        }
    }
}

/// How far a mean moves with each sample.
#[expect(clippy::cast_precision_loss, reason = "48000 is exact in f32")]
fn pace(seconds: f32) -> f32 {
    1.0 - (-1.0 / (seconds * SAMPLE_RATE as f32)).exp()
}

#[derive(Debug, Clone)]
struct Band {
    /// Coefficients of a band-pass filter that leaves its center as it is.
    input: f32,
    back: [f32; 2],
    /// The filter's memory for each channel.
    memory: [[f32; 2]; 2],
    /// Mean power of what passes the filter.
    power: f32,
}

impl Band {
    #[expect(clippy::cast_precision_loss, reason = "48000 is exact in f32")]
    fn new(center: f32) -> Self {
        let angle = TAU * center / SAMPLE_RATE as f32;
        let alpha = angle.sin() / (2.0 * WIDTH);
        let scale = 1.0 + alpha;
        Self {
            input: alpha / scale,
            back: [-2.0 * angle.cos() / scale, (1.0 - alpha) / scale],
            memory: [[0.0; 2]; 2],
            power: 0.0,
        }
    }

    fn process(&mut self, frame: &mut [f32], attack: f32, release: f32) {
        let mut passed = [0.0; 2];
        let mut power = 0.0_f32;
        for ((sample, memory), passed) in frame.iter().zip(&mut self.memory).zip(&mut passed) {
            let output = self.input * sample + memory[0];
            memory[0] = memory[1] - self.back[0] * output;
            memory[1] = -self.input * sample - self.back[1] * output;
            *passed = output;
            power = power.max(output * output);
        }
        let pace = if power > self.power { attack } else { release };
        self.power += (power - self.power) * pace;
        let level = self.power.sqrt();
        if level > CEILING {
            let excess = 1.0 - (CEILING / level).max(FLOOR);
            for (sample, passed) in frame.iter_mut().zip(passed) {
                *sample -= excess * passed;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, loudness: f32) -> Vec<f32> {
        let step = TAU * hz / SAMPLE_RATE as f32;
        (0..48_000)
            .map(|i| loudness * (i as f32 * step).sin())
            .collect()
    }

    /// How much a tone is turned down in decibels, once the filter follows it.
    fn cut(hz: f32, loudness: f32) -> f32 {
        let before = tone(hz, loudness);
        let mut after = before.clone();
        Softener::default().process(&mut after, 1);
        let energy = |audio: &[f32]| audio[4_800..].iter().map(|s| s * s).sum::<f32>();
        10.0 * (energy(&before) / energy(&after)).log10()
    }

    #[test]
    fn loud_shrill_tones_are_turned_down_at_every_pitch() {
        for hz in (3_200..=14_000_u16).step_by(200) {
            let cut = cut(f32::from(hz), 0.5);
            assert!(cut >= 9.0, "{hz} Hz: only {cut:.1} dB");
        }
    }

    #[test]
    fn the_body_of_a_voice_and_quiet_highs_stay() {
        for hz in [100.0, 300.0, 1_000.0] {
            let cut = cut(hz, 0.3);
            assert!(cut.abs() < 0.5, "{hz} Hz: {cut:.2} dB");
        }
        let quiet = tone(7_000.0, 0.03);
        let mut after = quiet.clone();
        Softener::default().process(&mut after, 1);
        assert_eq!(after, quiet, "not even touched");
    }

    #[test]
    fn recovers_from_shrill_and_broken_audio() {
        let mut softener = Softener::default();
        softener.process(&mut tone(7_000.0, 1.0), 2);
        softener.process(&mut [f32::MAX, f32::MIN, f32::NAN, f32::INFINITY], 2);
        softener.process(&mut [0.0; 48_000], 2);
        let quiet = tone(7_000.0, 0.03);
        let mut after = quiet.clone();
        softener.process(&mut after, 1);
        let far = quiet.iter().zip(&after).map(|(a, b)| (a - b).abs());
        assert!(far.fold(0.0, f32::max) < 1e-4);
    }
}

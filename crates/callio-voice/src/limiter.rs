//! Protection against clipping and sudden loud sounds.

use crate::SAMPLE_RATE;

const CEILING: f32 = 0.98;
const RELEASE_SECONDS: f32 = 0.1;

/// A peak limiter. No output sample is over 0.98 in magnitude.
///
/// The gain drops at once on a peak, so it adds no delay, and recovers over about
/// 100 ms. Channels share the gain, which keeps the stereo image still.
#[derive(Debug, Clone)]
pub struct Limiter {
    gain: f32,
    release: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        #[expect(clippy::cast_precision_loss, reason = "48000 is exact in f32")]
        let samples = RELEASE_SECONDS * SAMPLE_RATE as f32;
        Self {
            gain: 1.0,
            release: 1.0 - (-1.0 / samples).exp(),
        }
    }
}

impl Limiter {
    /// Limits interleaved audio in place. Samples that are not finite become silence.
    ///
    /// # Panics
    ///
    /// Panics when `channels` is zero.
    pub fn process(&mut self, audio: &mut [f32], channels: usize) {
        for frame in audio.chunks_mut(channels) {
            let mut peak = 0.0_f32;
            for sample in frame.iter_mut() {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
                peak = peak.max(sample.abs());
            }
            self.gain += (1.0 - self.gain) * self.release;
            if peak * self.gain > CEILING {
                self.gain = CEILING / peak;
            }
            for sample in frame {
                // The clamp only absorbs rounding.
                *sample = (*sample * self.gain).clamp(-CEILING, CEILING);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_passes_the_ceiling() {
        let mut limiter = Limiter::default();
        let mut audio: Vec<f32> = (0..48_000)
            .map(|i| 10.0 * (i as f32 * 0.05).sin())
            .collect();
        audio[100] = f32::MAX;
        audio[200] = f32::NAN;
        audio[300] = f32::NEG_INFINITY;
        limiter.process(&mut audio, 2);
        assert!(audio.iter().all(|s| s.abs() <= CEILING));
    }

    #[test]
    fn leaves_normal_levels_alone_and_recovers_after_a_peak() {
        let mut limiter = Limiter::default();
        let mut quiet = vec![0.5; 960];
        limiter.process(&mut quiet, 1);
        assert!(quiet.iter().all(|s| (s - 0.5).abs() < 1e-6));

        limiter.process(&mut [8.0], 1);
        let mut after = vec![0.5; 48_000];
        limiter.process(&mut after, 1);
        assert!(after[0] < 0.1);
        assert!((after[47_999] - 0.5).abs() < 0.001);
    }
}

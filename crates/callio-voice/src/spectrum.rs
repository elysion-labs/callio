//! How loud music is from the lowest to the highest tones, for a picture of it.

use std::{f32::consts::TAU, sync::Arc};

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};

use crate::SAMPLE_RATE;

/// How many parts the tones are in.
pub const BANDS: usize = 40;
/// How loud each part is, from 0 to 1, the lowest tones first.
pub type Bands = [f32; BANDS];

/// Samples looked at together: 43 ms.
const WINDOW: usize = 2_048;
const LOWEST_HZ: f32 = 50.0;
const HIGHEST_HZ: f32 = 14_000.0;
/// What is this quiet, in dB, does not show.
const FLOOR_DB: f32 = -62.0;
/// What is this loud fills the picture.
const CEILING_DB: f32 = -14.0;
/// Music gets quieter towards the high tones, by about this much per octave.
const TILT_DB: f32 = 3.0;
/// How much of its height a band keeps until the next look.
const FALL: f32 = 0.78;

/// Measures the music that passes.
pub struct Spectrum {
    transform: Arc<dyn RealToComplex<f32>>,
    /// Softens the ends of what is looked at.
    window: Vec<f32>,
    /// The last samples, as one channel. The oldest is at `next`.
    recent: Vec<f32>,
    next: usize,
    /// What the transform works with, made once.
    input: Vec<f32>,
    output: Vec<Complex32>,
    scratch: Vec<Complex32>,
    bands: Bands,
}

impl Default for Spectrum {
    #[expect(clippy::cast_precision_loss, reason = "the window is short")]
    fn default() -> Self {
        let window = (0..WINDOW).map(|i| 0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos());
        let transform = RealFftPlanner::new().plan_fft_forward(WINDOW);
        Self {
            input: transform.make_input_vec(),
            output: transform.make_output_vec(),
            scratch: transform.make_scratch_vec(),
            transform,
            window: window.collect(),
            recent: vec![0.0; WINDOW],
            next: 0,
            bands: [0.0; BANDS],
        }
    }
}

impl Spectrum {
    /// Forgets what it heard.
    pub fn clear(&mut self) {
        self.recent.fill(0.0);
        self.bands = [0.0; BANDS];
    }

    /// Listens to interleaved stereo.
    pub fn push(&mut self, stereo: &[f32]) {
        for [left, right] in stereo.as_chunks::<2>().0 {
            self.recent[self.next] = f32::midpoint(*left, *right);
            self.next = (self.next + 1) % WINDOW;
        }
    }

    /// Looks at what came last. Bands rise at once and sink from look to look.
    pub fn look(&mut self) -> Bands {
        let (new, old) = self.recent.split_at(self.next);
        let ordered = old.iter().chain(new).zip(&self.window);
        for (input, (sample, weight)) in self.input.iter_mut().zip(ordered) {
            *input = sample * weight;
        }
        let done = self.transform.process_with_scratch(
            &mut self.input,
            &mut self.output,
            &mut self.scratch,
        );
        if done.is_ok() {
            for (index, band) in self.bands.iter_mut().enumerate() {
                *band = height(&self.output, index).max(*band * FALL);
                if *band < 0.01 {
                    *band = 0.0;
                }
            }
        }
        self.bands
    }
}

/// Where a band begins.
#[expect(clippy::cast_precision_loss, reason = "there are few bands")]
fn edge(index: usize) -> f32 {
    LOWEST_HZ * (HIGHEST_HZ / LOWEST_HZ).powf(index as f32 / BANDS as f32)
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the frequencies are within the transform"
)]
fn height(tones: &[Complex32], index: usize) -> f32 {
    let per_tone = SAMPLE_RATE as f32 / WINDOW as f32;
    let first = (edge(index) / per_tone).round() as usize;
    let last = ((edge(index + 1) / per_tone).round() as usize).max(first + 1);
    let loudest = tones[first..last].iter().map(|tone| tone.norm());
    // A full tone comes out as a quarter of the window.
    let loudest = loudest.fold(0.0, f32::max) / (WINDOW as f32 / 4.0);
    let tilt = TILT_DB * (edge(index) / 1_000.0).log2();
    let db = 20.0 * loudest.max(1e-9).log10() + tilt;
    ((db - FLOOR_DB) / (CEILING_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32) -> Vec<f32> {
        let sample = |i: usize| 0.3 * (TAU * hz * i as f32 / SAMPLE_RATE as f32).sin();
        (0..WINDOW).flat_map(|i| [sample(i); 2]).collect()
    }

    #[test]
    fn a_tone_shows_where_it_belongs_and_fades() {
        for hz in [80.0, 440.0, 1_000.0, 9_000.0] {
            let mut spectrum = Spectrum::default();
            spectrum.push(&tone(hz));
            let bands = spectrum.look();
            let highest = (0..BANDS).max_by(|a, b| bands[*a].total_cmp(&bands[*b]));
            let expected = (0..BANDS).rfind(|index| edge(*index) <= hz).unwrap();
            // The lowest bands share their tones.
            assert!(
                highest.unwrap().abs_diff(expected) <= 3,
                "{hz} Hz: {bands:?}"
            );
            assert!(bands[expected] > 0.6, "{hz} Hz: {bands:?}");

            spectrum.push(&vec![0.0; WINDOW * 2]);
            let sinking = spectrum.look()[expected];
            assert!(sinking > 0.0 && sinking < bands[expected]);
            for _ in 0..40 {
                spectrum.look();
            }
            assert_eq!(spectrum.look(), [0.0; BANDS]);
        }
    }
}

//! What the sounds of effects and emoji are made with.

use std::f32::consts::TAU;

use callio_voice::SAMPLE_RATE;
use fastrand::Rng;

pub(crate) const RATE: f32 = SAMPLE_RATE as f32;
/// How loud the loudest 50 ms of every sound are.
const LOUDNESS: f32 = 0.2;
pub(crate) const PEAK: f32 = 0.8;

/// A sound in the making. Times are in seconds.
#[derive(Default)]
pub(crate) struct Clip(pub(crate) Vec<f32>);

impl Clip {
    /// Adds what `sound` gives for each moment since `start`.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positions stay under a few seconds"
    )]
    pub(crate) fn add(&mut self, start: f32, length: f32, mut sound: impl FnMut(f32) -> f32) {
        let start = (start.max(0.0) * RATE) as usize;
        let length = (length * RATE) as usize;
        if self.0.len() < start + length {
            self.0.resize(start + length, 0.0);
        }
        for (at, sample) in self.0[start..start + length].iter_mut().enumerate() {
            // What still rings at the end must not click.
            let end = ((length - at) as f32 / (0.008 * RATE)).min(1.0);
            *sample += end * sound(at as f32 / RATE);
        }
    }

    /// Puts it into a small hall whose echo takes `seconds` to fade.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "delays are short"
    )]
    pub(crate) fn in_hall(mut self, seconds: f32, share: f32) -> Self {
        let dry = self.0.len();
        self.0.resize(dry + (seconds * 0.7 * RATE) as usize, 0.0);
        let mut echo = vec![0.0; self.0.len()];
        for delay in [1_423_usize, 1_777, 1_949, 2_237] {
            let feedback = 0.001_f32.powf(delay as f32 / RATE / seconds);
            let mut line = vec![0.0; delay];
            let mut dull = 0.0;
            for (at, (sample, echo)) in self.0.iter().zip(&mut echo).enumerate() {
                let out = line[at % delay];
                dull += 0.6 * (out - dull);
                line[at % delay] = sample + feedback * dull;
                *echo += out / 4.0;
            }
        }
        for delay in [241_usize, 577] {
            let mut line = vec![0.0; delay];
            for (at, sample) in echo.iter_mut().enumerate() {
                let old = line[at % delay];
                let new = *sample + 0.6 * old;
                line[at % delay] = new;
                *sample = old - 0.6 * new;
            }
        }
        for (sample, echo) in self.0.iter_mut().zip(echo) {
            *sample += share * echo;
        }
        self
    }

    /// As loud as the others, without a click at the ends.
    #[expect(clippy::cast_precision_loss, reason = "clips are short")]
    pub(crate) fn finished(self) -> Vec<f32> {
        let mut samples = self.0;
        let power = |part: &[f32]| part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32;
        let loudest = samples
            .chunks(SAMPLE_RATE as usize / 20)
            .map(power)
            .fold(0.0, f32::max)
            .sqrt();
        let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        let gain = (LOUDNESS / loudest).min(PEAK / peak);
        let length = samples.len();
        for (at, sample) in samples.iter_mut().enumerate() {
            let begin = at as f32 / (0.001 * RATE);
            let end = (length - 1 - at) as f32 / (0.03 * RATE);
            *sample *= gain * begin.min(end).min(1.0);
        }
        samples
    }
}

/// A repeating wave whose pitch may change on the way.
#[derive(Default)]
pub(crate) struct Wave(pub(crate) f32);

impl Wave {
    /// The next phase, from 0 to 1.
    pub(crate) fn step(&mut self, pitch: f32) -> f32 {
        let phase = self.0;
        self.0 = (phase + pitch / RATE).fract();
        phase
    }

    pub(crate) fn sine(&mut self, pitch: f32) -> f32 {
        (self.step(pitch) * TAU).sin()
    }

    /// Bright, like strings and reeds.
    pub(crate) fn saw(&mut self, pitch: f32) -> f32 {
        let step = pitch / RATE;
        let phase = self.step(pitch);
        2.0 * phase - 1.0 - smooth_jump(phase, step)
    }

    /// Hollow, like old games.
    pub(crate) fn square(&mut self, pitch: f32) -> f32 {
        let step = pitch / RATE;
        let phase = self.step(pitch);
        let wave = if phase < 0.5 { 1.0 } else { -1.0 };
        wave + smooth_jump(phase, step) - smooth_jump((phase + 0.5).fract(), step)
    }
}

/// Rounds the jump of a wave, which would else ring at wrong pitches.
pub(crate) fn smooth_jump(phase: f32, step: f32) -> f32 {
    if phase < step {
        let t = phase / step;
        t + t - t * t - 1.0
    } else if phase > 1.0 - step {
        let t = (phase - 1.0) / step;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// Splits a sound at a pitch.
#[derive(Default)]
pub(crate) struct Filter {
    low: f32,
    band: f32,
}

impl Filter {
    /// What is below, around and above `pitch`. `focus` narrows it.
    pub(crate) fn split(&mut self, input: f32, pitch: f32, focus: f32) -> (f32, f32, f32) {
        let g = (std::f32::consts::PI * pitch.min(0.45 * RATE) / RATE).tan();
        let k = 1.0 / focus;
        let high = (input - self.low - (g + k) * self.band) / (1.0 + g * (g + k));
        let band = self.band + g * high;
        let low = self.low + g * band;
        self.band = band + g * high;
        self.low = low + g * band;
        (low, k * band, high)
    }

    pub(crate) fn below(&mut self, input: f32, pitch: f32) -> f32 {
        self.split(input, pitch, 0.7).0
    }

    pub(crate) fn around(&mut self, input: f32, pitch: f32, focus: f32) -> f32 {
        self.split(input, pitch, focus).1
    }

    pub(crate) fn above(&mut self, input: f32, pitch: f32) -> f32 {
        self.split(input, pitch, 0.7).2
    }
}

pub(crate) fn noise(random: &mut Rng) -> f32 {
    random.f32() * 2.0 - 1.0
}

pub(crate) fn between(random: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * random.f32()
}

/// Comes in over `attack` and goes out over the last `release` of `length`.
pub(crate) fn held(t: f32, length: f32, attack: f32, release: f32) -> f32 {
    (t / attack).min((length - t) / release).clamp(0.0, 1.0)
}

pub(crate) fn fading(t: f32, time: f32) -> f32 {
    (-t / time).exp()
}

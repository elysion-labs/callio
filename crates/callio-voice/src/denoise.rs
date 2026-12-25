//! Taking the noise out of the microphone's audio with neural networks.

use std::{
    iter,
    sync::{Mutex, OnceLock, PoisonError},
    thread,
};

use df::tract::{DfModels, DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};
use nnnoiseless::DenoiseState;

use crate::{BLOCK_SAMPLES, Channels};

/// What takes the noise out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Suppressor {
    /// WebRTC's filter. It only removes steady noise, such as a fan.
    Steady,
    /// `RNNoise`, a small network. It also removes much of what comes and goes, such as
    /// a keyboard, and delays the voice by 10 ms.
    #[default]
    Light,
    /// `DeepFilterNet`, a large network. It removes the most, delays the voice by
    /// 30 ms and takes about ten times the power of [`Light`](Self::Light).
    Deep,
}

/// How noise is suppressed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseSuppression {
    /// What takes the noise out.
    pub suppressor: Suppressor,
    /// How much of the noise goes, from 0 to 1. At 1 nothing of it is kept on purpose.
    pub strength: f32,
}

impl Default for NoiseSuppression {
    fn default() -> Self {
        Self {
            suppressor: Suppressor::default(),
            strength: 1.0,
        }
    }
}

impl NoiseSuppression {
    pub(crate) fn strength(&self) -> f32 {
        if self.strength.is_finite() {
            self.strength.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// The most that noise is turned down, in decibels, or `None` without a limit. It
    /// follows hearing: each step of the strength sounds alike.
    fn limit(&self) -> Option<f32> {
        let strength = self.strength();
        (strength < 1.0).then_some(strength * 40.0)
    }
}

/// A network at work.
pub(crate) struct Denoiser {
    light: Light,
    deep: Option<Box<DfTract>>,
    wants_deep: bool,
    channels: Channels,
    /// See [`NoiseSuppression::limit`].
    limit: Option<f32>,
}

impl Denoiser {
    /// `None` when no network is wanted.
    pub(crate) fn new(config: NoiseSuppression, channels: Channels) -> Option<Self> {
        if config.suppressor == Suppressor::Steady {
            return None;
        }
        let mut denoiser = Self {
            light: Light::new(channels),
            deep: None,
            wants_deep: config.suppressor == Suppressor::Deep,
            channels,
            limit: config.limit(),
        };
        denoiser.start_deep();
        Some(denoiser)
    }

    pub(crate) fn adjust(&mut self, config: NoiseSuppression) {
        self.limit = config.limit();
        if let Some(deep) = &mut self.deep {
            deep.set_atten_lim(self.limit.unwrap_or(100.0));
        }
    }

    /// Cleans interleaved audio of whole blocks.
    pub(crate) fn process(&mut self, frame: &mut [f32]) {
        // The large network takes a moment to load. The small one works until then.
        self.start_deep();
        let count = self.channels.count();
        for block in frame.chunks_exact_mut(BLOCK_SAMPLES * count) {
            let cleaned = self
                .deep
                .as_mut()
                .is_some_and(|deep| run_deep(deep, block, count));
            if !cleaned {
                let kept = self.limit.map_or(0.0, |limit| 10.0_f32.powf(-limit / 20.0));
                self.light.process(block, kept);
            }
        }
    }

    fn start_deep(&mut self) {
        if !self.wants_deep || self.deep.is_some() {
            return;
        }
        let Some(models) = models(self.channels) else {
            return;
        };
        let params = params(self.channels).with_atten_lim(self.limit.unwrap_or(100.0));
        self.deep = models
            .as_ref()
            .and_then(|models| DfTract::new(models, &params).ok())
            .map(Box::new);
        // It would fail again.
        self.wants_deep = self.deep.is_some();
    }
}

/// Whether the network took the block.
fn run_deep(network: &mut DfTract, block: &mut [f32], count: usize) -> bool {
    let mut input = [0.0; BLOCK_SAMPLES * 2];
    let mut output = [0.0; BLOCK_SAMPLES * 2];
    let length = BLOCK_SAMPLES * count;
    for (index, samples) in block.chunks_exact(count).enumerate() {
        for (channel, sample) in samples.iter().enumerate() {
            input[channel * BLOCK_SAMPLES + index] = *sample;
        }
    }
    let shape = (count, BLOCK_SAMPLES);
    let (Ok(noisy), Ok(clean)) = (
        ArrayView2::from_shape(shape, &input[..length]),
        ArrayViewMut2::from_shape(shape, &mut output[..length]),
    ) else {
        return false;
    };
    if network.process(noisy, clean).is_err() {
        return false;
    }
    for (index, samples) in block.chunks_exact_mut(count).enumerate() {
        for (channel, sample) in samples.iter_mut().enumerate() {
            *sample = output[channel * BLOCK_SAMPLES + index];
        }
    }
    true
}

fn params(channels: Channels) -> RuntimeParams {
    RuntimeParams::default_with_ch(channels.count())
}

/// The large network, once it is loaded. The first call starts that on a thread of its
/// own, because it takes up to a second. The inner `None` means that it failed.
fn models(channels: Channels) -> Option<&'static Option<DfModels>> {
    static LOADED: [OnceLock<Option<DfModels>>; 2] = [const { OnceLock::new() }; 2];
    static STARTED: Mutex<[bool; 2]> = Mutex::new([false; 2]);
    let index = channels.count() - 1;
    let loaded = &LOADED[index];
    if loaded.get().is_none() {
        let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
        if !started[index] {
            started[index] = thread::Builder::new()
                .name("callio-denoise".to_owned())
                .spawn(move || {
                    loaded.get_or_init(|| {
                        DfModels::load(DfParams::default(), &params(channels)).ok()
                    });
                })
                .is_ok();
        }
    }
    loaded.get()
}

/// The small network, one for each channel.
struct Light {
    channels: Vec<(Box<DenoiseState<'static>>, [f32; BLOCK_SAMPLES])>,
}

impl Light {
    fn new(channels: Channels) -> Self {
        let channel = || (DenoiseState::new(), [0.0; BLOCK_SAMPLES]);
        Self {
            channels: iter::repeat_with(channel).take(channels.count()).collect(),
        }
    }

    /// Mixes `kept` of the original back in.
    fn process(&mut self, block: &mut [f32], kept: f32) {
        /// The network was trained on 16-bit samples.
        const SCALE: f32 = 32_768.0;
        let count = self.channels.len();
        for (channel, (network, before)) in self.channels.iter_mut().enumerate() {
            let mut input = [0.0; BLOCK_SAMPLES];
            let mut output = [0.0; BLOCK_SAMPLES];
            for (to, samples) in input.iter_mut().zip(block.chunks_exact(count)) {
                *to = samples[channel] * SCALE;
            }
            network.process_frame(&mut output, &input);
            // What comes out belongs to the block before.
            let mixed = output
                .iter()
                .zip(&*before)
                .map(|(clean, noisy)| clean * (1.0 - kept) + noisy * kept);
            for (samples, mixed) in block.chunks_exact_mut(count).zip(mixed) {
                samples[channel] = mixed / SCALE;
            }
            *before = input;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{thread::sleep, time::Duration};

    use super::*;

    /// How far noise is turned down, in decibels: strokes as of keys, or a steady hiss.
    fn reduction(suppressor: Suppressor, strength: f32, channels: Channels, keys: bool) -> f32 {
        let config = NoiseSuppression {
            suppressor,
            strength,
        };
        let mut denoiser = Denoiser::new(config, channels).unwrap();
        for _ in 0..600 {
            if !denoiser.wants_deep || denoiser.deep.is_some() {
                break;
            }
            sleep(Duration::from_millis(50));
            denoiser.start_deep();
        }
        assert_eq!(denoiser.deep.is_some(), suppressor == Suppressor::Deep);
        let mut state = 1_u32;
        let (mut before, mut after) = (0.0, 0.0);
        for block in 0..400 {
            let mut audio: Vec<f32> = (0..BLOCK_SAMPLES)
                .flat_map(|index| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let white = (state >> 16) as f32 / 32_768.0 - 1.0;
                    // A stroke of 8 ms every 120 ms.
                    let stroke = match keys {
                        true if block % 12 == 0 && index < 384 => 0.3,
                        true => 0.002,
                        false => 0.05,
                    };
                    iter::repeat_n(white * stroke, channels.count())
                })
                .collect();
            let energy = |audio: &[f32]| audio.iter().map(|s| s * s).sum::<f32>();
            if block >= 100 {
                before += energy(&audio);
            }
            denoiser.process(&mut audio);
            if block >= 100 {
                after += energy(&audio);
            }
        }
        10.0 * (before / after.max(1e-12)).log10()
    }

    #[test]
    fn networks_remove_key_strokes() {
        for channels in [Channels::Mono, Channels::Stereo] {
            let light = reduction(Suppressor::Light, 1.0, channels, true);
            let deep = reduction(Suppressor::Deep, 1.0, channels, true);
            assert!(light >= 5.0, "light: {light:.1} dB");
            assert!(deep >= 20.0, "deep: {deep:.1} dB");
        }
    }

    #[test]
    fn the_strength_limits_what_is_removed() {
        for suppressor in [Suppressor::Light, Suppressor::Deep] {
            let at = |strength| reduction(suppressor, strength, Channels::Mono, false);
            let (none, some, all) = (at(0.0), at(0.2), at(1.0));
            assert!(none.abs() <= 0.5, "{suppressor:?}: {none:.1} dB");
            assert!((2.0..=8.5).contains(&some), "{suppressor:?}: {some:.1} dB");
            assert!(all > some + 1.0, "{suppressor:?}: {all:.1} dB");
        }
    }
}

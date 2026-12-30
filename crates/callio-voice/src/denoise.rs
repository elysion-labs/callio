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

/// A network at work.
pub(crate) struct Denoiser {
    light: Light,
    deep: Option<Box<DfTract>>,
    wants_deep: bool,
    channels: Channels,
}

impl Denoiser {
    /// `None` when `suppressor` is no network.
    pub(crate) fn new(suppressor: Suppressor, channels: Channels) -> Option<Self> {
        if suppressor == Suppressor::Steady {
            return None;
        }
        let mut denoiser = Self {
            light: Light::new(channels),
            deep: None,
            wants_deep: suppressor == Suppressor::Deep,
            channels,
        };
        denoiser.start_deep();
        Some(denoiser)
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
                self.light.process(block);
            }
        }
    }

    /// Forgets the audio that it still holds back, so that it never comes out.
    pub(crate) fn forget(&mut self) {
        self.light = Light::new(self.channels);
        if let Some(deep) = &mut self.deep
            && deep.forget_audio().is_err()
        {
            // A new one is made with the next frame.
            self.deep = None;
            self.wants_deep = true;
        }
    }

    fn start_deep(&mut self) {
        if !self.wants_deep || self.deep.is_some() {
            return;
        }
        let Some(models) = models(self.channels) else {
            return;
        };
        self.deep = models
            .as_ref()
            .and_then(|models| DfTract::new(models, &params(self.channels)).ok())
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
struct Light(Vec<Box<DenoiseState<'static>>>);

impl Light {
    fn new(channels: Channels) -> Self {
        let networks = iter::repeat_with(DenoiseState::new);
        Self(networks.take(channels.count()).collect())
    }

    fn process(&mut self, block: &mut [f32]) {
        /// The network was trained on 16-bit samples.
        const SCALE: f32 = 32_768.0;
        let count = self.0.len();
        for (channel, network) in self.0.iter_mut().enumerate() {
            let mut input = [0.0; BLOCK_SAMPLES];
            let mut output = [0.0; BLOCK_SAMPLES];
            for (to, samples) in input.iter_mut().zip(block.chunks_exact(count)) {
                *to = samples[channel] * SCALE;
            }
            network.process_frame(&mut output, &input);
            for (samples, clean) in block.chunks_exact_mut(count).zip(output) {
                samples[channel] = clean / SCALE;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{thread::sleep, time::Duration};

    use super::*;

    impl Denoiser {
        /// Whether the large network works, once it had time to load.
        pub(crate) fn wait_for_deep(&mut self) -> bool {
            for _ in 0..600 {
                if !self.wants_deep || self.deep.is_some() {
                    break;
                }
                sleep(Duration::from_millis(50));
                self.start_deep();
            }
            self.deep.is_some()
        }
    }

    /// How far key strokes are turned down, in decibels.
    fn reduction(suppressor: Suppressor, channels: Channels) -> f32 {
        let mut denoiser = Denoiser::new(suppressor, channels).unwrap();
        assert_eq!(denoiser.wait_for_deep(), suppressor == Suppressor::Deep);
        let mut state = 1_u32;
        let (mut before, mut after) = (0.0, 0.0);
        for block in 0..400 {
            let mut audio: Vec<f32> = (0..BLOCK_SAMPLES)
                .flat_map(|index| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let white = (state >> 16) as f32 / 32_768.0 - 1.0;
                    // A stroke of 8 ms every 120 ms.
                    let stroke = if block % 12 == 0 && index < 384 {
                        0.3
                    } else {
                        0.002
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
            let light = reduction(Suppressor::Light, channels);
            let deep = reduction(Suppressor::Deep, channels);
            assert!(light >= 5.0, "light: {light:.1} dB");
            assert!(deep >= 20.0, "deep: {deep:.1} dB");
        }
    }
}

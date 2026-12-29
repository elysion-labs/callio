//! From microphone frames to Opus frames.

use std::time::{Duration, Instant};

use opus::Encoder;
use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{
        AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, MaxProcessingRate,
        NoiseSuppression, NoiseSuppressionLevel, Pipeline,
    },
};

use crate::{
    BLOCK_SAMPLES, Channels, FRAME_SAMPLES, Limiter, PLAYBACK_FRAME, Quality, SAMPLE_RATE,
    Suppressor, VoiceError, check_len, codec,
    denoise::Denoiser,
    soften::Softener,
    vad::{Gate, SpeechDetector},
};

/// How captured audio is processed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaptureConfig {
    /// Codec settings.
    pub quality: Quality,
    /// Layout of the captured frames.
    pub channels: Channels,
    /// Cancel echo in software. Leave it off when the device already does.
    pub echo_cancellation: bool,
    /// Take out background noise.
    pub noise_suppression: Option<Suppressor>,
    /// Even out the speaker's level.
    pub automatic_gain: bool,
    /// Turn down shrill sounds.
    pub soften: bool,
    /// Hold down sudden loud sounds.
    pub limiter: bool,
    /// The microphone's volume. 1 is normal.
    pub gain: f32,
    /// Lowest speech probability that opens the gate, or `None` to send always.
    pub voice_threshold: Option<f32>,
}

impl CaptureConfig {
    /// The defaults of a quality mode, with software echo cancellation.
    #[must_use]
    pub fn new(quality: Quality, channels: Channels) -> Self {
        let voice = quality == Quality::Voice;
        Self {
            quality,
            channels,
            echo_cancellation: true,
            noise_suppression: voice.then(Suppressor::default),
            automatic_gain: voice,
            soften: voice,
            limiter: true,
            gain: 1.0,
            voice_threshold: Some(0.5),
        }
    }
}

/// One Opus frame of 20 ms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedFrame {
    /// Capture position in samples at 48 kHz.
    pub timestamp: u32,
    /// Opus data.
    pub payload: Vec<u8>,
}

/// What the microphone hears.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Meter {
    /// Loudness from 0 to 1 on a scale that follows hearing.
    pub level: f32,
    /// Probability of speech from 0 to 1.
    pub speech: f32,
}

/// How long the steps of a [`CapturePipeline`] took together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepTimes {
    /// Listening to what is played, for the echo canceller.
    pub render: Duration,
    /// Taking out echo and steady noise.
    pub echo: Duration,
    /// Taking out other noise.
    pub noise: Duration,
    /// Evening out the level.
    pub level: Duration,
    /// Finding out whether someone speaks.
    pub speech: Duration,
    /// Encoding.
    pub encode: Duration,
}

/// Processes and encodes the microphone's audio.
///
/// Runs on a worker thread, never in an audio callback, because it allocates.
pub struct CapturePipeline {
    channels: Channels,
    /// Echo and steady noise.
    processing: Option<AudioProcessing>,
    denoiser: Option<Denoiser>,
    /// The level is evened out last, or noise would be turned up first.
    leveling: Option<AudioProcessing>,
    detector: SpeechDetector,
    threshold: Option<f32>,
    gain: f32,
    meter: Meter,
    gate: Gate,
    softener: Option<Softener>,
    limiter: Option<Limiter>,
    encoder: Encoder,
    timestamp: u32,
    times: StepTimes,
}

impl CapturePipeline {
    /// Creates a pipeline.
    ///
    /// # Errors
    ///
    /// Fails when the Opus encoder cannot be created.
    pub fn new(config: CaptureConfig) -> Result<Self, VoiceError> {
        Ok(Self {
            channels: config.channels,
            processing: processing(&config),
            denoiser: config
                .noise_suppression
                .and_then(|suppressor| Denoiser::new(suppressor, config.channels)),
            leveling: config.automatic_gain.then(|| leveling(config.channels)),
            detector: SpeechDetector::new(),
            threshold: config.voice_threshold,
            gain: valid_gain(config.gain),
            meter: Meter::default(),
            gate: Gate::default(),
            softener: config.soften.then(Softener::default),
            limiter: config.limiter.then(Limiter::default),
            encoder: codec::encoder(config.quality, config.channels)?,
            timestamp: 0,
            times: StepTimes::default(),
        })
    }

    /// Changes what [`CaptureConfig::voice_threshold`] and [`CaptureConfig::gain`] set
    /// without interrupting the audio.
    pub fn adjust(&mut self, voice_threshold: Option<f32>, gain: f32) {
        self.threshold = voice_threshold;
        self.gain = valid_gain(gain);
    }

    /// Forgets the audio that waits for speech to start, so that it is never sent.
    pub fn forget(&mut self) {
        self.gate = Gate::default();
    }

    /// What the last frame held.
    #[must_use]
    pub fn meter(&self) -> Meter {
        self.meter
    }

    /// How long the steps took since the last call.
    pub fn take_times(&mut self) -> StepTimes {
        std::mem::take(&mut self.times)
    }

    /// Gives the echo canceller the stereo frame that is about to be played.
    ///
    /// # Errors
    ///
    /// Fails when the frame is not [`PLAYBACK_FRAME`] samples long.
    pub fn push_render(&mut self, frame: &[f32]) -> Result<(), VoiceError> {
        check_len(frame, PLAYBACK_FRAME)?;
        let Some(processing) = &mut self.processing else {
            return Ok(());
        };
        let started = Instant::now();
        let done = in_blocks(&mut frame.to_vec(), Channels::Stereo, |input, output| {
            processing.process_render_f32(input, output)
        });
        self.times.render += started.elapsed();
        done
    }

    /// Processes 20 ms of audio. Returns the frames to send: none in silence, and
    /// several when speech starts, because the 20 ms before it are sent too.
    ///
    /// # Errors
    ///
    /// Fails when the frame's length does not match the channel count.
    pub fn process(&mut self, mut frame: Vec<f32>) -> Result<Vec<EncodedFrame>, VoiceError> {
        check_len(&frame, FRAME_SAMPLES * self.channels.count())?;
        for sample in &mut frame {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        let mut lap = Lap::start();
        if let Some(processing) = &mut self.processing {
            in_blocks(&mut frame, self.channels, |input, output| {
                processing.process_capture_f32(input, output)
            })?;
        }
        self.times.echo += lap.take();
        if let Some(denoiser) = &mut self.denoiser {
            denoiser.process(&mut frame);
        }
        self.times.noise += lap.take();
        if let Some(leveling) = &mut self.leveling {
            in_blocks(&mut frame, self.channels, |input, output| {
                leveling.process_capture_f32(input, output)
            })?;
        }
        self.times.level += lap.take();
        for sample in &mut frame {
            *sample *= self.gain;
        }
        if let Some(softener) = &mut self.softener {
            softener.process(&mut frame, self.channels.count());
        }
        self.meter = Meter {
            level: loudness(&frame),
            speech: self.detector.score(&frame, self.channels),
        };
        let speech = self
            .threshold
            .is_none_or(|threshold| self.meter.speech >= threshold);
        if let Some(limiter) = &mut self.limiter {
            limiter.process(&mut frame, self.channels.count());
        }
        self.times.speech += lap.take();

        let timestamp = self.timestamp;
        self.timestamp = timestamp.wrapping_add(FRAME_SAMPLES as u32);
        let encoded = self
            .gate
            .push(timestamp, frame, speech)
            .into_iter()
            .map(|(timestamp, frame)| {
                let payload = codec::encode(&mut self.encoder, &frame)?;
                Ok(EncodedFrame { timestamp, payload })
            })
            .collect();
        self.times.encode += lap.take();
        encoded
    }
}

/// Times one step after the other.
struct Lap(Instant);

impl Lap {
    fn start() -> Self {
        Self(Instant::now())
    }

    /// The time since the start or the last call.
    fn take(&mut self) -> Duration {
        let now = Instant::now();
        now - std::mem::replace(&mut self.0, now)
    }
}

fn valid_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(0.0, 2.0)
    } else {
        1.0
    }
}

/// Maps -60 to 0 dB to 0 to 1.
#[expect(clippy::cast_precision_loss, reason = "frames are short")]
fn loudness(frame: &[f32]) -> f32 {
    let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len().max(1) as f32;
    (1.0 + 10.0 * power.max(1e-9).log10() / 60.0).clamp(0.0, 1.0)
}

fn processing(config: &CaptureConfig) -> Option<AudioProcessing> {
    let steady = config.noise_suppression == Some(Suppressor::Steady);
    let noise_suppression = steady.then(|| NoiseSuppression {
        level: NoiseSuppressionLevel::VeryHigh,
        ..NoiseSuppression::default()
    });
    let high_pass = config.quality == Quality::Voice;
    if !(config.echo_cancellation || high_pass || noise_suppression.is_some()) {
        return None;
    }
    Some(webrtc(
        Config {
            high_pass_filter: high_pass.then(HighPassFilter::default),
            echo_canceller: config.echo_cancellation.then(EchoCanceller::default),
            noise_suppression,
            ..Config::default()
        },
        config.channels,
    ))
}

fn leveling(channels: Channels) -> AudioProcessing {
    webrtc(
        Config {
            gain_controller2: Some(GainController2 {
                adaptive_digital: Some(AdaptiveDigital::default()),
                ..GainController2::default()
            }),
            ..Config::default()
        },
        channels,
    )
}

fn webrtc(config: Config, channels: Channels) -> AudioProcessing {
    let config = Config {
        pipeline: Pipeline {
            // The default of 32 kHz would remove everything over 16 kHz.
            maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz,
            ..Pipeline::default()
        },
        ..config
    };
    let count = match channels {
        Channels::Mono => 1,
        Channels::Stereo => 2,
    };
    AudioProcessing::builder()
        .config(config)
        .capture_config(StreamConfig::new(SAMPLE_RATE, count))
        .render_config(StreamConfig::new(SAMPLE_RATE, 2))
        .build()
}

/// Runs `process` on each 10 ms of an interleaved frame, one slice per channel.
fn in_blocks(
    frame: &mut [f32],
    channels: Channels,
    mut process: impl FnMut(&[&[f32]], &mut [&mut [f32]]) -> Result<(), sonora::Error>,
) -> Result<(), VoiceError> {
    let count = channels.count();
    let mut input = [[0.0; BLOCK_SAMPLES]; 2];
    let mut output = [[0.0; BLOCK_SAMPLES]; 2];
    for block in frame.chunks_exact_mut(BLOCK_SAMPLES * count) {
        for (index, samples) in block.chunks_exact(count).enumerate() {
            for (channel, sample) in samples.iter().enumerate() {
                input[channel][index] = *sample;
            }
        }
        let [in_left, in_right] = &input;
        let [out_left, out_right] = &mut output;
        process(
            &[in_left.as_slice(), in_right.as_slice()][..count],
            &mut [out_left.as_mut_slice(), out_right.as_mut_slice()][..count],
        )
        .map_err(|error| VoiceError::Processing(format!("{error:?}")))?;
        for (index, samples) in block.chunks_exact_mut(count).enumerate() {
            for (channel, sample) in samples.iter_mut().enumerate() {
                *sample = output[channel][index];
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    /// Deterministic noise whose level changes like syllables.
    fn talk(state: &mut u32, frame: usize) -> Vec<f32> {
        let level = if frame / 10 % 3 == 2 { 0.02 } else { 0.3 };
        let mut smooth = 0.0;
        (0..FRAME_SAMPLES)
            .map(|_| {
                *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let white = (*state >> 16) as f32 / 32_768.0 - 1.0;
                smooth += 0.3 * (white - smooth);
                smooth * level
            })
            .collect()
    }

    fn energy(audio: &[f32]) -> f32 {
        audio.iter().map(|s| s * s).sum()
    }

    #[test]
    fn echo_is_reduced_by_20_db() {
        let config = CaptureConfig {
            noise_suppression: None,
            automatic_gain: false,
            ..CaptureConfig::new(Quality::Voice, Channels::Mono)
        };
        let mut pipeline = processing(&config).unwrap();
        let mut state = 1;
        // The microphone hears the speaker 40 ms later at half the level.
        let mut path = VecDeque::from([vec![0.0; FRAME_SAMPLES], vec![0.0; FRAME_SAMPLES]]);
        let (mut before, mut after) = (0.0, 0.0);
        for frame in 0..500 {
            let far = talk(&mut state, frame);
            let mut render: Vec<f32> = far.iter().flat_map(|s| [*s, *s]).collect();
            in_blocks(&mut render, Channels::Stereo, |i, o| {
                pipeline.process_render_f32(i, o)
            })
            .unwrap();
            path.push_back(far.iter().map(|s| s * 0.5).collect());
            let mut capture = path.pop_front().unwrap();
            let echo = energy(&capture);
            in_blocks(&mut capture, Channels::Mono, |i, o| {
                pipeline.process_capture_f32(i, o)
            })
            .unwrap();
            if frame >= 250 {
                before += echo;
                after += energy(&capture);
            }
        }
        let reduction = 10.0 * (before / after.max(1e-9)).log10();
        assert!(reduction >= 20.0, "only {reduction:.1} dB");
    }

    #[test]
    fn silence_sends_nothing_when_the_gate_is_on() {
        let config = CaptureConfig::new(Quality::Voice, Channels::Mono);
        let mut pipeline = CapturePipeline::new(config).unwrap();
        for _ in 0..100 {
            let sent = pipeline.process(vec![0.0; FRAME_SAMPLES]).unwrap();
            assert!(sent.is_empty());
        }
    }

    #[test]
    fn what_is_forgotten_is_not_sent_later() {
        for (forgets, sent) in [(false, 2), (true, 1)] {
            let config = CaptureConfig::new(Quality::Voice, Channels::Mono);
            let mut pipeline = CapturePipeline::new(config).unwrap();
            for _ in 0..5 {
                let quiet = pipeline.process(vec![0.0; FRAME_SAMPLES]).unwrap();
                assert!(quiet.is_empty());
            }
            if forgets {
                pipeline.forget();
            }
            // From now on everything counts as speech.
            pipeline.adjust(None, 1.0);
            let frames = pipeline.process(vec![0.0; FRAME_SAMPLES]).unwrap();
            assert_eq!(frames.len(), sent);
            let times = pipeline.take_times();
            assert!(times.encode > Duration::ZERO && times.speech > Duration::ZERO);
            assert_eq!(pipeline.take_times(), StepTimes::default());
        }
    }

    #[test]
    fn bad_input_does_not_break_the_pipeline() {
        let config = CaptureConfig {
            voice_threshold: None,
            ..CaptureConfig::new(Quality::Voice, Channels::Stereo)
        };
        let mut pipeline = CapturePipeline::new(config).unwrap();
        assert!(matches!(
            pipeline.process(vec![0.0; FRAME_SAMPLES]),
            Err(VoiceError::FrameLength { .. })
        ));
        assert!(pipeline.push_render(&[0.0; 3]).is_err());
        for value in [f32::NAN, f32::INFINITY, 1e9, 0.1] {
            let sent = pipeline.process(vec![value; FRAME_SAMPLES * 2]).unwrap();
            assert_eq!(sent.len(), 1);
        }
    }
}

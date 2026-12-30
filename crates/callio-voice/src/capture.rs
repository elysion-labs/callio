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

/// How long audio from before a cut may still come out of the echo canceller and its
/// filters: 12 ms, and a rumble that fades. A system also delivers what it captured only
/// some 10 ms later. Together 20 ms.
const HELD_BACK: usize = FRAME_SAMPLES;
/// The end of the audio before a cut that not even the filters hear: 40 ms. The echo
/// canceller would forget the room if it were all of a long backlog.
const UNHEARD: usize = 2 * FRAME_SAMPLES;
/// Audio after a cut fades in over 20 ms, so that it does not click and covers the rumble.
const FADE: usize = FRAME_SAMPLES;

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
    /// Samples per channel that still have to come and must not be sent.
    stale: usize,
    /// How much of the [`FADE`] after them has passed.
    faded: usize,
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
            stale: 0,
            faded: FADE,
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

    /// Makes sure that nothing captured so far is ever sent: neither what the steps still
    /// hold back, nor the next `waiting` samples per channel, which were captured but not
    /// processed yet.
    ///
    /// # Errors
    ///
    /// Fails when the encoder cannot start again. Then the pipeline must not go on.
    pub fn cut(&mut self, waiting: usize) -> Result<(), VoiceError> {
        self.forget();
        self.stale = waiting + HELD_BACK;
        self.faded = 0;
        if let Some(denoiser) = &mut self.denoiser {
            denoiser.forget();
        }
        if let Some(softener) = &mut self.softener {
            *softener = Softener::default();
        }
        Ok(self.encoder.reset_state()?)
    }

    /// Silences what is left of the audio before a [`cut`](Self::cut). Whether all of the
    /// frame is.
    #[expect(clippy::cast_precision_loss, reason = "the fade is short")]
    fn silence_stale(&mut self, frame: &mut [f32]) -> bool {
        let count = self.channels.count();
        let stale = self.stale.min(FRAME_SAMPLES);
        self.stale -= stale;
        let (old, new) = frame.split_at_mut(stale * count);
        old.fill(0.0);
        for samples in new.chunks_exact_mut(count).take(FADE - self.faded) {
            let gain = (self.faded as f32 / FADE as f32).powi(2);
            self.faded += 1;
            for sample in samples {
                *sample *= gain;
            }
        }
        new.is_empty()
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
        if self.stale > HELD_BACK {
            let end = self.stale - HELD_BACK;
            let count = self.channels.count();
            let [start, end] = [end.saturating_sub(UNHEARD), end].map(|at| at.min(FRAME_SAMPLES));
            frame[start * count..end * count].fill(0.0);
        }
        let mut lap = Lap::start();
        if let Some(processing) = &mut self.processing {
            in_blocks(&mut frame, self.channels, |input, output| {
                processing.process_capture_f32(input, output)
            })?;
        }
        self.times.echo += lap.take();
        let all_stale = self.silence_stale(&mut frame);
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
        if all_stale {
            return Ok(Vec::new());
        }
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

    /// Every way to process keeps some audio back for a while. None of it may come out
    /// after a cut, while what follows does.
    #[test]
    fn nothing_from_before_a_cut_comes_out() {
        let tone = |samples: usize, count: usize| -> Vec<f32> {
            let wave = |i: usize| 0.5 * (i as f32 * 0.0576).sin();
            (0..samples)
                .flat_map(|i| std::iter::repeat_n(wave(i), count))
                .collect()
        };
        let noises = [
            None,
            Some(Suppressor::Steady),
            Some(Suppressor::Light),
            Some(Suppressor::Deep),
        ];
        for quality in [Quality::Voice, Quality::HighFidelity] {
            for channels in [Channels::Mono, Channels::Stereo] {
                for noise_suppression in noises {
                    // What came before may be loud too. Then only a rumble is left.
                    for (loud, waiting, allowed) in [
                        (false, 480, 1e-3),
                        (false, 959, 1e-3),
                        (false, 3_000, 0.01),
                        (true, 0, 0.01),
                        (true, 480, 0.01),
                        (true, 3_000, 0.01),
                    ] {
                        let count = channels.count();
                        let mut pipeline = CapturePipeline::new(CaptureConfig {
                            noise_suppression,
                            automatic_gain: true,
                            soften: true,
                            voice_threshold: None,
                            ..CaptureConfig::new(quality, channels)
                        })
                        .unwrap();
                        if noise_suppression == Some(Suppressor::Deep) {
                            let denoiser = pipeline.denoiser.as_mut().unwrap();
                            assert!(denoiser.wait_for_deep());
                        }
                        let layout = match channels {
                            Channels::Mono => opus::Channels::Mono,
                            Channels::Stereo => opus::Channels::Stereo,
                        };
                        let mut decoder = opus::Decoder::new(SAMPLE_RATE, layout).unwrap();
                        let mut play = |sent: Vec<EncodedFrame>| {
                            let mut peak = 0.0_f32;
                            for frame in sent {
                                let mut out = vec![0.0; FRAME_SAMPLES * count];
                                decoder
                                    .decode_float(&frame.payload, &mut out, false)
                                    .unwrap();
                                peak = out.iter().fold(peak, |p, s| p.max(s.abs()));
                            }
                            peak
                        };
                        let mut before = tone(FRAME_SAMPLES * 20, count);
                        if !loud {
                            before.fill(0.0);
                        }
                        for frame in before.chunks(FRAME_SAMPLES * count) {
                            pipeline.process(frame.to_vec()).unwrap();
                        }
                        let what = format!("{quality:?} {channels:?} {noise_suppression:?}");
                        pipeline.cut(waiting).unwrap();
                        let mut rest = tone(waiting, count);
                        rest.resize(FRAME_SAMPLES * 20 * count, 0.0);
                        let mut peak = 0.0_f32;
                        for frame in rest.chunks(FRAME_SAMPLES * count) {
                            peak = peak.max(play(pipeline.process(frame.to_vec()).unwrap()));
                        }
                        assert!(peak < allowed, "{what}, {loud}, {waiting} waiting: {peak}");
                        if noise_suppression.is_none() {
                            pipeline.cut(0).unwrap();
                            let next = tone(FRAME_SAMPLES * 4, count);
                            let next = next.chunks(FRAME_SAMPLES * count);
                            let next = next.flat_map(|f| pipeline.process(f.to_vec()).unwrap());
                            assert!(play(next.collect()) > 0.05, "{what}: what follows is lost");
                        }
                    }
                }
            }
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

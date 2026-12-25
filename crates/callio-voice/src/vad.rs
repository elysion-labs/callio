//! Voice detection and the gate that decides which frames are sent.

use std::{collections::VecDeque, f32::consts::PI};

use earshot::{Detector, FRAME_SIZE};

use crate::codec::Channels;

/// Frames sent from before the trigger: 60 ms.
const PRE_ROLL: usize = 3;
/// Frames sent after the last voiced one: 300 ms.
const HANG_OVER: usize = 15;
/// 48 kHz to 16 kHz.
const DECIMATION: usize = 3;
const FILTER_TAPS: usize = 48;

/// Tells whether a 20 ms frame holds speech.
pub(crate) struct SpeechDetector {
    detector: Box<Detector>,
    filter: [f32; FILTER_TAPS],
    /// 48 kHz mono input, starting with the filter's history.
    input: Vec<f32>,
    /// 16 kHz audio waiting for a whole detector frame.
    pending: Vec<f32>,
    threshold: f32,
    score: f32,
}

impl SpeechDetector {
    /// `threshold` is the lowest speech probability that counts, from 0 to 1.
    pub(crate) fn new(threshold: f32) -> Self {
        Self {
            detector: Detector::default_boxed(),
            filter: low_pass(),
            input: vec![0.0; FILTER_TAPS - 1],
            pending: Vec::new(),
            threshold,
            score: 0.0,
        }
    }

    pub(crate) fn is_speech(&mut self, frame: &[f32], channels: Channels) -> bool {
        match channels {
            Channels::Mono => self.input.extend_from_slice(frame),
            Channels::Stereo => self.input.extend(
                frame
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| f32::midpoint(pair[0], pair[1])),
            ),
        }
        let windows = self.input.windows(FILTER_TAPS).step_by(DECIMATION);
        self.pending.extend(windows.map(|window| {
            window
                .iter()
                .zip(&self.filter)
                .map(|(a, b)| a * b)
                .sum::<f32>()
        }));
        self.input.drain(..self.input.len() - (FILTER_TAPS - 1));

        // A 20 ms frame completes one or two 16 ms detector frames.
        let mut best: Option<f32> = None;
        while self.pending.len() >= FRAME_SIZE {
            let score = self.detector.predict(&self.pending[..FRAME_SIZE]).as_f32();
            best = Some(best.map_or(score, |b| b.max(score)));
            self.pending.drain(..FRAME_SIZE);
        }
        self.score = best.unwrap_or(self.score);
        self.score >= self.threshold
    }
}

/// A Hann-windowed sinc with its cutoff at 7 kHz, which prevents aliasing.
fn low_pass() -> [f32; FILTER_TAPS] {
    const CUTOFF: f32 = 7_000.0 / 48_000.0;
    #[expect(clippy::cast_precision_loss, reason = "small tap indices")]
    let mut taps: [f32; FILTER_TAPS] = std::array::from_fn(|index| {
        let position = index as f32 - (FILTER_TAPS - 1) as f32 / 2.0;
        let sinc = (2.0 * PI * CUTOFF * position).sin() / (PI * position);
        let window = 0.5 - 0.5 * (2.0 * PI * index as f32 / (FILTER_TAPS - 1) as f32).cos();
        sinc * window
    });
    let sum: f32 = taps.iter().sum();
    for tap in &mut taps {
        *tap /= sum;
    }
    taps
}

/// Opens on speech, with enough before and after that no syllable is cut.
#[derive(Default)]
pub(crate) struct Gate {
    waiting: VecDeque<(u32, Vec<f32>)>,
    remaining: usize,
}

impl Gate {
    /// Takes one frame and returns those to send now, each with its timestamp.
    pub(crate) fn push(
        &mut self,
        timestamp: u32,
        frame: Vec<f32>,
        speech: bool,
    ) -> VecDeque<(u32, Vec<f32>)> {
        self.waiting.push_back((timestamp, frame));
        if speech {
            self.remaining = HANG_OVER;
        } else if self.remaining > 0 {
            self.remaining -= 1;
        } else {
            if self.waiting.len() > PRE_ROLL {
                self.waiting.pop_front();
            }
            return VecDeque::new();
        }
        std::mem::take(&mut self.waiting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(gate: &mut Gate, frame: u32, speech: bool) -> Vec<u32> {
        let frames = gate.push(frame, vec![], speech);
        frames.into_iter().map(|(timestamp, _)| timestamp).collect()
    }

    #[test]
    fn sends_60_ms_before_and_300_ms_after_speech() {
        let mut gate = Gate::default();
        for frame in 0..10 {
            assert!(sent(&mut gate, frame, false).is_empty());
        }
        assert_eq!(sent(&mut gate, 10, true), [7, 8, 9, 10]);
        for frame in 11..26 {
            assert_eq!(sent(&mut gate, frame, false), [frame]);
        }
        assert!(sent(&mut gate, 26, false).is_empty());
        assert_eq!(sent(&mut gate, 27, true), [26, 27]);
    }

    #[test]
    fn silence_is_not_speech() {
        let mut detector = SpeechDetector::new(0.5);
        let spoke = (0..100).any(|_| detector.is_speech(&[0.0; 1920], Channels::Stereo));
        assert!(!spoke);
    }

    #[test]
    fn low_pass_keeps_speech_and_removes_aliases() {
        let gain = |hz: f32| {
            let phase = |i: usize| 2.0 * PI * hz * i as f32 / 48_000.0;
            let taps = low_pass();
            let sum = |f: fn(f32) -> f32| -> f32 {
                taps.iter().enumerate().map(|(i, t)| t * f(phase(i))).sum()
            };
            sum(f32::sin).hypot(sum(f32::cos))
        };
        assert!((gain(1_000.0) - 1.0).abs() < 0.02);
        assert!(gain(10_000.0) < 0.01);
    }
}

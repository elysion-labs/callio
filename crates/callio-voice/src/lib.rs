//! Voice processing between the audio device and the network. This crate does no IO.
//!
//! Audio is 48 kHz `f32` in frames of 20 ms. Capture frames are interleaved in the
//! channel count the pipeline was made with; playback is always interleaved stereo.

mod capture;
mod codec;
mod denoise;
mod limiter;
mod mixer;
mod music;
mod playout;
mod soften;
mod spectrum;
mod vad;

use thiserror::Error;

pub use capture::{CaptureConfig, CapturePipeline, EncodedFrame, Meter, StepTimes};
pub use codec::{Channels, Quality};
pub use denoise::Suppressor;
pub use limiter::Limiter;
pub use mixer::Mixer;
pub use music::{MusicEncoder, MusicQuality};
pub use playout::{Playout, PlayoutReport};
pub use spectrum::{BANDS, Bands, Spectrum};

/// Sample rate of all audio in this crate.
pub const SAMPLE_RATE: u32 = 48_000;

/// Samples per channel in one 20 ms frame.
pub const FRAME_SAMPLES: usize = 960;

/// Length of a playback frame: 20 ms of interleaved stereo.
pub const PLAYBACK_FRAME: usize = FRAME_SAMPLES * 2;

/// Samples per channel in the 10 ms blocks the WebRTC components work on.
const BLOCK_SAMPLES: usize = FRAME_SAMPLES / 2;

/// Voice processing failed.
#[derive(Debug, Error)]
pub enum VoiceError {
    /// The Opus codec refused a setting or a frame.
    #[error("Opus codec")]
    Opus(#[from] opus::Error),
    /// The echo, noise or gain processing refused a frame.
    #[error("audio processing: {0}")]
    Processing(String),
    /// A frame does not have the length its channel count needs.
    #[error("expected a frame of {expected} samples, got {actual}")]
    FrameLength {
        /// Samples the frame must have.
        expected: usize,
        /// Samples it has.
        actual: usize,
    },
}

fn check_len(frame: &[f32], expected: usize) -> Result<(), VoiceError> {
    if frame.len() == expected {
        Ok(())
    } else {
        Err(VoiceError::FrameLength {
            expected,
            actual: frame.len(),
        })
    }
}

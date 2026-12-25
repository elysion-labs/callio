//! Opus settings for the two quality modes.

use opus::{Application, Bitrate, Encoder};

use crate::{SAMPLE_RATE, VoiceError};

/// Largest encoded frame, which matches the protocol's payload limit.
const MAX_ENCODED: usize = 1000;
/// Loss the encoder prepares for with forward error correction.
const EXPECTED_LOSS_PERCENT: i32 = 10;

/// What a sender's audio is tuned for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    /// Speech: mono at 32 kbps, with noise suppression and automatic gain.
    #[default]
    Voice,
    /// Music and studio microphones: up to stereo at 128 kbps, without them.
    HighFidelity,
}

/// Channel layout of a captured frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channels {
    /// One channel.
    Mono,
    /// Two interleaved channels.
    Stereo,
}

impl Channels {
    /// Number of channels.
    #[must_use]
    pub const fn count(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
        }
    }
}

pub(crate) fn encoder(quality: Quality, channels: Channels) -> Result<Encoder, VoiceError> {
    let (application, bitrate, dtx) = match quality {
        Quality::Voice => (Application::Voip, 32_000, true),
        Quality::HighFidelity => (Application::Audio, 128_000, false),
    };
    let channels = match channels {
        Channels::Mono => opus::Channels::Mono,
        Channels::Stereo => opus::Channels::Stereo,
    };
    let mut encoder = Encoder::new(SAMPLE_RATE, channels, application)?;
    encoder.set_bitrate(Bitrate::Bits(bitrate))?;
    encoder.set_inband_fec(true)?;
    encoder.set_packet_loss_perc(EXPECTED_LOSS_PERCENT)?;
    encoder.set_dtx(dtx)?;
    Ok(encoder)
}

pub(crate) fn encode(encoder: &mut Encoder, frame: &[f32]) -> Result<Vec<u8>, VoiceError> {
    Ok(encoder.encode_vec_float(frame, MAX_ENCODED)?)
}

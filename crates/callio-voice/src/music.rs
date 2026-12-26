//! What someone plays to everyone: encoded as it is, without what makes speech clear.

use opus::Encoder;

use crate::{
    Channels, EncodedFrame, FRAME_SAMPLES, Limiter, PLAYBACK_FRAME, Quality, VoiceError, check_len,
    codec,
};

/// Samples below this are silence, not quiet music: -100 dB.
const SILENCE: f32 = 1e-5;
/// Silence is sent for half a second, so that the end of a note is not cut.
const SILENT_FRAMES: u32 = 25;

/// Encodes stereo music. Nothing is sent while it is silent.
pub struct MusicEncoder {
    encoder: Encoder,
    limiter: Limiter,
    timestamp: u32,
    silent: u32,
}

impl MusicEncoder {
    /// # Errors
    ///
    /// Fails when the codec does not start.
    pub fn new() -> Result<Self, VoiceError> {
        Ok(Self {
            encoder: codec::encoder(Quality::HighFidelity, Channels::Stereo)?,
            limiter: Limiter::default(),
            timestamp: 0,
            // What did not begin needs no end.
            silent: SILENT_FRAMES,
        })
    }

    /// Encodes the next 20 ms of interleaved stereo, as loud as `gain` makes it. `frame`
    /// then holds what the others hear.
    ///
    /// # Errors
    ///
    /// Fails when the frame is not [`PLAYBACK_FRAME`] samples long.
    pub fn encode(
        &mut self,
        frame: &mut [f32],
        gain: f32,
    ) -> Result<Option<EncodedFrame>, VoiceError> {
        check_len(frame, PLAYBACK_FRAME)?;
        let timestamp = self.timestamp;
        self.timestamp = timestamp.wrapping_add(FRAME_SAMPLES as u32);
        for sample in frame.iter_mut() {
            *sample *= gain;
        }
        self.limiter.process(frame, 2);
        if frame.iter().all(|sample| sample.abs() < SILENCE) {
            self.silent = self.silent.saturating_add(1);
        } else {
            self.silent = 0;
        }
        if self.silent > SILENT_FRAMES {
            return Ok(None);
        }
        let payload = codec::encode(&mut self.encoder, frame)?;
        Ok(Some(EncodedFrame { timestamp, payload }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_nothing_during_silence_but_counts_its_time() {
        let mut encoder = MusicEncoder::new().unwrap();
        let mut encode = |level: f32| encoder.encode(&mut [level; PLAYBACK_FRAME], 1.0).unwrap();
        assert_eq!(encode(0.0), None, "nothing began");
        assert_eq!(encode(0.1).unwrap().timestamp, 960);
        let sent = (0..100).filter(|_| encode(0.0).is_some()).count();
        assert_eq!(sent, SILENT_FRAMES as usize);
        assert_eq!(encode(0.1).unwrap().timestamp, 960 * 102);
    }

    #[test]
    fn frames_have_one_length() {
        let mut encoder = MusicEncoder::new().unwrap();
        assert!(encoder.encode(&mut [0.0; 960], 1.0).is_err());
    }
}

//! Jitter buffer, decoder and loss concealment for one remote speaker.

use neteq::{
    AudioFrame, Config, NetEq, NetEqLifetimeStatistics, RtpHeader, RtpPacketInfo, SdpAudioFormat,
};

use crate::{BLOCK_SAMPLES, PLAYBACK_FRAME, SAMPLE_RATE};

const PAYLOAD_TYPE: u8 = 111;
/// Upper bound of the delay the buffer builds up on a bad network.
const MAX_DELAY_MS: i32 = 400;
/// Music may come later than a voice, which nobody answers. More delay hides more of what
/// the network does.
const MUSIC_DELAY_MS: (i32, i32) = (120, 800);

/// Turns one speaker's packets, in any order, into continuous stereo audio.
pub struct Playout {
    neteq: NetEq,
    block: AudioFrame,
    /// What was reported last.
    reported: NetEqLifetimeStatistics,
}

/// How the packets of one speaker came since the last report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlayoutReport {
    /// Delay the buffer aims for now.
    pub target_ms: u32,
    /// How long the sound really waited in the buffer, on average.
    pub waited_ms: u64,
    /// How much later than the fastest packets they came, on average.
    pub late_ms: u64,
    /// Packets that came.
    pub packets: u64,
    /// Packets that came too late or twice.
    pub discarded: u64,
    /// Audible sound that was made up for missing packets. The end of a sentence counts
    /// too.
    pub concealed_ms: u64,
    /// Sound left out to catch up.
    pub sped_up_ms: u64,
    /// Sound added to wait for more.
    pub slowed_down_ms: u64,
}

impl Default for Playout {
    fn default() -> Self {
        Self::with_delay(0, MAX_DELAY_MS)
    }
}

impl Playout {
    /// For music, with more delay.
    #[must_use]
    pub fn music() -> Self {
        Self::with_delay(MUSIC_DELAY_MS.0, MUSIC_DELAY_MS.1)
    }

    fn with_delay(least_ms: i32, most_ms: i32) -> Self {
        let mut neteq = NetEq::builder(Config {
            sample_rate_hz: SAMPLE_RATE as i32,
            min_delay_ms: least_ms,
            max_delay_ms: most_ms,
            enable_muted_state: true,
            ..Config::default()
        })
        .build();
        // Decoding to stereo also covers mono frames, so the output never changes layout.
        let stereo = [("stereo".to_owned(), "1".to_owned())]
            .into_iter()
            .collect();
        let format = SdpAudioFormat::with_parameters("opus", SAMPLE_RATE as i32, 2, stereo);
        let registered = neteq.register_payload_type(i32::from(PAYLOAD_TYPE), &format);
        assert!(registered, "the Opus decoder is built in");
        Self {
            neteq,
            block: AudioFrame::new(),
            reported: NetEqLifetimeStatistics::default(),
        }
    }

    /// Adds a received Opus frame. Invalid, late and repeated frames are ignored.
    pub fn insert(&mut self, seq: u32, timestamp: u32, payload: &[u8]) {
        let header = RtpHeader {
            marker_bit: false,
            payload_type: PAYLOAD_TYPE,
            // Truncation is intended: the buffer orders packets by the low 16 bits.
            sequence_number: seq as u16,
            timestamp,
            ssrc: 0,
        };
        // A refused frame is concealed like a lost one.
        let _ = self
            .neteq
            .insert_packet(&header, payload, RtpPacketInfo::new(&header, None));
    }

    /// Writes the next 20 ms of interleaved stereo.
    ///
    /// # Panics
    ///
    /// Panics when `out` is not [`PLAYBACK_FRAME`] samples long.
    pub fn pull(&mut self, out: &mut [f32]) {
        assert_eq!(out.len(), PLAYBACK_FRAME, "playback frame length");
        for block in out.as_chunks_mut::<{ BLOCK_SAMPLES * 2 }>().0 {
            block.fill(0.0);
            let ready = self.neteq.get_audio(&mut self.block, None).is_ok();
            if !ready || self.block.muted() || self.block.samples_per_channel != BLOCK_SAMPLES {
                continue;
            }
            let data = self.block.data();
            if self.block.num_channels == 2 {
                for (out, sample) in block.iter_mut().zip(data) {
                    *out = f32::from(*sample) / 32_768.0;
                }
            } else {
                for (out, sample) in block.as_chunks_mut::<2>().0.iter_mut().zip(data) {
                    out.fill(f32::from(*sample) / 32_768.0);
                }
            }
        }
    }

    /// Delay the buffer currently aims for.
    #[must_use]
    pub fn target_delay_ms(&self) -> u32 {
        u32::try_from(self.neteq.target_delay_ms()).unwrap_or(0)
    }

    /// Whether a packet ever came.
    #[must_use]
    pub fn has_started(&self) -> bool {
        self.neteq
            .lifetime_statistics()
            .jitter_buffer_packets_received
            > 0
    }

    /// What happened since the last call.
    pub fn take_report(&mut self) -> PlayoutReport {
        let now = self.neteq.lifetime_statistics();
        let last = std::mem::replace(&mut self.reported, now);
        let since = |of: fn(&NetEqLifetimeStatistics) -> u64| of(&now).saturating_sub(of(&last));
        let ms = |samples: u64| samples * 1_000 / u64::from(SAMPLE_RATE);
        let mean = |sum: u64, count: u64| sum.checked_div(count).unwrap_or(0);
        let packets = since(|s| s.jitter_buffer_packets_received);
        PlayoutReport {
            target_ms: self.target_delay_ms(),
            waited_ms: mean(
                since(|s| s.jitter_buffer_delay_ms),
                since(|s| s.jitter_buffer_emitted_count),
            ),
            late_ms: mean(since(|s| s.relative_packet_arrival_delay_ms), packets),
            packets,
            discarded: since(|s| s.packets_discarded),
            concealed_ms: ms(since(|s| {
                s.concealed_samples
                    .saturating_sub(s.silent_concealed_samples)
            })),
            sped_up_ms: ms(since(|s| s.removed_samples_for_acceleration)),
            slowed_down_ms: ms(since(|s| s.inserted_samples_for_deceleration)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;
    use crate::{CaptureConfig, CapturePipeline, Channels, EncodedFrame, FRAME_SAMPLES, Quality};

    fn tone(quality: Quality, channels: Channels, frames: usize) -> Vec<EncodedFrame> {
        let config = CaptureConfig {
            echo_cancellation: false,
            noise_suppression: None,
            automatic_gain: false,
            voice_threshold: None,
            ..CaptureConfig::new(quality, channels)
        };
        let mut pipeline = CapturePipeline::new(config).unwrap();
        (0..frames)
            .flat_map(|frame| {
                let samples = (0..FRAME_SAMPLES).flat_map(|i| {
                    let t = (frame * FRAME_SAMPLES + i) as f32 / 48_000.0;
                    vec![0.4 * (TAU * 440.0 * t).sin(); channels.count()]
                });
                pipeline.process(samples.collect()).unwrap()
            })
            .collect()
    }

    /// Share of the left channel's energy that is at 440 Hz.
    fn purity(audio: &[f32]) -> f32 {
        let left: Vec<f32> = audio.iter().step_by(2).copied().collect();
        let project = |f: fn(f32) -> f32| -> f32 {
            let phase = |i: usize| TAU * 440.0 * i as f32 / 48_000.0;
            left.iter().enumerate().map(|(i, s)| s * f(phase(i))).sum()
        };
        let energy: f32 = left.iter().map(|s| s * s).sum();
        2.0 * (project(f32::sin).powi(2) + project(f32::cos).powi(2))
            / (left.len() as f32 * energy.max(1e-9))
    }

    #[test]
    fn both_qualities_survive_encoding() {
        for (quality, channels) in [
            (Quality::Voice, Channels::Mono),
            (Quality::HighFidelity, Channels::Stereo),
        ] {
            let mut playout = Playout::default();
            let mut out = [0.0; PLAYBACK_FRAME];
            let mut worst = 1.0_f32;
            for (seq, frame) in tone(quality, channels, 100).iter().enumerate() {
                playout.insert(seq as u32, frame.timestamp, &frame.payload);
                playout.pull(&mut out);
                if seq >= 50 {
                    worst = worst.min(purity(&out));
                }
            }
            assert!(worst > 0.9, "{quality:?}: purity {worst}");
        }
    }

    #[test]
    fn loss_reordering_and_repeats_leave_no_gaps() {
        let mut frames: Vec<_> = tone(Quality::Voice, Channels::Mono, 300)
            .into_iter()
            .enumerate()
            .collect();
        for index in (10..290).step_by(9) {
            frames.swap(index, index + 1);
        }
        let mut playout = Playout::default();
        let mut out = [0.0; PLAYBACK_FRAME];
        let mut silent = 0;
        for (slot, (seq, frame)) in frames.iter().enumerate() {
            if slot % 20 != 7 {
                playout.insert(*seq as u32, frame.timestamp, &frame.payload);
            }
            if slot % 15 == 0 {
                playout.insert(*seq as u32, frame.timestamp, &frame.payload);
            }
            playout.pull(&mut out);
            assert!(out.iter().all(|s| s.abs() <= 1.0));
            let energy: f32 = out.iter().map(|s| s * s).sum::<f32>() / out.len() as f32;
            silent += usize::from(slot > 25 && energy < 0.001);
        }
        assert_eq!(silent, 0);
        assert!(playout.target_delay_ms() <= 400);
        let report = playout.take_report();
        assert_eq!(report.target_ms, playout.target_delay_ms());
        assert!(report.packets >= 285 && report.discarded > 0, "{report:?}");
        assert!(
            report.waited_ms > 0 && report.concealed_ms > 0,
            "{report:?}"
        );
        assert_eq!(playout.take_report().packets, 0);
    }

    #[test]
    fn garbage_and_long_gaps_are_silent() {
        let mut playout = Playout::default();
        let mut out = [1.0; PLAYBACK_FRAME];
        playout.pull(&mut out);
        assert!(out.iter().all(|s| *s == 0.0));
        for seq in 0..50_u32 {
            playout.insert(
                seq.wrapping_mul(7919),
                seq.wrapping_mul(0x1234_5678),
                &[0xff; 40],
            );
            playout.insert(seq, seq * 960, &[]);
            playout.pull(&mut out);
            assert!(out.iter().all(|s| s.abs() <= 1.0));
        }

        let mut playout = Playout::default();
        for (seq, frame) in tone(Quality::Voice, Channels::Mono, 20).iter().enumerate() {
            playout.insert(seq as u32, frame.timestamp, &frame.payload);
            playout.pull(&mut out);
        }
        for _ in 0..200 {
            playout.pull(&mut out);
        }
        assert!(out.iter().all(|s| s.abs() < 0.001));
    }
}

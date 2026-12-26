//! Combines all remote speakers into one playback stream.

use std::collections::HashMap;

use crate::{Limiter, PLAYBACK_FRAME, Playout, PlayoutReport};

const MAX_VOLUME: f32 = 2.0;

struct Speaker {
    playout: Playout,
    volume: f32,
    number: u32,
}

/// Decodes and mixes the speakers of a room.
pub struct Mixer {
    speakers: HashMap<u32, Speaker>,
    /// How many were added since the last [`clear`](Self::clear).
    added: u32,
    /// What someone plays to everyone.
    music: Option<Playout>,
    music_volume: f32,
    master: f32,
    limiter: Limiter,
}

impl Default for Mixer {
    fn default() -> Self {
        Self {
            speakers: HashMap::new(),
            added: 0,
            music: None,
            music_volume: 1.0,
            master: 1.0,
            limiter: Limiter::default(),
        }
    }
}

impl Mixer {
    /// Removes all speakers and the music.
    pub fn clear(&mut self) {
        self.speakers.clear();
        self.added = 0;
        self.music = None;
    }

    /// Sets the volume of everything, from 0 to 2. Values that are not finite are
    /// ignored.
    pub fn set_master(&mut self, volume: f32) {
        if volume.is_finite() {
            self.master = volume.clamp(0.0, MAX_VOLUME);
        }
    }

    /// Sets the volume of the music, from 0 to 2. Values that are not finite are ignored.
    pub fn set_music_volume(&mut self, volume: f32) {
        if volume.is_finite() {
            self.music_volume = volume.clamp(0.0, MAX_VOLUME);
        }
    }

    /// Gets ready for music from someone new, or ends it.
    pub fn set_music(&mut self, plays: bool) {
        self.music = plays.then(Playout::music);
    }

    /// Adds a received frame of the music. It is ignored while there is none.
    pub fn insert_music(&mut self, seq: u32, timestamp: u32, payload: &[u8]) {
        if let Some(music) = &mut self.music {
            music.insert(seq, timestamp, payload);
        }
    }

    /// Starts playing a sender at normal volume. Does nothing when it is known.
    pub fn add(&mut self, sender: u32) {
        self.speakers.entry(sender).or_insert_with(|| {
            self.added += 1;
            Speaker {
                playout: Playout::default(),
                volume: 1.0,
                number: self.added,
            }
        });
    }

    /// Stops playing a sender.
    pub fn remove(&mut self, sender: u32) {
        self.speakers.remove(&sender);
    }

    /// Sets a sender's volume, from 0 for muted to 2 for double. Values that are
    /// not finite are ignored.
    pub fn set_volume(&mut self, sender: u32, volume: f32) {
        if let Some(speaker) = self.speakers.get_mut(&sender)
            && volume.is_finite()
        {
            speaker.volume = volume.clamp(0.0, MAX_VOLUME);
        }
    }

    /// Adds a received frame. Frames of senders that were not added are ignored.
    pub fn insert(&mut self, sender: u32, seq: u32, timestamp: u32, payload: &[u8]) {
        if let Some(speaker) = self.speakers.get_mut(&sender) {
            speaker.playout.insert(seq, timestamp, payload);
        }
    }

    /// The delay that each speaker's buffer aims for, of those who said something.
    pub fn delays(&self) -> impl Iterator<Item = (u32, u32)> {
        let heard = self
            .speakers
            .iter()
            .filter(|(_, s)| s.playout.has_started());
        heard.map(|(sender, s)| (*sender, s.playout.target_delay_ms()))
    }

    /// How the packets of each speaker came since the last call. Speakers have numbers,
    /// in the order they were added since [`clear`](Self::clear), that say nothing about
    /// who they are.
    pub fn take_reports(&mut self) -> Vec<(u32, PlayoutReport)> {
        let speakers = self.speakers.values_mut();
        let reports = speakers.map(|s| (s.number, s.playout.take_report()));
        let mut reports: Vec<_> = reports.collect();
        reports.sort_unstable_by_key(|(number, _)| *number);
        reports
    }

    /// The same of the music, if there is some.
    pub fn take_music_report(&mut self) -> Option<PlayoutReport> {
        self.music.as_mut().map(Playout::take_report)
    }

    /// Writes the next 20 ms of interleaved stereo. Returns the music in it as it came,
    /// at any volume.
    ///
    /// # Panics
    ///
    /// Panics when `out` is not [`PLAYBACK_FRAME`] samples long.
    pub fn mix(&mut self, out: &mut [f32]) -> Option<[f32; PLAYBACK_FRAME]> {
        assert_eq!(out.len(), PLAYBACK_FRAME, "playback frame length");
        out.fill(0.0);
        let mut one = [0.0; PLAYBACK_FRAME];
        for speaker in self.speakers.values_mut() {
            speaker.playout.pull(&mut one);
            for (out, sample) in out.iter_mut().zip(&one) {
                *out += sample * speaker.volume * self.master;
            }
        }
        let music = self.music.as_mut().map(|music| {
            music.pull(&mut one);
            for (out, sample) in out.iter_mut().zip(&one) {
                *out += sample * self.music_volume * self.master;
            }
            one
        });
        self.limiter.process(out, 2);
        music
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CaptureConfig, CapturePipeline, Channels, FRAME_SAMPLES, Quality};

    #[test]
    fn mixes_known_speakers_without_clipping_and_honors_volume() {
        let config = CaptureConfig {
            echo_cancellation: false,
            voice_threshold: None,
            ..CaptureConfig::new(Quality::HighFidelity, Channels::Mono)
        };
        let mut pipeline = CapturePipeline::new(config).unwrap();
        let mut mixer = Mixer::default();
        for sender in 1..=8 {
            mixer.add(sender);
        }
        let mut out = [0.0; PLAYBACK_FRAME];
        let mut peak = 0.0_f32;
        let mut play = |mixer: &mut Mixer, seq: u32| {
            let wave = (0..FRAME_SAMPLES).map(|i| 0.8 * (i as f32 * 0.052_36).sin());
            for frame in pipeline.process(wave.collect()).unwrap() {
                for sender in 1..=9 {
                    mixer.insert(sender, seq, frame.timestamp, &frame.payload);
                }
            }
            mixer.mix(&mut out);
            out.iter().fold(0.0_f32, |max, s| max.max(s.abs()))
        };
        for seq in 0..50 {
            peak = peak.max(play(&mut mixer, seq));
        }
        assert!((0.9..=0.98).contains(&peak), "peak {peak}");

        for sender in 1..=7 {
            mixer.set_volume(sender, 0.0);
        }
        mixer.set_volume(8, f32::NAN);
        mixer.remove(8);
        assert_eq!(play(&mut mixer, 50), 0.0);

        assert_eq!(mixer.delays().count(), 7);
        let reports = mixer.take_reports();
        let numbers: Vec<_> = reports.iter().map(|(number, _)| *number).collect();
        assert_eq!(numbers, [1, 2, 3, 4, 5, 6, 7]);
        assert!(reports.iter().all(|(_, report)| report.packets == 51));
        mixer.clear();
        mixer.add(9);
        assert_eq!(mixer.delays().count(), 0, "nothing came from them yet");
        assert_eq!(mixer.take_reports()[0].0, 1);
    }

    #[test]
    fn music_has_its_own_volume() {
        let mut encoder = crate::MusicEncoder::new(crate::MusicQuality::High).unwrap();
        let mut mixer = Mixer::default();
        mixer.set_music(true);
        let mut out = [0.0; PLAYBACK_FRAME];
        let peak = |audio: &[f32]| audio.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
        let mut play = |mixer: &mut Mixer, seq: u32| {
            let mut wave = [0.0; PLAYBACK_FRAME];
            for (i, frame) in wave.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                frame.fill(0.5 * (i as f32 * 0.052_36).sin());
            }
            let frame = encoder.encode(&mut wave, 1.0).unwrap().unwrap();
            mixer.insert_music(seq, frame.timestamp, &frame.payload);
            let music = mixer.mix(&mut out);
            (peak(&out), music.map(|music| peak(&music)))
        };
        for seq in 0..50 {
            play(&mut mixer, seq);
        }
        mixer.set_music_volume(0.5);
        let (heard, came) = play(&mut mixer, 50);
        let came = came.unwrap();
        assert!((0.4..0.6).contains(&came), "came {came}");
        assert!((heard - came / 2.0).abs() < 0.02, "heard {heard}");
        mixer.set_music(false);
        assert_eq!(play(&mut mixer, 51), (0.0, None));
    }
}

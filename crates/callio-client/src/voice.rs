//! The voice thread: moves audio between the devices and the connection.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use bytes::Bytes;
use callio_audio_device::{
    AudioBackend, AudioError, AudioSelection, AudioSession, Capture, DeviceList, OpenRequest,
};
use callio_proto::{VoiceFlags, VoiceHeader, VoicePacket};
use callio_voice::{
    CaptureConfig, CapturePipeline, Channels, FRAME_SAMPLES, Mixer, PLAYBACK_FRAME, Quality,
};
use quinn::Connection;
use tracing::warn;

use crate::{AecKind, AudioState, Shared, VoiceSettings, update};

/// Well under the 20 ms of a frame, so audio never waits long.
const POLL: Duration = Duration::from_millis(4);
/// Playback kept ahead of the device: 40 ms.
const PLAYBACK_AHEAD: usize = 2 * PLAYBACK_FRAME;
const DEVICE_SCAN: Duration = Duration::from_secs(1);
/// How long someone counts as speaking after their last packet.
const SPEAKING: Duration = Duration::from_millis(250);

/// Where voice goes.
pub(crate) struct VoiceLink {
    pub(crate) connection: Connection,
    pub(crate) room: u32,
    pub(crate) me: u32,
}

pub(crate) enum Command {
    /// Starts or ends a stay in a room. Forgets all speakers.
    Link(Option<VoiceLink>),
    /// Turns the devices on or off. They stay on while a lost connection is restored.
    Active(bool),
    /// Gives the devices up for a while, such as during a phone call.
    Hold(bool),
    AddSpeaker(u32),
    RemoveSpeaker(u32),
    Packet(Bytes),
    Muted(bool),
    Volume {
        sender: u32,
        volume: f32,
    },
    Select(AudioSelection),
    Settings(VoiceSettings),
    Devices(Result<DeviceList, AudioError>),
    Stop,
}

/// Reports the devices every second until the worker is gone.
pub(crate) fn watch_devices(backend: &dyn AudioBackend, worker: &Sender<Command>) {
    while worker.send(Command::Devices(backend.devices())).is_ok() {
        thread::sleep(DEVICE_SCAN);
    }
}

struct Microphone {
    capture: Capture,
    pipeline: CapturePipeline,
    /// Position of the pipeline's start on this client's timeline.
    offset: u32,
}

pub(crate) struct Worker {
    backend: Arc<dyn AudioBackend>,
    selection: AudioSelection,
    settings: VoiceSettings,
    shared: Shared,
    session: Option<AudioSession>,
    microphone: Option<Microphone>,
    mixer: Mixer,
    link: Option<VoiceLink>,
    active: bool,
    held: bool,
    muted: bool,
    seq: u32,
    /// Samples captured so far. It never goes back, also when the device changes.
    timeline: u32,
    speaking: HashMap<u32, Instant>,
}

impl Worker {
    pub(crate) fn new(
        backend: Arc<dyn AudioBackend>,
        selection: AudioSelection,
        settings: VoiceSettings,
        shared: Shared,
    ) -> Self {
        Self {
            backend,
            selection,
            settings,
            shared,
            session: None,
            microphone: None,
            mixer: Mixer::default(),
            link: None,
            active: false,
            held: false,
            muted: false,
            seq: 0,
            timeline: 0,
            speaking: HashMap::new(),
        }
    }

    pub(crate) fn run(mut self, commands: &Receiver<Command>) {
        loop {
            match commands.recv_timeout(POLL) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.send_microphone();
            self.fill_playback();
            self.show_speakers();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Link(link) => {
                self.link = link;
                self.mixer = Mixer::default();
                self.speaking.clear();
            }
            Command::Active(active) => {
                if self.active != active {
                    self.active = active;
                    self.open();
                }
            }
            Command::Hold(held) => {
                if self.held != held {
                    self.held = held;
                    update(&self.shared, |s| s.held = held);
                    self.open();
                }
            }
            Command::AddSpeaker(sender) => self.mixer.add(sender),
            Command::RemoveSpeaker(sender) => {
                self.mixer.remove(sender);
                self.speaking.remove(&sender);
            }
            Command::Packet(datagram) => self.receive(&datagram),
            Command::Muted(muted) => {
                self.muted = muted;
                update(&self.shared, |s| s.muted = muted);
            }
            Command::Volume { sender, volume } => self.mixer.set_volume(sender, volume),
            Command::Select(selection) => {
                self.selection = selection;
                self.open();
            }
            Command::Settings(settings) => {
                self.settings = settings;
                self.open();
            }
            Command::Devices(Ok(devices)) => {
                let mut changed = false;
                update(&self.shared, |s| {
                    changed = s.audio.route() != self.selection.resolve(&devices);
                    s.audio.devices = devices;
                });
                let lost = self.session.as_ref().is_none_or(AudioSession::is_lost);
                if changed || (self.runs() && lost) {
                    self.open();
                }
            }
            Command::Devices(Err(error)) => warn!("could not list audio devices: {error}"),
            Command::Stop => {}
        }
    }

    fn receive(&mut self, datagram: &[u8]) {
        let Some(link) = &self.link else { return };
        let Ok(packet) = VoicePacket::decode(datagram) else {
            return;
        };
        let header = packet.header;
        // Encrypted voice is for a later version.
        if header.room == link.room && header.sender != link.me && header.epoch == 0 {
            self.mixer
                .insert(header.sender, header.seq, header.timestamp, packet.payload);
            self.speaking.insert(header.sender, Instant::now());
        }
    }

    fn runs(&self) -> bool {
        self.active && !self.held
    }

    /// Opens the devices for the current selection, replacing the streams in use.
    fn open(&mut self) {
        // The old streams must end first: some devices allow only one.
        self.microphone = None;
        self.session = None;
        let mut audio = AudioState::default();
        update(&self.shared, |s| audio.devices = s.audio.devices.clone());
        let route = self.selection.resolve(&audio.devices);
        let request = OpenRequest {
            route: route.clone(),
            stereo: self.settings.quality == Quality::HighFidelity,
            system_aec: self.settings.prefer_system_aec,
        };
        audio.input = route.input;
        audio.output = route.output;
        if !self.runs() {
            update(&self.shared, |s| s.audio = audio);
            return;
        }
        let mut session = self.backend.open(&request);
        match session.capture.take() {
            Some(Ok(capture)) => match self.microphone(capture) {
                Ok(microphone) => {
                    audio.aec = Some(if microphone.capture.system_aec {
                        AecKind::System
                    } else {
                        AecKind::Software
                    });
                    self.microphone = Some(microphone);
                }
                Err(error) => audio.input_error = Some(AudioError(error.to_string())),
            },
            Some(Err(error)) => audio.input_error = Some(error),
            None => {}
        }
        if let Some(Err(error)) = &session.playback {
            audio.output_error = Some(error.clone());
        }
        self.session = Some(session);
        update(&self.shared, |s| s.audio = audio);
    }

    fn microphone(&self, capture: Capture) -> Result<Microphone, callio_voice::VoiceError> {
        let channels = if capture.channels == 2 {
            Channels::Stereo
        } else {
            Channels::Mono
        };
        let pipeline = CapturePipeline::new(CaptureConfig {
            echo_cancellation: !capture.system_aec,
            voice_threshold: self.settings.voice_threshold,
            ..CaptureConfig::new(self.settings.quality, channels)
        })?;
        Ok(Microphone {
            capture,
            pipeline,
            offset: self.timeline,
        })
    }

    fn send_microphone(&mut self) {
        let Some(microphone) = &mut self.microphone else {
            return;
        };
        let stereo = microphone.capture.channels == 2;
        let length = FRAME_SAMPLES * microphone.capture.channels;
        while microphone.capture.samples.slots() >= length {
            let mut frame = vec![0.0; length];
            let _ = microphone.capture.samples.pop_entire_slice(&mut frame);
            self.timeline = self.timeline.wrapping_add(FRAME_SAMPLES as u32);
            // Processing goes on while muted, so the echo canceller stays adapted.
            let encoded = match microphone.pipeline.process(frame) {
                Ok(encoded) => encoded,
                Err(error) => {
                    warn!("could not process the microphone: {error}");
                    continue;
                }
            };
            let Some(link) = self.link.as_ref().filter(|_| !self.muted) else {
                continue;
            };
            for frame in encoded {
                let mut flags = VoiceFlags::SPEAKING;
                flags.set(VoiceFlags::STEREO, stereo);
                let header = VoiceHeader {
                    room: link.room,
                    sender: link.me,
                    epoch: 0,
                    seq: self.seq,
                    timestamp: microphone.offset.wrapping_add(frame.timestamp),
                    flags,
                };
                self.seq = self.seq.wrapping_add(1);
                let payload = &frame.payload;
                if let Ok(datagram) = (VoicePacket { header, payload }).encode() {
                    // Voice is best effort. A broken connection is noticed elsewhere.
                    let _ = link.connection.send_datagram(datagram.into());
                }
                self.speaking.insert(link.me, Instant::now());
            }
        }
    }

    fn fill_playback(&mut self) {
        let Some(Ok(playback)) = self.session.as_mut().and_then(|s| s.playback.as_mut()) else {
            return;
        };
        let capacity = playback.buffer().capacity();
        while capacity - playback.slots() < PLAYBACK_AHEAD {
            let mut frame = [0.0; PLAYBACK_FRAME];
            self.mixer.mix(&mut frame);
            if let Some(microphone) = &mut self.microphone
                && let Err(error) = microphone.pipeline.push_render(&frame)
            {
                warn!("could not process the playback: {error}");
            }
            if playback.push_entire_slice(&frame).is_err() {
                return;
            }
        }
    }

    fn show_speakers(&mut self) {
        self.speaking.retain(|_, last| last.elapsed() < SPEAKING);
        let stale = self
            .shared
            .borrow()
            .members
            .iter()
            .any(|(sender, member)| member.speaking != self.speaking.contains_key(sender));
        if stale {
            update(&self.shared, |s| {
                for (sender, member) in &mut s.members {
                    member.speaking = self.speaking.contains_key(sender);
                }
            });
        }
    }
}

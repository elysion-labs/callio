//! The voice thread: moves audio between the devices and the connection.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use bytes::Bytes;
use callio_audio_device::{
    AudioBackend, AudioError, AudioSelection, AudioSession, Capture, DeviceList, OpenRequest,
    Route, Tap,
};
use callio_proto::{VoiceFlags, VoiceHeader, VoicePacket};
use callio_voice::{
    BANDS, Bands, CaptureConfig, CapturePipeline, Channels, EncodedFrame, FRAME_SAMPLES, Meter,
    Mixer, MusicEncoder, PLAYBACK_FRAME, Quality, SAMPLE_RATE, Spectrum,
};
use quinn::Connection;
use tokio::sync::{mpsc::WeakUnboundedSender, watch};
use tracing::{info, warn};

use crate::{
    AecKind, AecMode, AudioState, ClientConfig, Event, Shared, Talk, VoiceSettings,
    connection::Request,
    reminder::Reminder,
    sound::{Player, Sound},
    stats::{self, Stats},
    update,
};

/// Well under the 20 ms of a frame, so audio never waits long.
const POLL: Duration = Duration::from_millis(4);
/// Playback kept ahead of the device: 40 ms.
const PLAYBACK_AHEAD: usize = 2 * PLAYBACK_FRAME;
const AHEAD_MS: u32 = 40;
/// The speech probability that counts when the user chose none.
const LIKELY_SPEECH: f32 = 0.5;
/// How often the delays are shown.
const MEASURE: Duration = Duration::from_secs(2);
const DEVICE_SCAN: Duration = Duration::from_secs(1);
/// How long someone counts as speaking after their last packet.
const SPEAKING: Duration = Duration::from_millis(250);
/// What is still on its way to the ear when a sound was written to the device.
const PLAYBACK_DELAY: Duration = Duration::from_millis(100);
/// Captured frames that are processed before the playback and the commands get their turn.
/// More than one, to catch up after a pause.
const FRAMES_PER_TURN: usize = 3;
/// How often the picture of the music changes: often enough for the eye.
const LOOK: Duration = Duration::from_millis(40);
/// Voice packets that wait for the worker: a third of a second from a full room. It takes
/// them every few milliseconds, except while it opens devices.
const PACKETS: usize = 512;
/// How soon a device that did not open is tried again. The time doubles up to the longest.
const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(32);

/// Voice that arrived and waits for the worker. The oldest goes when there is too much,
/// so it never delays a command.
#[derive(Default)]
pub(crate) struct Arrivals(Mutex<VecDeque<(Instant, Bytes)>>);

impl Arrivals {
    /// Returns whether the worker has to be told, with [`Command::Voice`].
    pub(crate) fn push(&self, packet: Bytes) -> bool {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if waiting.len() == PACKETS {
            waiting.pop_front();
        }
        waiting.push_back((Instant::now(), packet));
        waiting.len() == 1
    }

    fn take(&self) -> VecDeque<(Instant, Bytes)> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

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
    /// Runs the devices outside a room too and measures the microphone.
    Monitor(bool),
    /// Runs only the output outside a room, to try sounds.
    Preview(bool),
    Play(Sound),
    /// A sound effect that someone in the room plays.
    Effect {
        sender: u32,
        samples: Vec<f32>,
    },
    /// Tells the user what happens to the music. As loud as they want to hear `user`,
    /// who may have left.
    Cue {
        user: Option<u32>,
        samples: Vec<f32>,
    },
    /// Something for this user alone, also outside a room. Nothing ends the effects.
    Here(Vec<f32>),
    AddSpeaker {
        sender: u32,
        user: u32,
    },
    RemoveSpeaker(u32),
    /// There are [`Arrivals`].
    Voice,
    Muted(bool),
    Deafened(bool),
    Pushed(bool),
    Volume {
        user: u32,
        volume: f32,
    },
    Select(AudioSelection),
    Settings(VoiceSettings),
    /// Who plays something to the room, by sender.
    Player(Option<u32>),
    /// What this client plays. The number comes back with its end.
    Tapped {
        number: u64,
        tap: Tap,
    },
    /// Measures what is played.
    Watch(bool),
    Devices(Result<DeviceList, AudioError>),
    Stop,
}

/// Drops it elsewhere: that waits for the thread that records, and the call must not.
pub(crate) fn retire(tap: Option<Tap>) {
    if let Some(tap) = tap {
        thread::spawn(move || drop(tap));
    }
}

/// Reports the devices every second until the worker is gone.
pub(crate) fn watch_devices(backend: &dyn AudioBackend, worker: &Sender<Command>) {
    while worker.send(Command::Devices(backend.devices())).is_ok() {
        thread::sleep(DEVICE_SCAN);
    }
}

/// The devices that are needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    Nothing,
    Playback,
    Both,
}

/// When to try a device again that did not open.
#[derive(Clone, Copy)]
struct Retry {
    at: Instant,
    pause: Duration,
}

impl Retry {
    fn after(last: Option<Self>) -> Self {
        let pause = last.map_or(FIRST_RETRY, |last| (last.pause * 2).min(LAST_RETRY));
        Self {
            at: Instant::now() + pause,
            pause,
        }
    }
}

struct Microphone {
    capture: Capture,
    pipeline: CapturePipeline,
    /// Position of the pipeline's start on this client's timeline.
    offset: u32,
}

/// What this client plays to the room.
struct Playing {
    /// None once it ended, until something else comes or the server agrees, and while the
    /// call is held.
    tap: Option<Tap>,
    number: u64,
    encoder: MusicEncoder,
    seq: u32,
    /// What comes out of the speakers besides the call, for the echo canceller.
    aloud: VecDeque<f32>,
}

/// Where the worker tells what happens.
pub(crate) struct Reports {
    pub(crate) shared: Shared,
    pub(crate) meter: watch::Sender<Meter>,
    pub(crate) bands: watch::Sender<Bands>,
    /// Does not keep the connection.
    pub(crate) requests: WeakUnboundedSender<Request>,
}

pub(crate) struct Worker {
    backend: Arc<dyn AudioBackend>,
    selection: AudioSelection,
    settings: VoiceSettings,
    shared: Shared,
    arrivals: Arc<Arrivals>,
    session: Option<AudioSession>,
    retry: Option<Retry>,
    microphone: Option<Microphone>,
    mixer: Mixer,
    link: Option<VoiceLink>,
    active: bool,
    held: bool,
    monitoring: bool,
    previewing: bool,
    muted: bool,
    reminder: Reminder,
    deafened: bool,
    pushed: bool,
    /// Accounts by sender, for the volumes.
    speakers: HashMap<u32, u32>,
    volumes: HashMap<u32, f32>,
    meter: watch::Sender<Meter>,
    /// Who plays to the room.
    player: Option<u32>,
    playing: Option<Playing>,
    watching: bool,
    spectrum: Spectrum,
    looked: Instant,
    /// When the delays were shown last.
    measured: Instant,
    bands: watch::Sender<Bands>,
    requests: WeakUnboundedSender<Request>,
    sounds: Player,
    /// When the devices, no longer needed, have played the last sound.
    closing: Option<Instant>,
    seq: u32,
    /// Samples captured so far. It never goes back, also when the device changes.
    timeline: u32,
    speaking: HashMap<u32, Instant>,
    stats: Stats,
    /// Whether the output device got something to play since it was opened.
    filled: bool,
}

impl Worker {
    pub(crate) fn new(
        backend: Arc<dyn AudioBackend>,
        config: &ClientConfig,
        arrivals: Arc<Arrivals>,
        reports: Reports,
    ) -> Self {
        let mut mixer = Mixer::default();
        mixer.set_master(config.voice.output_volume);
        mixer.set_music_volume(config.voice.music_volume);
        Self {
            backend,
            selection: config.audio.clone(),
            settings: config.voice,
            shared: reports.shared,
            arrivals,
            session: None,
            retry: None,
            microphone: None,
            mixer,
            link: None,
            active: false,
            held: false,
            monitoring: false,
            previewing: false,
            muted: false,
            reminder: Reminder::default(),
            deafened: false,
            pushed: false,
            speakers: HashMap::new(),
            volumes: config.volumes.clone(),
            meter: reports.meter,
            player: None,
            playing: None,
            watching: false,
            spectrum: Spectrum::default(),
            looked: Instant::now(),
            measured: Instant::now(),
            bands: reports.bands,
            requests: reports.requests,
            sounds: Player::default(),
            closing: None,
            seq: 0,
            timeline: 0,
            speaking: HashMap::new(),
            stats: Stats::default(),
            filled: false,
        }
    }

    pub(crate) fn run(mut self, commands: &Receiver<Command>) {
        let mut next = None;
        loop {
            let command = next.take().map_or_else(|| commands.recv_timeout(POLL), Ok);
            match command {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Command::Settings(mut settings)) => {
                    // Opening the devices takes a while. Of the settings that came
                    // meanwhile only the last ones count.
                    next = loop {
                        match commands.try_recv() {
                            Ok(Command::Settings(newer)) => settings = newer,
                            Ok(other) => break Some(other),
                            Err(_) => break None,
                        }
                    };
                    self.change(settings);
                }
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.stats.turn(Instant::now());
            self.send_microphone();
            self.send_music();
            self.fill_playback();
            self.show_speakers();
            self.show_music();
            if self.closing.is_some_and(|end| Instant::now() >= end) {
                self.open();
            }
            if self.stats.is_due() {
                self.report();
            }
            self.show_delays();
        }
    }

    /// Writes to the log how the call went lately.
    fn report(&mut self) {
        // Also outside a room, or the next one would count them.
        if let Some(microphone) = &mut self.microphone {
            self.stats.add_steps(microphone.pipeline.take_times());
        }
        if self.link.is_some() {
            self.stats.report(&self.mixer.take_reports());
            if let Some(report) = self.mixer.take_music_report() {
                stats::speaker("music", &report);
            }
        } else {
            self.stats = Stats::default();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Link(link) => {
                self.report();
                self.send_microphone();
                self.link = link;
                self.cut();
                self.sounds.end_effects();
                self.mixer.clear();
                self.set_player(None);
                self.speakers.clear();
                self.speaking.clear();
                update(&self.shared, |s| s.waits.clear());
            }
            Command::Active(active) => {
                let before = self.need();
                self.active = active;
                self.run_or_close(before);
            }
            Command::Hold(held) => {
                if self.held != held {
                    self.held = held;
                    if held && let Some(playing) = &mut self.playing {
                        // The connection brings another one when the call goes on.
                        retire(playing.tap.take());
                        playing.aloud.clear();
                    }
                    update(&self.shared, |s| s.held = held);
                    self.open();
                }
            }
            Command::Monitor(monitoring) => {
                let before = self.need();
                self.monitoring = monitoring;
                self.run_or_close(before);
            }
            Command::Preview(previewing) => {
                let before = self.need();
                self.previewing = previewing;
                self.run_or_close(before);
            }
            Command::Play(sound) => self.play(sound),
            Command::Effect { sender, samples } => self.play_effect(sender, samples),
            Command::Cue { user, samples } => {
                if self.link.is_some() {
                    self.play_of(user, samples);
                }
            }
            Command::Here(samples) if samples.is_empty() => self.sounds.end_effects(),
            Command::Here(samples) => self.play_of(None, samples),
            Command::AddSpeaker { sender, user } => {
                self.mixer.add(sender);
                self.speakers.insert(sender, user);
                if let Some(volume) = self.volumes.get(&user) {
                    self.mixer.set_volume(sender, *volume);
                }
            }
            Command::RemoveSpeaker(sender) => {
                self.mixer.remove(sender);
                self.speakers.remove(&sender);
                self.speaking.remove(&sender);
            }
            Command::Voice => {
                for (arrived, datagram) in self.arrivals.take() {
                    self.stats.arrival.add(arrived.elapsed());
                    self.receive(&datagram);
                }
            }
            // What was captured before still counts as it was then.
            Command::Muted(muted) => {
                self.send_microphone();
                self.switch(muted, self.muted);
                let silent = self.is_silent();
                self.muted = muted;
                self.cut_after(silent);
            }
            Command::Deafened(deafened) => {
                self.switch(deafened, self.deafened);
                self.deafened = deafened;
            }
            Command::Pushed(pushed) => {
                self.send_microphone();
                let silent = self.is_silent();
                self.pushed = pushed;
                self.cut_after(silent);
            }
            Command::Volume { user, volume } => {
                self.volumes.insert(user, volume);
                for (sender, _) in self.speakers.iter().filter(|(_, u)| **u == user) {
                    self.mixer.set_volume(*sender, volume);
                }
                self.sounds.set_volume(user, volume);
            }
            Command::Select(selection) => {
                self.selection = selection;
                self.retry = None;
                self.open();
            }
            Command::Settings(settings) => self.change(settings),
            Command::Player(player) => self.set_player(player),
            // It was on its way already.
            Command::Tapped { tap, .. } if self.held => retire(Some(tap)),
            Command::Tapped { number, tap } => self.play_from(number, tap),
            Command::Watch(watching) => self.watching = watching,
            Command::Devices(Ok(devices)) => {
                let mut changed = false;
                update(&self.shared, |s| {
                    changed = s.audio.route() != self.selection.resolve(&devices);
                    s.audio.devices = devices;
                });
                let lost = self.session.as_ref().is_none_or(AudioSession::is_lost);
                if changed || (self.runs() && lost) {
                    self.open();
                } else {
                    self.try_again();
                }
            }
            Command::Devices(Err(error)) => warn!("could not list audio devices: {error}"),
            Command::Stop => {}
        }
    }

    /// Whether the user does not want the microphone to be sent now.
    fn is_silent(&self) -> bool {
        self.muted || (self.settings.talk == Talk::Push && !self.pushed)
    }

    /// Keeps what was captured in silence from being sent, if that just ended.
    fn cut_after(&mut self, silent: bool) {
        if silent && !self.is_silent() {
            self.cut();
        }
    }

    /// Makes sure that nothing the microphone captured until now is sent from now on.
    fn cut(&mut self) {
        let Some(microphone) = &mut self.microphone else {
            return;
        };
        let waiting = microphone.capture.samples.slots() / microphone.capture.channels;
        if let Err(error) = microphone.pipeline.cut(waiting) {
            warn!("could not start the microphone again: {error}");
            // The devices open again with the next look at them.
            self.microphone = None;
            self.session = None;
        }
    }

    /// Applies settings, interrupting the audio only for those that need it.
    fn change(&mut self, settings: VoiceSettings) {
        let mode = std::mem::discriminant(&self.settings.talk);
        let mode_changes = mode != std::mem::discriminant(&settings.talk);
        if mode_changes {
            self.send_microphone();
        }
        self.apply(settings);
        if mode_changes {
            // What a threshold held back too.
            self.cut();
        }
    }

    fn apply(&mut self, settings: VoiceSettings) {
        let before = std::mem::replace(&mut self.settings, settings);
        self.mixer.set_master(settings.output_volume);
        self.mixer.set_music_volume(settings.music_volume);
        if let Some(playing) = &mut self.playing
            && before.share_quality != settings.share_quality
            && let Err(error) = playing.encoder.set_quality(settings.share_quality)
        {
            warn!("could not change the quality of what plays: {error}");
        }
        if settings.sounds.own && !before.sounds.own {
            self.play(Sound::On);
        }
        if settings.sounds.members && !before.sounds.members {
            self.play(Sound::Joined);
        }
        if settings.mute_reminder && !before.mute_reminder {
            self.play(Sound::Unheard);
        }
        if (before.quality, before.aec) != (settings.quality, settings.aec) {
            self.open();
            return;
        }
        let steps = |s: &VoiceSettings| {
            let noise = s.noise_suppression;
            (noise, s.automatic_gain, s.soften, s.limiter)
        };
        if steps(&before) == steps(&settings) {
            if let Some(microphone) = &mut self.microphone {
                let threshold = voice_threshold(&settings);
                microphone.pipeline.adjust(threshold, settings.input_volume);
            }
        } else if let Some(microphone) = self.microphone.take() {
            match self.microphone(microphone.capture) {
                Ok(microphone) => {
                    self.microphone = Some(microphone);
                    // The new one does not know what still waits and must not be sent.
                    self.cut();
                }
                Err(error) => {
                    let error = AudioError(error.to_string());
                    update(&self.shared, |s| s.audio.input_error = Some(error));
                }
            }
        }
    }

    fn receive(&mut self, datagram: &[u8]) {
        let Some(link) = &self.link else { return };
        let Ok(packet) = VoicePacket::decode(datagram) else {
            self.stats.refused += 1;
            return;
        };
        let header = packet.header;
        // Encrypted voice is for a later version.
        if header.room != link.room || header.sender == link.me || header.epoch != 0 {
            return;
        }
        if header.flags.contains(VoiceFlags::MUSIC) {
            if self.player == Some(header.sender) {
                self.mixer
                    .insert_music(header.seq, header.timestamp, packet.payload);
                self.stats.received += 1;
            }
        } else {
            self.mixer
                .insert(header.sender, header.seq, header.timestamp, packet.payload);
            self.speaking.insert(header.sender, Instant::now());
            self.stats.received += 1;
        }
    }

    fn need(&self) -> Need {
        if self.held {
            Need::Nothing
        } else if self.active || self.monitoring {
            Need::Both
        } else if self.previewing {
            Need::Playback
        } else {
            Need::Nothing
        }
    }

    fn runs(&self) -> bool {
        self.need() != Need::Nothing
    }

    /// Plays a sound that the user wants to hear, if the devices run.
    fn play(&mut self, sound: Sound) {
        let wanted = match sound {
            Sound::Test => true,
            Sound::Unheard => self.settings.mute_reminder,
            Sound::Joined | Sound::Departed => self.settings.sounds.members && !self.deafened,
            _ => self.settings.sounds.own,
        };
        let playback = self.session.as_ref().and_then(|s| s.playback.as_ref());
        if wanted && playback.is_some_and(Result::is_ok) {
            self.sounds.play(sound);
        }
    }

    /// Plays an effect as loud as the user wants to hear its sender.
    fn play_effect(&mut self, sender: u32, samples: Vec<f32>) {
        // It may come when this client or the sender already left.
        let user = match (&self.link, self.speakers.get(&sender)) {
            (Some(link), _) if link.me == sender => None,
            (Some(_), Some(user)) => Some(*user),
            _ => return,
        };
        self.play_of(user, samples);
    }

    /// Plays samples as loud as the user wants to hear `user`.
    fn play_of(&mut self, user: Option<u32>, samples: Vec<f32>) {
        let volume = user.and_then(|user| self.volumes.get(&user).copied());
        let volume = volume.unwrap_or(1.0);
        let playback = self.session.as_ref().and_then(|s| s.playback.as_ref());
        if volume > 0.0 && playback.is_some_and(Result::is_ok) {
            self.sounds.play_effect(samples, user, volume);
        }
    }

    /// Confirms that the microphone or the sound was turned off or on.
    fn switch(&mut self, off: bool, was_off: bool) {
        if off != was_off {
            self.play(if off { Sound::Off } else { Sound::On });
        }
    }

    /// Opens or closes the devices after a change of [`need`](Self::need). The last sound
    /// may end first, but the microphone stops at once.
    fn run_or_close(&mut self, before: Need) {
        if before == self.need() {
            return;
        }
        let rest = self.sounds.remaining();
        if !self.runs() && !rest.is_zero() {
            self.microphone = None;
            self.closing = Some(Instant::now() + rest + PLAYBACK_DELAY);
            update(&self.shared, |s| s.audio.aec = None);
        } else {
            self.open();
        }
    }

    /// Tries a device again that did not open, when it is time. Another app may have used
    /// it, or the user may have allowed the microphone.
    fn try_again(&mut self) {
        if !self.runs() || self.retry.is_none_or(|retry| Instant::now() < retry.at) {
            return;
        }
        let playback = self.session.as_ref().and_then(|s| s.playback.as_ref());
        if playback.is_some_and(Result::is_ok) {
            // The microphone alone first: what plays goes on while that still fails.
            let mut request = self.request();
            request.route.output = None;
            let opened = self.backend.open(&request).capture;
            if !matches!(opened, Some(Ok(_))) {
                self.retry = Some(Retry::after(self.retry));
                return;
            }
        }
        self.open();
    }

    fn request(&self) -> OpenRequest {
        let mut route = self.selection.resolve(&self.shared.borrow().audio.devices);
        if self.need() == Need::Playback {
            route.input = None;
        }
        OpenRequest {
            route,
            stereo: self.settings.quality == Quality::HighFidelity,
            system_aec: self.settings.aec == AecMode::System,
        }
    }

    /// Opens the devices for the current selection, replacing the streams in use.
    fn open(&mut self) {
        // The old streams must end first: some devices allow only one.
        self.microphone = None;
        self.session = None;
        self.closing = None;
        self.filled = false;
        let mut audio = AudioState::default();
        let mut last = Route::default();
        update(&self.shared, |s| {
            audio.devices = s.audio.devices.clone();
            audio.system_aec = s.audio.system_aec;
            last = s.audio.route();
        });
        let route = self.selection.resolve(&audio.devices);
        if route != last {
            audio.system_aec = None;
        }
        audio.input = route.input;
        audio.output = route.output;
        if !self.runs() {
            self.retry = None;
            self.sounds.clear();
            update(&self.shared, |s| s.audio = audio);
            return;
        }
        let started = Instant::now();
        let mut session = self.backend.open(&self.request());
        let failed =
            matches!(session.capture, Some(Err(_))) || matches!(session.playback, Some(Err(_)));
        self.retry = failed.then(|| Retry::after(self.retry));
        match session.capture.take() {
            Some(Ok(capture)) => match self.microphone(capture) {
                Ok(microphone) => {
                    if self.settings.aec == AecMode::System {
                        audio.system_aec = Some(microphone.capture.system_aec);
                    }
                    audio.aec = match self.settings.aec {
                        AecMode::Off => None,
                        _ if microphone.capture.system_aec => Some(AecKind::System),
                        _ => Some(AecKind::Software),
                    };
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
        // The names of devices may tell who owns them.
        info!(
            took_ms = started.elapsed().as_millis(),
            chosen_input = self.selection.input.is_some(),
            chosen_output = self.selection.output.is_some(),
            channels = self.microphone.as_ref().map(|m| m.capture.channels),
            input_error = ?audio.input_error,
            output_error = ?audio.output_error,
            output_kind = self.backend.output_kind(&audio.route()),
            input_buffer_ms = self.microphone.as_ref().map(|m| buffer_ms(m.capture.buffer)),
            output_buffer_ms = buffer_ms(session.playback_buffer),
            quality = ?self.settings.quality,
            aec = ?audio.aec,
            noise = ?self.settings.noise_suppression,
            "devices opened"
        );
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
            echo_cancellation: !capture.system_aec && self.settings.aec != AecMode::Off,
            noise_suppression: self.settings.noise_suppression,
            automatic_gain: self.settings.automatic_gain,
            soften: self.settings.soften,
            limiter: self.settings.limiter,
            gain: self.settings.input_volume,
            voice_threshold: voice_threshold(&self.settings),
            ..CaptureConfig::new(self.settings.quality, channels)
        })?;
        Ok(Microphone {
            capture,
            pipeline,
            offset: self.timeline,
        })
    }

    fn send_microphone(&mut self) {
        let silent = self.is_silent();
        let Some(microphone) = &mut self.microphone else {
            return;
        };
        let stereo = microphone.capture.channels == 2;
        let length = FRAME_SAMPLES * microphone.capture.channels;
        let mut unheard = false;
        for _ in 0..FRAMES_PER_TURN {
            if microphone.capture.samples.slots() < length {
                break;
            }
            let mut frame = vec![0.0; length];
            let _ = microphone.capture.samples.pop_entire_slice(&mut frame);
            self.timeline = self.timeline.wrapping_add(FRAME_SAMPLES as u32);
            // Processing goes on while muted, so the echo canceller stays adapted.
            let started = Instant::now();
            let encoded = microphone.pipeline.process(frame);
            self.stats.capture.add(started.elapsed());
            let encoded = match encoded {
                Ok(encoded) => encoded,
                Err(error) => {
                    warn!("could not process the microphone: {error}");
                    continue;
                }
            };
            if self.monitoring {
                self.meter.send_replace(microphone.pipeline.meter());
            }
            if self.muted && !self.deafened && self.link.is_some() {
                let threshold = voice_threshold(&self.settings).unwrap_or(LIKELY_SPEECH);
                let speech = microphone.pipeline.meter().speech >= threshold;
                unheard |= self.reminder.hear(speech);
            } else {
                self.reminder = Reminder::default();
            }
            let Some(link) = self.link.as_ref().filter(|_| !silent) else {
                // Nobody may hear later what was said now.
                microphone.pipeline.forget();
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
                    match link.connection.send_datagram(datagram.into()) {
                        Ok(()) => self.stats.sent += 1,
                        Err(_) => self.stats.refused += 1,
                    }
                }
                self.speaking.insert(link.me, Instant::now());
            }
        }
        if unheard && self.settings.mute_reminder {
            self.play(Sound::Unheard);
            update(&self.shared, |s| {
                let number = s.unheard.as_ref().map_or(1, |last| last.number + 1);
                s.unheard = Some(Event { number, value: () });
            });
        }
    }

    /// Gets ready for what someone plays, or ends it.
    fn set_player(&mut self, player: Option<u32>) {
        self.player = player;
        self.end_playing();
        let me = self.link.as_ref().map(|link| link.me);
        self.mixer.set_music(player.is_some() && player != me);
        self.spectrum.clear();
        self.bands.send_replace([0.0; BANDS]);
    }

    /// Plays `tap` to the room. For the others, something else is the same stream.
    fn play_from(&mut self, number: u64, tap: Tap) {
        if let Some(playing) = &mut self.playing {
            retire(playing.tap.replace(tap));
            playing.number = number;
            playing.aloud.clear();
            return;
        }
        match MusicEncoder::new(self.settings.share_quality) {
            Ok(encoder) => {
                self.playing = Some(Playing {
                    tap: Some(tap),
                    number,
                    encoder,
                    seq: 0,
                    aloud: VecDeque::new(),
                });
            }
            Err(error) => warn!("could not play to the others: {error}"),
        }
    }

    fn end_playing(&mut self) {
        retire(self.playing.take().and_then(|playing| playing.tap));
    }

    /// Sends what other programs play.
    fn send_music(&mut self) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        let Some(tap) = &mut playing.tap else {
            return;
        };
        for _ in 0..FRAMES_PER_TURN {
            if tap.samples.slots() < PLAYBACK_FRAME {
                break;
            }
            let mut frame = [0.0; PLAYBACK_FRAME];
            let _ = tap.samples.pop_entire_slice(&mut frame);
            playing.aloud.extend(frame);
            let late = playing.aloud.len().saturating_sub(PLAYBACK_AHEAD);
            playing.aloud.drain(..late);
            let encoded = playing
                .encoder
                .encode(&mut frame, self.settings.share_volume);
            if self.watching {
                self.spectrum.push(&frame);
            }
            let (Some(link), Ok(Some(EncodedFrame { timestamp, payload }))) = (&self.link, encoded)
            else {
                continue;
            };
            let header = VoiceHeader {
                room: link.room,
                sender: link.me,
                epoch: 0,
                seq: playing.seq,
                timestamp,
                flags: VoiceFlags::MUSIC | VoiceFlags::STEREO,
            };
            playing.seq = playing.seq.wrapping_add(1);
            let payload = &payload;
            if let Ok(datagram) = (VoicePacket { header, payload }).encode() {
                match link.connection.send_datagram(datagram.into()) {
                    Ok(()) => self.stats.sent += 1,
                    Err(_) => self.stats.refused += 1,
                }
            }
        }
        if tap.is_lost() {
            info!("what this client plays ended");
            retire(playing.tap.take());
            let number = playing.number;
            if let Some(requests) = self.requests.upgrade() {
                let _ = requests.send(Request::SourceEnded(number));
            }
        }
    }

    fn show_music(&mut self) {
        if self.watching && self.player.is_some() && self.looked.elapsed() >= LOOK {
            self.looked = Instant::now();
            let bands = self.spectrum.look();
            self.bands.send_if_modified(|shown| {
                let changed = *shown != bands;
                *shown = bands;
                changed
            });
        }
    }

    fn fill_playback(&mut self) {
        let Some(Ok(playback)) = self.session.as_mut().and_then(|s| s.playback.as_mut()) else {
            return;
        };
        let capacity = playback.buffer().capacity();
        if self.filled && playback.slots() == capacity {
            self.stats.underruns += 1;
        }
        self.filled = true;
        while capacity - playback.slots() < PLAYBACK_AHEAD {
            let mut frame = [0.0; PLAYBACK_FRAME];
            let started = Instant::now();
            let music = self.mixer.mix(&mut frame);
            self.stats.playback.add(started.elapsed());
            if self.watching
                && let Some(music) = music
            {
                self.spectrum.push(&music);
            }
            if self.deafened {
                frame.fill(0.0);
            }
            let volume = self.settings.output_volume;
            self.sounds.add_to(&mut frame, volume);
            let effects = if self.deafened {
                0.0
            } else {
                volume * self.settings.sounds.effects
            };
            self.sounds.add_effects_to(&mut frame, effects);
            if playback.push_entire_slice(&frame).is_err() {
                return;
            }
            // The microphone hears this too, and it is already on its way to the others.
            if let Some(playing) = &mut self.playing {
                let count = playing.aloud.len().min(frame.len());
                for (sample, aloud) in frame.iter_mut().zip(playing.aloud.drain(..count)) {
                    *sample += aloud;
                }
            }
            if let Some(microphone) = &mut self.microphone
                && let Err(error) = microphone.pipeline.push_render(&frame)
            {
                warn!("could not process the playback: {error}");
            }
        }
    }

    /// Shows how long the voice of each speaker waits on this device before it plays.
    fn show_delays(&mut self) {
        if self.link.is_none() || self.measured.elapsed() < MEASURE {
            return;
        }
        self.measured = Instant::now();
        let waits = self.mixer.delays();
        let waits = waits.map(|(sender, ms)| (sender, ms + AHEAD_MS)).collect();
        update(&self.shared, |s| s.waits = waits);
    }

    fn show_speakers(&mut self) {
        self.speaking.retain(|_, last| last.elapsed() < SPEAKING);
        let Some(link) = &self.link else { return };
        // The server tells who speaks in the other rooms, and here too while no voice
        // arrives.
        let here = |sender: &u32| {
            *sender == link.me || (!self.deafened && self.speakers.contains_key(sender))
        };
        let shown = &self.shared.borrow().speaking.clone();
        let stale = shown.iter().filter(|s| here(s)).count() != self.speaking.len()
            || self.speaking.keys().any(|sender| !shown.contains(sender));
        if stale {
            update(&self.shared, |s| {
                s.speaking.retain(|sender| !here(sender));
                s.speaking.extend(self.speaking.keys());
            });
        }
    }
}

/// How much sound so many frames are.
fn buffer_ms(frames: u32) -> u32 {
    frames * 1_000 / SAMPLE_RATE
}

fn voice_threshold(settings: &VoiceSettings) -> Option<f32> {
    match settings.talk {
        Talk::Voice(threshold) => Some(threshold),
        Talk::Push | Talk::Always => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_much_voice_pushes_out_the_oldest() {
        let arrivals = Arrivals::default();
        let packet = |number: usize| Bytes::from(number.to_string());
        assert!(arrivals.push(packet(0)), "the worker sleeps");
        for number in 1..=PACKETS {
            assert!(!arrivals.push(packet(number)), "it was told already");
        }
        let waiting = arrivals.take();
        assert_eq!(waiting.len(), PACKETS);
        assert_eq!(waiting[0].1, packet(1));
        assert!(arrivals.push(packet(0)));
    }

    #[test]
    fn retries_become_rare() {
        let mut retry = None;
        let pauses = [(); 7].map(|()| {
            let next = Retry::after(retry);
            retry = Some(next);
            next.pause.as_secs()
        });
        assert_eq!(pauses, [2, 4, 8, 16, 32, 32, 32]);
    }
}

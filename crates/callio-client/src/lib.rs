//! The Callio client without a user interface: one server connection, voice, and
//! automatic reconnection.

mod connection;
mod voice;

use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, mpsc as std_mpsc},
    thread::{self, JoinHandle},
};

use callio_audio_device::Route;
pub use callio_audio_device::{AudioBackend, AudioError, AudioSelection, DeviceInfo, DeviceList};
pub use callio_proto::ErrorCode;
pub use callio_transport::Fingerprint;
pub use callio_voice::Quality;
use tokio::sync::{mpsc, watch};

/// How the microphone is processed and sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceSettings {
    /// Codec quality.
    pub quality: Quality,
    /// Lowest speech probability that sends audio, or `None` to send always.
    pub voice_threshold: Option<f32>,
    /// Prefer the system's echo cancellation. Software takes over where it is missing.
    pub prefer_system_aec: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            quality: Quality::Voice,
            voice_threshold: Some(0.5),
            prefer_system_aec: true,
        }
    }
}

/// How to reach a server and start.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Host and port, such as `voice.example.com:7340`.
    pub server: String,
    /// The certificate to trust.
    pub fingerprint: Fingerprint,
    /// Display name.
    pub name: String,
    /// Devices to use.
    pub audio: AudioSelection,
    /// Microphone settings.
    pub voice: VoiceSettings,
}

/// Something the user asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Enter a room. It is entered again after a reconnection.
    Join(u32),
    /// Leave the room.
    Leave,
    /// Stop or resume sending the microphone.
    SetMuted(bool),
    /// Release or take back the audio devices while staying in the room.
    SetHeld(bool),
    /// Set a member's volume, from 0 to 2.
    SetVolume {
        /// Whose volume.
        sender: u32,
        /// 1 is normal.
        volume: f32,
    },
    /// Use other devices.
    SelectAudio(AudioSelection),
    /// Change the microphone settings.
    SetVoice(VoiceSettings),
}

/// Whether the server is reachable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ConnectionState {
    /// The first connection is being made.
    #[default]
    Connecting,
    /// Connected.
    Online,
    /// The connection was lost and is being made again.
    Reconnecting {
        /// Attempts since the loss, starting at 1.
        attempt: u32,
    },
    /// Stopped for good. A new client is needed.
    Failed(Failure),
}

/// Why the client gave up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The server's certificate is not the trusted one.
    FingerprintMismatch,
    /// The server refused the client.
    Refused(ErrorCode),
}

/// Quality of a member's link to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// Round-trip time in milliseconds.
    pub rtt_ms: u32,
    /// Lost packets per thousand.
    pub loss_permille: u16,
}

/// Someone in the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberState {
    /// Display name.
    pub name: String,
    /// Link quality, once measured.
    pub link: Option<Link>,
    /// Voice was sent within the last moments.
    pub speaking: bool,
}

/// Which echo canceller runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AecKind {
    /// The system's, usually in hardware or the driver.
    System,
    /// Callio's own.
    Software,
}

/// The audio devices. They run only while the client is in a room and not held.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioState {
    /// Devices to choose from.
    pub devices: DeviceList,
    /// Identifier of the input in use, or that a call would use.
    pub input: Option<String>,
    /// Identifier of the output in use, or that a call would use.
    pub output: Option<String>,
    /// The echo canceller, `None` while no microphone runs.
    pub aec: Option<AecKind>,
    /// Why the microphone does not work.
    pub input_error: Option<AudioError>,
    /// Why playback does not work.
    pub output_error: Option<AudioError>,
}

impl AudioState {
    fn route(&self) -> Route {
        Route {
            input: self.input.clone(),
            output: self.output.clone(),
        }
    }
}

/// Everything a user interface shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Reachability of the server.
    pub connection: ConnectionState,
    /// This client's identifier in [`members`](Self::members).
    pub me: Option<u32>,
    /// The room this client is in.
    pub room: Option<u32>,
    /// The room's members by identifier.
    pub members: BTreeMap<u32, MemberState>,
    /// The last request the server refused. Cleared by the next join.
    pub refused: Option<ErrorCode>,
    /// The microphone is not sent.
    pub muted: bool,
    /// The audio devices are released, such as during a phone call.
    pub held: bool,
    /// Devices.
    pub audio: AudioState,
}

type Shared = Arc<watch::Sender<Snapshot>>;

/// Changes the snapshot and wakes watchers only when something is different.
fn update(shared: &Shared, change: impl FnOnce(&mut Snapshot)) {
    shared.send_if_modified(|snapshot| {
        let before = snapshot.clone();
        change(snapshot);
        *snapshot != before
    });
}

/// A running client. Dropping it disconnects.
pub struct Client {
    snapshot: watch::Receiver<Snapshot>,
    rooms: mpsc::UnboundedSender<Option<u32>>,
    voice: std_mpsc::Sender<voice::Command>,
    threads: Vec<JoinHandle<()>>,
}

impl Client {
    /// Starts connecting in the background.
    ///
    /// # Errors
    ///
    /// Fails when the system cannot start the client's threads.
    pub fn start(config: ClientConfig, audio: Arc<dyn AudioBackend>) -> io::Result<Self> {
        let (shared, snapshot) = watch::channel(Snapshot::default());
        let shared = Arc::new(shared);
        let (rooms, wanted_rooms) = mpsc::unbounded_channel();
        let (voice, voice_commands) = std_mpsc::channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        let worker = voice::Worker::new(
            Arc::clone(&audio),
            config.audio.clone(),
            config.voice,
            Arc::clone(&shared),
        );
        let monitor = voice.clone();
        let mut threads = vec![
            thread::Builder::new()
                .name("callio-voice".to_owned())
                .spawn(move || worker.run(&voice_commands))?,
        ];
        thread::Builder::new()
            .name("callio-devices".to_owned())
            .spawn(move || voice::watch_devices(&*audio, &monitor))?;
        let connection = connection::Connector::new(config, shared, voice.clone());
        threads.push(
            thread::Builder::new()
                .name("callio-net".to_owned())
                .spawn(move || runtime.block_on(connection.run(wanted_rooms)))?,
        );
        Ok(Self {
            snapshot,
            rooms,
            voice,
            threads,
        })
    }

    /// Carries out a request. The result shows in the snapshot.
    pub fn command(&self, command: Command) {
        // Sending fails only after the client failed for good, when nothing is left to do.
        match command {
            Command::Join(room) => drop(self.rooms.send(Some(room))),
            Command::Leave => drop(self.rooms.send(None)),
            Command::SetMuted(muted) => self.tell(voice::Command::Muted(muted)),
            Command::SetHeld(held) => self.tell(voice::Command::Hold(held)),
            Command::SetVolume { sender, volume } => {
                self.tell(voice::Command::Volume { sender, volume });
            }
            Command::SelectAudio(selection) => self.tell(voice::Command::Select(selection)),
            Command::SetVoice(settings) => self.tell(voice::Command::Settings(settings)),
        }
    }

    fn tell(&self, command: voice::Command) {
        let _ = self.voice.send(command);
    }

    /// The current state and its changes.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Snapshot> {
        self.snapshot.clone()
    }

    /// Disconnects and waits until the server was told, for up to a second.
    pub fn shutdown(mut self) {
        let threads = std::mem::take(&mut self.threads);
        drop(self);
        for thread in threads {
            let _ = thread.join();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // The connection ends because its room channel closes with the client.
        self.tell(voice::Command::Stop);
    }
}

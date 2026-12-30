//! The Callio client without a user interface: one server connection, voice, and
//! automatic reconnection.

mod connection;
mod cue;
mod effect;
mod emoji;
mod greeting;
mod impact;
pub mod party;
mod reminder;
mod sound;
mod stats;
mod synth;
mod voice;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc as std_mpsc,
    },
    thread::{self, JoinHandle},
};

use bytes::Bytes;
use callio_audio_device::Route;
pub use callio_audio_device::{
    AudioBackend, AudioError, AudioSelection, DeviceInfo, DeviceList, Output, Picture, Program,
    Source, Sources,
};
use callio_proto::ClientMessage;
pub use callio_proto::{
    Account, Auth, AvatarId, ErrorCode, MAX_AVATAR, MAX_NAME, MAX_ROOM_NAME, MIN_PASSWORD, Member,
    OpenInvite, Person, Presence, Role, Room, RoomSettings, Secret, ServerInfo, Token,
};
pub use callio_transport::{Fingerprint, Link as Invite, ParseLinkError as ParseInviteError};
pub use callio_voice::{BANDS, Bands, Meter, MusicQuality, Quality, Suppressor};
pub use effect::Effect;
pub use emoji::Emoji;
pub use greeting::{ServerAddress, SignInError, look_up, sign_in};
use tokio::sync::{mpsc, oneshot, watch};

use crate::{
    connection::{Request, Wish},
    sound::Sound,
};

/// Who removes the echo of the speakers from the microphone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AecMode {
    /// The system. Callio takes over where it cannot.
    #[default]
    System,
    /// Callio.
    Software,
    /// Nobody. For headphones.
    Off,
}

/// When the microphone is sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Talk {
    /// While the speech probability is at least this, from 0 to 1.
    Voice(f32),
    /// While a key is held, see [`Command::SetPushed`].
    Push,
    /// Always.
    Always,
}

/// Which sounds play besides the voices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sounds {
    /// What this client does: entering, leaving, muting, and losing the connection.
    pub own: bool,
    /// Others entering and leaving the room. Not while deafened.
    pub members: bool,
    /// The volume of the sound effects that people play, from 0 to 1. Not while deafened.
    pub effects: f32,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            own: true,
            members: true,
            effects: 0.7,
        }
    }
}

/// How sound is processed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceSettings {
    /// Codec quality.
    pub quality: Quality,
    /// Echo cancellation.
    pub aec: AecMode,
    /// Take out background noise.
    pub noise_suppression: Option<Suppressor>,
    /// Even out the speaker's level.
    pub automatic_gain: bool,
    /// Turn down shrill sounds.
    pub soften: bool,
    /// Hold down sudden loud sounds.
    pub limiter: bool,
    /// When the microphone is sent.
    pub talk: Talk,
    /// The microphone's volume, from 0 to 2.
    pub input_volume: f32,
    /// The volume of everyone together, from 0 to 2.
    pub output_volume: f32,
    /// The volume of what someone else plays, from 0 to 2. At 0 it is not even received.
    pub music_volume: f32,
    /// How loud the others get what this client plays, from 0 to 2.
    pub share_volume: f32,
    /// How good it sounds.
    pub share_quality: MusicQuality,
    /// Short sounds for what happens. Turning some on plays one of them.
    pub sounds: Sounds,
    /// Tell the user when they speak while muted, with a sound and
    /// [`Snapshot::unheard`]. Not while deafened. Turning it on plays the sound.
    pub mute_reminder: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            quality: Quality::Voice,
            aec: AecMode::System,
            noise_suppression: Some(Suppressor::default()),
            automatic_gain: true,
            soften: true,
            limiter: true,
            talk: Talk::Voice(0.5),
            input_volume: 1.0,
            output_volume: 1.0,
            music_volume: 1.0,
            share_volume: 1.0,
            share_quality: MusicQuality::default(),
            sounds: Sounds::default(),
            mute_reminder: true,
        }
    }
}

/// How to reach a server and start.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// The server.
    pub server: ServerAddress,
    /// The token that [`sign_in`] gave.
    pub token: Token,
    /// Devices to use.
    pub audio: AudioSelection,
    /// Sound settings.
    pub voice: VoiceSettings,
    /// Volumes by account, from 0 to 2. Others are at 1.
    pub volumes: HashMap<u32, f32>,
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
    /// Stop or resume playing the others.
    SetDeafened(bool),
    /// Hold or release the key of [`Talk::Push`].
    SetPushed(bool),
    /// Release or take back the audio devices while staying in the room. What this client
    /// plays to the room pauses too, without giving up its turn.
    SetHeld(bool),
    /// Run the devices outside a room too and measure the microphone, see
    /// [`Client::meter`].
    SetMonitoring(bool),
    /// Run only the output outside a room, to try sounds.
    SetPreviewing(bool),
    /// Play a short sound to try the output. It needs running devices.
    PlayChime,
    /// Play samples only here, such as those of a [`party`]. They need running devices. None
    /// end the effects that play.
    PlayHere(Vec<f32>),
    /// Play a sound effect to everyone in the room. This client hears it too, once the
    /// server passed it on.
    PlayEffect(Effect),
    /// Show an emoji to everyone in the room, this client too.
    SendEmoji(Emoji),
    /// Throw an emoji at someone in the room. Everyone there sees it, and hears it hit
    /// when it [is special](Emoji::hits). Only when [`Snapshot::throws`].
    Throw {
        /// At whom, by sender.
        to: u32,
        /// Which one.
        emoji: Emoji,
    },
    /// Play what other programs play to everyone in the room. Only when
    /// [`Snapshot::music`]. [`Snapshot::player`] tells when it runs, and it goes on after a
    /// reconnection. Whoever plays already changes to it.
    Play {
        /// Where it comes from.
        source: Source,
        /// What the others are told that plays.
        title: Option<String>,
    },
    /// End what someone plays, by sender. Only managers may end what others play.
    StopPlaying(u32),
    /// Measure what is played, see [`Client::bands`].
    SetWatching(bool),
    /// Set someone's volume, from 0 to 2.
    SetVolume {
        /// Whose account.
        user: u32,
        /// 1 is normal.
        volume: f32,
    },
    /// Use other devices.
    SelectAudio(AudioSelection),
    /// Change the sound settings.
    SetVoice(VoiceSettings),
    /// Create a room.
    CreateRoom(RoomSettings),
    /// Change a room.
    EditRoom(u32, RoomSettings),
    /// Delete a room.
    DeleteRoom(u32),
    /// Appoint or dismiss an admin.
    SetRole(u32, Role),
    /// Ask for an invite, which shows in [`Snapshot::invite`]. A private room's invite
    /// opens it.
    CreateInvite(Option<u32>),
    /// Use an invite to a private room. [`Snapshot::invite_used`] tells what it opened.
    UseInvite(String),
    /// Use a JPEG as the avatar, or none.
    SetAvatar(Option<Vec<u8>>),
    /// Ask for every account, which shows in [`Snapshot::people`]. Only managers may.
    ListPeople,
    /// Take someone out of their room, by sender.
    Kick(u32),
    /// Delete an account.
    RemoveAccount(u32),
    /// Give an account a random password, which shows in [`Snapshot::new_password`].
    ResetPassword(u32),
    /// Change this account's password and sign out its other devices.
    /// [`Snapshot::password_changed`] tells when it is done.
    ChangePassword {
        /// The current password.
        old: Secret,
        /// The new one.
        new: Secret,
    },
    /// Ask for the invites that still work, which show in [`Snapshot::invites`].
    ListInvites,
    /// Make an invite useless.
    RevokeInvite(u32),
}

/// How [`Client::sign_out`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum SignOut {
    /// The server does not take the token any more.
    Revoked,
    /// The server did not answer in time or could not do it. The token may still work.
    Unconfirmed,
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
    Failed(SignInError),
}

/// Quality of a member's link to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// Round-trip time in milliseconds.
    pub rtt_ms: u32,
    /// Lost packets per thousand.
    pub loss_permille: u16,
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
    /// The echo canceller, `None` while no microphone runs or it is off.
    pub aec: Option<AecKind>,
    /// Whether the system cancels echo on these devices, once that was tried.
    pub system_aec: Option<bool>,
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

/// Why a request did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// The server refused it.
    Refused(ErrorCode),
    /// There is no connection.
    Offline,
    /// This device does not give the sound that [`Command::Play`] asked for, or not any
    /// more.
    NoSource,
}

/// Something that happened. Its number tells it from an equal one before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event<T> {
    /// Counts up with each event.
    pub number: u64,
    /// What happened.
    pub value: T,
}

/// A sound effect that someone plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Played {
    /// Who plays it.
    pub sender: u32,
    /// Which one.
    pub effect: Effect,
}

/// An emoji that someone sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    /// Who sends it.
    pub from: u32,
    /// At whom it is thrown.
    pub to: Option<u32>,
    /// Which one.
    pub emoji: Emoji,
    /// It answers the applause of the other in time: they give each other a high five.
    pub high_five: bool,
}

/// An invite that this client made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInvite {
    /// The private room that it opens.
    pub room: Option<u32>,
    /// What to pass on.
    pub link: Invite,
}

/// The password that an account got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPassword {
    /// Whose.
    pub user: u32,
    /// Nobody can look it up later.
    pub password: Secret,
}

/// Everything a user interface shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Reachability of the server.
    pub connection: ConnectionState,
    /// The account signed in to, once connected.
    pub account: Option<Account>,
    /// This client's sender among the members.
    pub me: Option<u32>,
    /// The server program's version. An older server does not tell it, and does not
    /// manage accounts, passwords and invites either.
    pub server_version: Option<String>,
    /// Every room this account can see. Kept while the connection is lost.
    pub rooms: Vec<Room>,
    /// The room the user wants to be in.
    pub room: Option<u32>,
    /// Whether the server put this client into [`room`](Self::room).
    pub joined: bool,
    /// Links of the members of this client's room, once measured.
    pub links: BTreeMap<u32, Link>,
    /// How many milliseconds the voice of each speaker waits on this device before the
    /// system gets it, of those who spoke since this client came.
    pub waits: BTreeMap<u32, u32>,
    /// The client programs' versions by sender, of the people in sight. An older client
    /// does not tell its own. `None` until a server that knows them tells some.
    pub versions: Option<BTreeMap<u32, String>>,
    /// The senders that speak, in any room.
    pub speaking: BTreeSet<u32>,
    /// The last request that did not work.
    pub problem: Option<Event<Problem>>,
    /// The last invite this client asked for.
    pub invite: Option<Event<NewInvite>>,
    /// The private room that the last invite this client used opens, or `None` when that
    /// invite only makes accounts.
    pub invite_used: Option<Event<Option<u32>>>,
    /// Every account, as of the last time this client asked.
    pub people: Option<Vec<Person>>,
    /// The invites that still work, as of the last time this client asked.
    pub invites: Option<Vec<OpenInvite>>,
    /// The last password that this client reset.
    pub new_password: Option<Event<NewPassword>>,
    /// This account's password was changed.
    pub password_changed: Option<Event<()>>,
    /// The last sound effect in this client's room.
    pub effect: Option<Event<Played>>,
    /// The last few emoji in this client's room, the newest last.
    pub emojis: Vec<Event<Sent>>,
    /// The server passes on what people throw at each other.
    pub throws: bool,
    /// The server passes on what people play to each other.
    pub music: bool,
    /// Who plays something to this client's room, maybe itself.
    pub player: Option<u32>,
    /// What they play, if it has a name.
    pub title: Option<String>,
    /// The microphone is not sent.
    pub muted: bool,
    /// The user spoke while muted, see [`VoiceSettings::mute_reminder`].
    pub unheard: Option<Event<()>>,
    /// The others are not played.
    pub deafened: bool,
    /// The audio devices are released, such as during a phone call.
    pub held: bool,
    /// Devices.
    pub audio: AudioState,
}

impl Snapshot {
    /// The room the user is in.
    #[must_use]
    pub fn current(&self) -> Option<&Room> {
        self.rooms.iter().find(|room| Some(room.id) == self.room)
    }

    /// About how many milliseconds pass from what someone says until this device plays
    /// it, once they spoke. What the systems, the devices and Bluetooth add on both sides
    /// is not in it.
    #[must_use]
    pub fn voice_delay(&self, sender: u32) -> Option<u32> {
        /// A frame is complete only after its own length.
        const FRAME_MS: u32 = 20;
        let theirs = self.links.get(&sender)?.rtt_ms;
        let mine = self.links.get(&self.me?)?.rtt_ms;
        let way = theirs.saturating_add(mine) / 2;
        Some(way.saturating_add(FRAME_MS + self.waits.get(&sender)?))
    }
}

/// Avatars by identifier, as JPEGs.
pub type Avatars = Arc<HashMap<AvatarId, Bytes>>;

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
    shared: Shared,
    snapshot: watch::Receiver<Snapshot>,
    avatars: watch::Receiver<Avatars>,
    meter: watch::Receiver<Meter>,
    bands: watch::Receiver<Bands>,
    requests: mpsc::UnboundedSender<Request>,
    /// See [`Client::go`].
    moves: Arc<AtomicU64>,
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
        let (avatars, seen_avatars) = watch::channel(Avatars::default());
        let (measured, meter) = watch::channel(Meter::default());
        let (looked, bands) = watch::channel([0.0; BANDS]);
        let (requests, wanted) = mpsc::unbounded_channel();
        let (voice, voice_commands) = std_mpsc::channel();
        let arrivals = Arc::new(voice::Arrivals::default());
        let moves = Arc::new(AtomicU64::new(0));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        let (backend, settings, state) = (Arc::clone(&audio), config.clone(), Arc::clone(&shared));
        let (monitor, arrived) = (voice.clone(), Arc::clone(&arrivals));
        let (listener, back) = (Arc::clone(&audio), requests.downgrade());
        let mut threads = vec![
            thread::Builder::new()
                .name("callio-voice".to_owned())
                // Made there, because the noise suppression cannot change threads.
                .spawn(move || {
                    let reports = voice::Reports {
                        shared: state,
                        meter: measured,
                        bands: looked,
                        requests: back,
                    };
                    voice::Worker::new(backend, &settings, arrived, reports).run(&voice_commands);
                })?,
        ];
        thread::Builder::new()
            .name("callio-devices".to_owned())
            .spawn(move || voice::watch_devices(&*audio, &monitor))?;
        let connection = connection::Connector::new(
            config,
            Arc::clone(&shared),
            Arc::clone(&moves),
            avatars,
            voice.clone(),
            arrivals,
            listener,
        );
        threads.push(
            thread::Builder::new()
                .name("callio-net".to_owned())
                .spawn(move || runtime.block_on(connection.run(wanted)))?,
        );
        Ok(Self {
            shared,
            snapshot,
            avatars: seen_avatars,
            meter,
            bands,
            requests,
            moves,
            voice,
            threads,
        })
    }

    /// Carries out a request. The result shows in the snapshot.
    pub fn command(&self, command: Command) {
        match command {
            // The server shows the others whether this client talks and listens.
            Command::SetMuted(muted) => {
                // At once: the voice thread may be busy opening devices.
                update(&self.shared, |s| s.muted = muted);
                self.tell(voice::Command::Muted(muted));
                self.ask(Request::Muted(muted));
            }
            Command::SetDeafened(deafened) => {
                update(&self.shared, |s| s.deafened = deafened);
                self.tell(voice::Command::Deafened(deafened));
                self.ask(Request::Deafened(deafened));
            }
            Command::SetPushed(pushed) => self.tell(voice::Command::Pushed(pushed)),
            Command::SetHeld(held) => {
                // First, so that it takes what the connection gives it to play afterwards.
                self.tell(voice::Command::Hold(held));
                self.ask(Request::Hold(held));
            }
            Command::SetMonitoring(on) => self.tell(voice::Command::Monitor(on)),
            Command::SetPreviewing(on) => self.tell(voice::Command::Preview(on)),
            Command::PlayChime => self.tell(voice::Command::Play(Sound::Test)),
            Command::SetVolume { user, volume } => {
                self.tell(voice::Command::Volume { user, volume });
            }
            Command::SelectAudio(selection) => self.tell(voice::Command::Select(selection)),
            Command::SetVoice(settings) => {
                self.tell(voice::Command::Settings(settings));
                self.ask(Request::Hear(settings.music_volume > 0.0));
            }
            Command::Play { source, title } => {
                let room = self.snapshot.borrow().room;
                self.ask(Request::Play(Wish { source, title }, room));
            }
            Command::StopPlaying(sender) => self.ask(Request::StopPlaying(sender)),
            Command::SetWatching(on) => self.tell(voice::Command::Watch(on)),
            Command::Join(room) => self.go(Some(room)),
            Command::Leave => self.go(None),
            Command::SetAvatar(image) => self.ask(Request::SetAvatar(image)),
            Command::CreateRoom(settings) => self.send(ClientMessage::CreateRoom(settings)),
            Command::EditRoom(room, settings) => {
                self.send(ClientMessage::EditRoom { room, settings });
            }
            Command::DeleteRoom(room) => self.send(ClientMessage::DeleteRoom { room }),
            Command::SetRole(user, role) => self.send(ClientMessage::SetRole { user, role }),
            Command::CreateInvite(room) => self.send(ClientMessage::CreateInvite { room }),
            Command::UseInvite(code) => self.send(ClientMessage::UseInvite { code }),
            Command::PlayHere(samples) => self.tell(voice::Command::Here(samples)),
            Command::PlayEffect(effect) => self.send(ClientMessage::PlayEffect {
                effect: effect.number(),
            }),
            Command::SendEmoji(emoji) => self.send(ClientMessage::PlayEffect {
                effect: emoji.number(),
            }),
            Command::Throw { to, emoji } => {
                if self.snapshot.borrow().throws {
                    let emoji = emoji.number();
                    self.send(ClientMessage::Throw { to, emoji });
                }
            }
            Command::ListPeople => self.send(ClientMessage::ListPeople),
            Command::Kick(sender) => self.send(ClientMessage::Kick { sender }),
            Command::RemoveAccount(user) => self.send(ClientMessage::RemoveAccount { user }),
            Command::ResetPassword(user) => self.send(ClientMessage::ResetPassword { user }),
            Command::ChangePassword { old, new } => {
                self.send(ClientMessage::ChangePassword { old, new });
            }
            Command::ListInvites => self.send(ClientMessage::ListInvites),
            Command::RevokeInvite(id) => self.send(ClientMessage::RevokeInvite { id }),
        }
    }

    /// Asks to enter a room or to leave. Each time has a number, which tells the
    /// connection whether the user already asked for something newer. Then it does not
    /// change the room that shows.
    fn go(&self, room: Option<u32>) {
        // The snapshot is locked meanwhile, so that the connection never sees a part of it.
        update(&self.shared, |s| {
            let number = self.moves.load(Ordering::Relaxed) + 1;
            let request = room.map_or(Request::Leave(number), |room| Request::Join(room, number));
            if self.requests.send(request).is_err() {
                return;
            }
            self.moves.store(number, Ordering::Relaxed);
            if let Some(room) = room {
                // At once, so that what the user plays next is meant for that room.
                connection::go_to(s, room);
            }
        });
    }

    fn send(&self, message: ClientMessage) {
        self.ask(Request::Send(message));
    }

    fn ask(&self, request: Request) {
        // Sending fails only after the client failed for good, when nothing is left to do.
        let _ = self.requests.send(request);
    }

    fn tell(&self, command: voice::Command) {
        let _ = self.voice.send(command);
    }

    /// The current state and its changes.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Snapshot> {
        self.snapshot.clone()
    }

    /// The avatars of everyone in sight, as they arrive.
    #[must_use]
    pub fn avatars(&self) -> watch::Receiver<Avatars> {
        self.avatars.clone()
    }

    /// What the microphone hears, while [`Command::SetMonitoring`] is on.
    #[must_use]
    pub fn meter(&self) -> watch::Receiver<Meter> {
        self.meter.clone()
    }

    /// How loud the tones are of what someone plays, while [`Command::SetWatching`] is on.
    #[must_use]
    pub fn bands(&self) -> watch::Receiver<Bands> {
        self.bands.clone()
    }

    /// Disconnects for good: the server forgets the token. The sound ends at once, and the
    /// rest goes on in the background, which also looks for a server that is not connected,
    /// for up to about ten seconds. The answer can be awaited in any runtime.
    pub fn sign_out(self) -> impl Future<Output = SignOut> + Send + 'static {
        let (answer, outcome) = oneshot::channel();
        self.ask(Request::SignOut(answer));
        async move { outcome.await.unwrap_or(SignOut::Unconfirmed) }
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
        // The connection ends because its request channel closes with the client.
        self.tell(voice::Command::Stop);
    }
}

#[cfg(test)]
mod tests;

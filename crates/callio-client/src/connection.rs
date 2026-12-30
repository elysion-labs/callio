//! Reconnecting, and the control stream.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc as std_mpsc,
    },
    time::{Duration, Instant},
};

use bytes::Bytes;
use callio_audio_device::{AudioBackend, AudioError, Source, Tap};
use callio_proto::{
    Account, Auth, AvatarId, ClientMessage, ErrorCode, FileReply, FileRequest, LinkStats, Notice,
    Player, Presence, Room, SIGNED_OUT, ServerMessage,
};
use callio_transport::{ControlError, ControlReceiver, ControlSender};
use quinn::{Connection, ConnectionError};
use tokio::{
    sync::{Notify, mpsc::UnboundedReceiver, oneshot, watch},
    task::{JoinSet, spawn_blocking},
    time::{sleep, timeout},
};
use tracing::{debug, info};

use crate::{
    Avatars, ClientConfig, ConnectionState, Event, Invite, Link, NewInvite, NewPassword, Played,
    Problem, Sent, ServerAddress, Shared, SignInError, SignOut, Snapshot, Token,
    cue::Cue,
    effect::Effect,
    emoji::{Applause, Emoji},
    greeting::{Greeted, Welcome, greet},
    impact,
    sound::Sound,
    stats, update,
    voice::{self, Arrivals, VoiceLink},
};

/// The server sends something every two seconds. Waiting for QUIC's own timeout of 15
/// seconds would make every interruption that long.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(5);
/// Emoji that are kept for the interface, which may miss some snapshots.
const RECENT_EMOJIS: usize = 16;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
/// How long signing out may look for a server that does not answer.
const SIGN_OUT_TIMEOUT: Duration = Duration::from_secs(8);
/// A second time helps when the first one failed only by chance.
const SIGN_OUT_ATTEMPTS: u32 = 2;
const FIRST_DELAY: Duration = Duration::from_millis(250);
const MAX_DELAY: Duration = Duration::from_secs(10);
/// Avatars kept beyond those in sight.
const SPARE_AVATARS: usize = 100;

/// What the user asks the server for.
pub(crate) enum Request {
    /// With the number of the move, like the next one.
    Join(u32, u64),
    Leave(u64),
    Muted(bool),
    Deafened(bool),
    /// Whether what this client plays pauses.
    Hold(bool),
    SetAvatar(Option<Vec<u8>>),
    /// Whether to get what others play.
    Hear(bool),
    /// With the room that the user saw then.
    Play(Wish, Option<u32>),
    StopPlaying(u32),
    /// What this client plays ended by itself. With the number of its [`Tap`].
    SourceEnded(u64),
    Send(ClientMessage),
    /// The last one. The answer tells whether the server took the token back.
    SignOut(oneshot::Sender<SignOut>),
}

type Requests = UnboundedReceiver<Request>;

enum End {
    /// The user closed the client.
    Closed,
    /// The connection broke. Trying again may help.
    Lost,
}

/// Who comes to a room learns within this time what already plays there.
const SETTLED: Duration = Duration::from_secs(1);
/// The sounds that tell who plays come no faster than this, whatever someone does.
const CUE_GAP: Duration = Duration::from_millis(250);

/// What this client is to play to its room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wish {
    pub(crate) source: Source,
    pub(crate) title: Option<String>,
}

/// The result of a transfer on its own stream.
enum Transfer {
    Fetched(AvatarId, Bytes),
    NotFetched(AvatarId),
    Stored(Result<(), Problem>),
    /// With the number of the tap.
    Tapped(u64, Result<Tap, AudioError>),
}

/// What is true for one connection only.
struct Session {
    connection: Connection,
    me: u32,
    /// The room where the server last showed this client.
    placed: Cell<Option<u32>>,
    /// Where this client asked to be, until the server answers. There is one request at a
    /// time, because rooms that were sent before an answer look the same as the answer.
    /// With what [`Connector::aims`] was then.
    moving: Cell<Option<(Option<u32>, u64)>>,
    /// Tells that there may be something to ask the server for.
    changed: Notify,
    /// The room whose voice runs.
    linked: Cell<Option<u32>>,
    /// The others in that room: accounts by sender.
    speakers: RefCell<BTreeMap<u32, u32>>,
    applause: RefCell<Applause>,
    transfers: RefCell<JoinSet<Transfer>>,
    /// The server knows what the next ones are about.
    passes_music: Cell<bool>,
    /// The server wants to know this client's version, and was not told yet.
    wants_version: Cell<bool>,
    /// Whether to get what others play, as the server was told.
    hears: Cell<Option<bool>>,
    /// When the voice of the room began.
    linked_at: Cell<Instant>,
    /// Asked to play, until the server answers.
    asked_to_play: Cell<bool>,
    /// What the server was told that this client plays.
    told: RefCell<Option<Wish>>,
    /// The server still has to be told that nothing comes.
    failed_to_play: Cell<bool>,
    /// The server was told to end what this client plays. Until it did, nothing new begins,
    /// or the end of the old would be taken for that of the new.
    stopping: Cell<bool>,
    /// Who plays to the room, as the server told last.
    player: Cell<Option<u32>>,
    /// The account of someone else who plays. They may leave before the end is told.
    player_user: Cell<Option<u32>>,
    turn: Cell<Option<u32>>,
    /// When the user last heard about it.
    cued_at: Cell<Option<Instant>>,
    /// Tells that `transfers` is no longer empty.
    started: Notify,
    /// Avatars asked for on this connection.
    asked: RefCell<HashSet<AvatarId>>,
}

pub(crate) struct Connector {
    server: ServerAddress,
    token: Token,
    shared: Shared,
    /// The number of the last move that the user asked for. It changes only while the
    /// snapshot is locked.
    moves: Arc<AtomicU64>,
    /// The last one that arrived here.
    moved: Cell<u64>,
    avatars: watch::Sender<Avatars>,
    voice: std_mpsc::Sender<voice::Command>,
    arrivals: Arc<Arrivals>,
    audio: Arc<dyn AudioBackend>,
    /// What this client plays to the room, also kept across connections.
    source: RefCell<Option<Wish>>,
    /// The room that is meant for. It must not play in another one.
    source_room: Cell<Option<u32>>,
    /// Counts what this client was to play, so that nothing old is taken for the new.
    taps: Cell<u64>,
    hears: Cell<bool>,
    /// The call is held: nothing plays, but the turn to play stays.
    held: Cell<bool>,
    /// The room to be in, kept across connections.
    wanted: Cell<Option<u32>>,
    /// Counts the changes of `wanted`, so that a late refusal does not answer for a newer
    /// wish to enter the same room.
    aims: Cell<u64>,
    /// The room this client was last in, also kept across connections.
    inside: Cell<Option<u32>>,
    presence: Cell<Presence>,
    events: Cell<u64>,
    /// Who waits for the end of the sign-in. This client only ends it then.
    signing_out: RefCell<Option<oneshot::Sender<SignOut>>>,
    /// The server said that the token is gone.
    signed_out: Cell<bool>,
}

impl Session {
    /// The server answered the last request to enter or leave.
    fn arrived(&self) {
        self.moving.set(None);
        self.changed.notify_one();
    }

    /// What tells the server that this client plays no more.
    fn stop_playing(&self) -> ClientMessage {
        if self.asked_to_play.get() || self.player.get() == Some(self.me) {
            self.stopping.set(true);
        }
        ClientMessage::StopPlaying { sender: self.me }
    }

    /// Forgets the room whose voice ran.
    fn unlink(&self) {
        self.linked.set(None);
        self.speakers.take();
        // The server tells next who plays in the new room, if that is someone else.
        self.player.set(None);
        self.player_user.set(None);
        self.turn.set(None);
        // The server may never answer what was asked for there.
        self.asked_to_play.set(false);
        self.failed_to_play.set(false);
        self.stopping.set(false);
        self.told.replace(None);
    }

    fn start(&self, transfer: impl Future<Output = Transfer> + Send + 'static) {
        self.transfers.borrow_mut().spawn(transfer);
        self.started.notify_one();
    }
}

impl Connector {
    pub(crate) fn new(
        config: ClientConfig,
        shared: Shared,
        moves: Arc<AtomicU64>,
        avatars: watch::Sender<Avatars>,
        voice: std_mpsc::Sender<voice::Command>,
        arrivals: Arc<Arrivals>,
        audio: Arc<dyn AudioBackend>,
    ) -> Self {
        Self {
            server: config.server,
            token: config.token,
            shared,
            moves,
            moved: Cell::new(0),
            avatars,
            voice,
            arrivals,
            audio,
            source: RefCell::new(None),
            source_room: Cell::new(None),
            taps: Cell::new(0),
            hears: Cell::new(config.voice.music_volume > 0.0),
            held: Cell::new(false),
            wanted: Cell::new(None),
            aims: Cell::new(0),
            inside: Cell::new(None),
            presence: Cell::default(),
            events: Cell::new(0),
            signing_out: RefCell::new(None),
            signed_out: Cell::new(false),
        }
    }

    pub(crate) async fn run(self, requests: Requests) {
        self.stay_connected(requests).await;
        if let Some(answer) = self.signing_out.take() {
            let outcome = timeout(SIGN_OUT_TIMEOUT, self.sign_out()).await;
            // Nobody has to wait for it.
            let _ = answer.send(outcome.unwrap_or(SignOut::Unconfirmed));
        }
    }

    /// Makes the server forget the token, unless it told that it did.
    async fn sign_out(&self) -> SignOut {
        let mut asked = 0;
        let mut attempt = 0;
        while !self.signed_out.get() {
            match self.connect(attempt).await {
                // Asking did not help: this server cannot do it.
                Ok(_) if asked == SIGN_OUT_ATTEMPTS => return SignOut::Unconfirmed,
                Ok((mut greeted, _)) => {
                    let message = ClientMessage::SignOut;
                    if greeted.control_out.send(&message).await.is_ok() {
                        self.await_end(&greeted.connection).await;
                    }
                    greeted.close().await;
                    asked += 1;
                    // An older server does not tell. Then its answer to the token does.
                    continue;
                }
                Err(SignInError::Refused(ErrorCode::SignedOut)) => break,
                Err(SignInError::Unreachable) => {}
                Err(SignInError::Refused(code)) if passes(code) => {}
                Err(_) => return SignOut::Unconfirmed,
            }
            attempt += 1;
            sleep(retry_delay(attempt, fastrand::f32())).await;
        }
        SignOut::Revoked
    }

    /// Waits until the server closes the connection, and takes its word for the token.
    async fn await_end(&self, connection: &Connection) {
        if let Ok(ConnectionError::ApplicationClosed(close)) =
            timeout(CLOSE_TIMEOUT, connection.closed()).await
            && close.reason == SIGNED_OUT
        {
            self.signed_out.set(true);
        }
    }

    async fn stay_connected(&self, mut requests: Requests) {
        let mut attempt = 0;
        loop {
            let connected = self.while_open(&mut requests, self.connect(attempt)).await;
            let end = match connected {
                None => End::Closed,
                Some(Ok((greeted, welcome))) => {
                    info!(attempt, "connected");
                    attempt = 0;
                    let end = self.serve(greeted, welcome, &mut requests).await;
                    if self.signing_out.borrow().is_some() {
                        return;
                    }
                    if self.inside.get().is_some() {
                        self.play(Sound::Lost);
                    }
                    end
                }
                Some(Err(SignInError::Unreachable)) => End::Lost,
                Some(Err(error @ SignInError::Refused(code))) if passes(code) => {
                    debug!("refused for now: {error:?}");
                    End::Lost
                }
                Some(Err(error)) => {
                    info!(?error, "cannot sign in");
                    self.tell(voice::Command::Link(None));
                    self.tell(voice::Command::Active(false));
                    update(&self.shared, |s| {
                        let audio = std::mem::take(&mut s.audio);
                        *s = Snapshot {
                            connection: ConnectionState::Failed(error),
                            audio,
                            ..Snapshot::default()
                        };
                    });
                    return;
                }
            };
            self.tell(voice::Command::Link(None));
            if matches!(end, End::Closed) {
                return;
            }
            attempt += 1;
            info!(attempt, "not connected");
            update(&self.shared, |s| {
                if s.connection != ConnectionState::Connecting {
                    s.connection = ConnectionState::Reconnecting { attempt };
                }
                s.joined = false;
                s.player = None;
                s.title = None;
                s.links.clear();
                s.speaking.clear();
            });
            let delay = sleep(retry_delay(attempt, fastrand::f32()));
            if self.while_open(&mut requests, delay).await.is_none() {
                return;
            }
        }
    }

    async fn connect(&self, attempt: u32) -> Result<(Greeted, Welcome), SignInError> {
        let mut greeted = greet(&self.server, attempt).await?;
        let welcome = greeted.sign_in(Auth::Token(self.token)).await?;
        Ok((greeted, welcome))
    }

    fn tell(&self, command: voice::Command) {
        // The worker outlives the connection, except while the client closes.
        let _ = self.voice.send(command);
    }

    fn play(&self, sound: Sound) {
        self.tell(voice::Command::Play(sound));
    }

    fn event<T>(&self, value: T) -> Event<T> {
        let number = self.events.get() + 1;
        self.events.set(number);
        Event { number, value }
    }

    fn report(&self, problem: Problem) {
        let event = self.event(problem);
        update(&self.shared, |s| s.problem = Some(event));
    }

    /// Reports that a room is full, unless the user asked for another move meanwhile.
    fn report_full(&self) {
        update(&self.shared, |s| {
            // Asked with the snapshot locked, so that no move comes between this and the
            // report.
            if self.is_up_to_date() {
                s.problem = Some(self.event(Problem::Refused(ErrorCode::RoomFull)));
            }
        });
    }

    /// Remembers what the user wants while `work` runs. `None` means that the client
    /// closed.
    async fn while_open<T>(
        &self,
        requests: &mut Requests,
        work: impl Future<Output = T>,
    ) -> Option<T> {
        tokio::pin!(work);
        loop {
            let request = tokio::select! {
                result = &mut work => return Some(result),
                request = requests.recv() => request?,
            };
            match request {
                Request::Join(room, number) => {
                    self.moved.set(number);
                    if self.wanted.get() != Some(room) {
                        self.wish(None);
                    }
                    self.want(room);
                }
                Request::Leave(number) => {
                    self.moved.set(number);
                    self.left();
                }
                Request::Hear(hears) => self.hears.set(hears),
                Request::Hold(held) => self.held.set(held),
                Request::StopPlaying(_) => {
                    self.wish(None);
                }
                Request::SourceEnded(number) => {
                    if number == self.taps.get() {
                        self.wish(None);
                    }
                }
                Request::Muted(_) | Request::Deafened(_) => self.remember(&request),
                Request::SignOut(answer) => {
                    self.signing_out.replace(Some(answer));
                    return None;
                }
                Request::SetAvatar(_) | Request::Play(..) | Request::Send(_) => {
                    self.report(Problem::Offline)
                }
            }
        }
    }

    fn remember(&self, request: &Request) {
        let mut presence = self.presence.get();
        match *request {
            Request::Muted(muted) => presence.muted = muted,
            Request::Deafened(deafened) => presence.deafened = deafened,
            _ => {}
        }
        self.presence.set(presence);
    }

    /// Changes what this client is to play in the room that the user wants. Returns what
    /// it was.
    fn wish(&self, wish: Option<Wish>) -> Option<Wish> {
        self.taps.set(self.taps.get() + 1);
        self.source_room.set(self.wanted.get());
        self.source.replace(wish)
    }

    fn aim(&self, room: Option<u32>) {
        if self.wanted.replace(room) != room {
            self.aims.set(self.aims.get() + 1);
        }
    }

    /// Whether the user asked for no other move yet. Only then this may change the room
    /// that shows. To be asked while the snapshot is locked.
    fn is_up_to_date(&self) -> bool {
        self.moves.load(Ordering::Relaxed) == self.moved.get()
    }

    fn want(&self, room: u32) {
        self.aim(Some(room));
        update(&self.shared, |s| {
            if self.is_up_to_date() {
                go_to(s, room);
            }
        });
    }

    fn left(&self) {
        self.aim(None);
        self.wish(None);
        if self.inside.take().is_some() {
            self.play(Sound::Left);
        }
        self.tell(voice::Command::Active(false));
        self.tell(voice::Command::Link(None));
        update(&self.shared, |s| {
            if self.is_up_to_date() {
                s.room = None;
            }
            s.joined = false;
            s.player = None;
            s.title = None;
            s.links.clear();
        });
    }

    async fn serve(&self, greeted: Greeted, welcome: Welcome, requests: &mut Requests) -> End {
        let Greeted {
            endpoint,
            connection,
            mut control_out,
            mut control_in,
            ..
        } = greeted;
        let session = Session {
            connection: connection.clone(),
            me: welcome.sender,
            placed: Cell::new(None),
            moving: Cell::new(None),
            changed: Notify::new(),
            linked: Cell::new(None),
            speakers: RefCell::default(),
            applause: RefCell::default(),
            transfers: RefCell::default(),
            passes_music: Cell::new(false),
            wants_version: Cell::new(false),
            hears: Cell::new(None),
            linked_at: Cell::new(Instant::now()),
            asked_to_play: Cell::new(false),
            told: RefCell::default(),
            failed_to_play: Cell::new(false),
            stopping: Cell::new(false),
            player: Cell::new(None),
            player_user: Cell::new(None),
            turn: Cell::new(None),
            cued_at: Cell::new(None),
            started: Notify::new(),
            asked: RefCell::default(),
        };
        self.fetch(&session, [&welcome.account]);
        update(&self.shared, |s| {
            s.connection = ConnectionState::Online;
            // It may be another program than last time, which tells what it can.
            s.server_version = None;
            s.throws = false;
            s.music = false;
            s.versions = None;
            s.me = Some(session.me);
            s.account = Some(welcome.account);
        });

        let requests = async {
            match self.ask_all(&session, requests, &mut control_out).await {
                Ok(()) => End::Closed,
                Err(_) => End::Lost,
            }
        };
        let replies = async {
            loop {
                match timeout(SILENCE_TIMEOUT, control_in.recv()).await {
                    Ok(Ok(Some(message))) => self.handle(message, &session),
                    _ => return End::Lost,
                }
            }
        };
        let voice = async {
            while let Ok(datagram) = connection.read_datagram().await {
                if self.arrivals.push(datagram) {
                    self.tell(voice::Command::Voice);
                }
            }
            End::Lost
        };
        let notices = async {
            while let Ok(stream) = connection.accept_uni().await {
                match timeout(SILENCE_TIMEOUT, ControlReceiver::new(stream).recv()).await {
                    Ok(Ok(Some(Notice::Version(version)))) => {
                        update(&self.shared, |s| s.server_version = Some(version));
                    }
                    Ok(Ok(Some(Notice::PassesThrows))) => {
                        update(&self.shared, |s| s.throws = true);
                    }
                    Ok(Ok(Some(Notice::Thrown { from, to, emoji }))) => {
                        // A newer client may throw what this one does not have.
                        if let Some(emoji) = Emoji::numbered(emoji) {
                            self.thrown((from, to), emoji, &session);
                        }
                    }
                    Ok(Ok(Some(Notice::InviteUsed { room }))) => {
                        let event = self.event(room);
                        update(&self.shared, |s| s.invite_used = Some(event));
                    }
                    Ok(Ok(Some(Notice::PassesMusic))) => {
                        session.passes_music.set(true);
                        session.changed.notify_one();
                        update(&self.shared, |s| s.music = true);
                    }
                    Ok(Ok(Some(Notice::PassesVersions))) => {
                        session.wants_version.set(true);
                        session.changed.notify_one();
                    }
                    // Perhaps a newer server says something new.
                    _ => debug!("a notice is not understood"),
                }
            }
            End::Lost
        };
        let transfers = async {
            loop {
                let done = std::future::poll_fn(|context| {
                    session.transfers.borrow_mut().poll_join_next(context)
                });
                match done.await {
                    Some(Ok(transfer)) => self.transferred(transfer, &session),
                    Some(Err(error)) => debug!("a transfer failed: {error}"),
                    None => session.started.notified().await,
                }
            }
        };
        let end = tokio::select! {
            end = watch_path(&session) => end,
            end = requests => end,
            end = replies => end,
            end = voice => end,
            end = transfers => end,
            end = notices => end,
        };
        if let Some(reason) = connection.close_reason() {
            info!(%reason, "the connection ended");
        }
        if self.signing_out.borrow().is_some() {
            self.await_end(&connection).await;
        }
        connection.close(0_u32.into(), b"");
        if matches!(end, End::Closed) {
            let _ = timeout(CLOSE_TIMEOUT, endpoint.wait_idle()).await;
        }
        end
    }

    /// Passes requests on until the client closes.
    async fn ask_all(
        &self,
        session: &Session,
        requests: &mut Requests,
        control_out: &mut ControlSender,
    ) -> Result<(), ControlError> {
        let presence = self.presence.get();
        if presence != Presence::default() {
            control_out
                .send(&ClientMessage::SetPresence(presence))
                .await?;
        }
        loop {
            if session.wants_version.take() {
                let version = env!("CARGO_PKG_VERSION").to_owned();
                control_out
                    .send(&ClientMessage::ClientVersion(version))
                    .await?;
            }
            while let Some(message) = self.next_move(session).or_else(|| self.next_play(session)) {
                control_out.send(&message).await?;
            }
            let request = tokio::select! {
                request = requests.recv() => request,
                () = session.changed.notified() => continue,
            };
            let Some(request) = request else {
                return Ok(());
            };
            let message = match request {
                Request::Join(room, number) => {
                    self.moved.set(number);
                    self.want(room);
                    continue;
                }
                Request::Leave(number) => {
                    self.moved.set(number);
                    self.left();
                    session.unlink();
                    continue;
                }
                Request::Muted(_) | Request::Deafened(_) => {
                    self.remember(&request);
                    ClientMessage::SetPresence(self.presence.get())
                }
                Request::SetAvatar(image) => {
                    let request = image.map_or(FileRequest::RemoveAvatar, FileRequest::PutAvatar);
                    let connection = session.connection.clone();
                    session.start(async move {
                        Transfer::Stored(match transfer(&connection, &request).await {
                            Ok(FileReply::Refused(code)) => Err(Problem::Refused(code)),
                            Ok(_) => Ok(()),
                            Err(_) => Err(Problem::Offline),
                        })
                    });
                    continue;
                }
                Request::Hear(hears) => {
                    self.hears.set(hears);
                    continue;
                }
                Request::Hold(held) => {
                    if self.held.replace(held) != held {
                        // What is on its way comes too late.
                        self.taps.set(self.taps.get() + 1);
                        self.tap(session);
                    }
                    continue;
                }
                // It must not play where the user did not ask for it, such as in the last
                // room when the next one was full.
                Request::Play(_, room) if room != self.wanted.get() => continue,
                Request::Play(wish, _) => {
                    self.wish(Some(wish));
                    // It may play already and only change what it plays.
                    self.tap(session);
                    continue;
                }
                Request::StopPlaying(sender) if session.passes_music.get() => {
                    if sender == session.me {
                        self.wish(None);
                        session.stop_playing()
                    } else {
                        ClientMessage::StopPlaying { sender }
                    }
                }
                Request::StopPlaying(_) => continue,
                // Something else is on its way already.
                Request::SourceEnded(number) if number != self.taps.get() => continue,
                Request::SourceEnded(_) => {
                    if self.wish(None).is_some() {
                        self.report(Problem::NoSource);
                    }
                    session.stop_playing()
                }
                Request::Send(message) => message,
                Request::SignOut(answer) => {
                    self.signing_out.replace(Some(answer));
                    control_out.send(&ClientMessage::SignOut).await?;
                    return Ok(());
                }
            };
            control_out.send(&message).await?;
        }
    }

    /// What to ask so that this client gets where the user wants it.
    fn next_move(&self, session: &Session) -> Option<ClientMessage> {
        let wanted = self.wanted.get();
        if session.moving.get().is_some() || session.placed.get() == wanted {
            return None;
        }
        session.moving.set(Some((wanted, self.aims.get())));
        Some(wanted.map_or(ClientMessage::Leave, |room| ClientMessage::Join { room }))
    }

    /// What to ask so that this client hears and plays what the user wants.
    fn next_play(&self, session: &Session) -> Option<ClientMessage> {
        if !session.passes_music.get() {
            return None;
        }
        let hear = self.hears.get();
        if session.hears.replace(Some(hear)) != Some(hear) {
            return Some(ClientMessage::ListenTogether { hear });
        }
        if session.failed_to_play.take() {
            return Some(session.stop_playing());
        }
        let linked = session.linked.get();
        let ready =
            linked.is_some() && linked == self.source_room.get() && session.moving.get().is_none();
        let ready = ready && !session.stopping.get();
        let plays = session.asked_to_play.get() || session.player.get() == Some(session.me);
        let wish = self.source.borrow();
        let wish = wish.as_ref().filter(|_| ready)?;
        if plays && session.told.borrow().as_ref() == Some(wish) {
            return None;
        }
        session
            .asked_to_play
            .set(!plays || session.asked_to_play.get());
        session.told.replace(Some(wish.clone()));
        let title = wish.title.clone();
        Some(ClientMessage::StartPlaying { title })
    }

    /// Whether what the user chose is meant for the room whose voice runs.
    fn plays_here(&self, session: &Session) -> bool {
        session.linked.get() == self.source_room.get()
    }

    /// Starts to listen to what the user chose, if this client is the one that plays.
    fn tap(&self, session: &Session) {
        let here = self.plays_here(session) && !self.held.get();
        if session.player.get() != Some(session.me) || !here || session.stopping.get() {
            return;
        }
        let source = self
            .source
            .borrow()
            .as_ref()
            .map(|wish| wish.source.clone());
        if let Some(source) = source {
            let audio = Arc::clone(&self.audio);
            let number = self.taps.get() + 1;
            self.taps.set(number);
            session.start(async move {
                // It takes too long for the threads of a call.
                let tap = spawn_blocking(move || audio.listen(source)).await;
                let gone = |_| Err(AudioError("the thread stopped".to_owned()));
                Transfer::Tapped(number, tap.unwrap_or_else(gone))
            });
        }
    }

    /// The server told who plays to the room, and what.
    fn played_by(&self, player: Option<Player>, session: &Session) {
        let sender = player.as_ref().map(|player| player.sender);
        let turn = player.as_ref().map(|player| player.turn);
        let before = session.player.replace(sender);
        let turned = session.turn.replace(turn) != turn;
        update(&self.shared, |s| {
            // Someone who left does not wait for the answer.
            let player = player.filter(|_| s.room.is_some());
            s.player = sender.filter(|_| s.room.is_some());
            s.title = player.and_then(|player| player.title);
        });
        let speakers = session.speakers.borrow();
        let user = sender.and_then(|sender| speakers.get(&sender).copied());
        drop(speakers);
        let user_before = session.player_user.replace(user);
        let of = if sender.is_some() { user } else { user_before };
        self.cue(before, sender, turned, of, session);
        let me = Some(session.me);
        if sender == me {
            session.asked_to_play.set(false);
        }
        if sender == before {
            return;
        }
        if sender == me {
            if self.source.borrow().is_none() && !session.stopping.get() {
                // It was stopped before the server knew that it runs.
                session.failed_to_play.set(true);
                session.changed.notify_one();
            }
            self.tap(session);
        } else if before == me && session.stopping.take() {
            // As the user wanted. They may want something else by now.
            session.told.replace(None);
            session.changed.notify_one();
        } else if before == me && self.plays_here(session) {
            // A manager stopped it. What is meant for the next room stays.
            self.wish(None);
        }
        self.tell(voice::Command::Player(sender));
    }

    /// Lets the user hear that something begins, changes or ends. Not what was already so
    /// when they came. As loud as they want to hear `user`.
    fn cue(
        &self,
        before: Option<u32>,
        after: Option<u32>,
        turned: bool,
        user: Option<u32>,
        session: &Session,
    ) {
        let cue = match (before, after) {
            (None, Some(_)) => Cue::Begin,
            (Some(_), None) => Cue::End,
            (Some(_), Some(_)) if turned => Cue::Change,
            _ => return,
        };
        let here = session.linked.get().is_some();
        if !here || session.linked_at.get().elapsed() < SETTLED {
            return;
        }
        let cued_at = session.cued_at.get();
        if cued_at.is_some_and(|at| at.elapsed() < CUE_GAP) {
            return;
        }
        session.cued_at.set(Some(Instant::now()));
        let voice = self.voice.clone();
        // Making the sound takes too long for the threads of a call.
        spawn_blocking(move || {
            let samples = cue.samples();
            let _ = voice.send(voice::Command::Cue { user, samples });
        });
    }

    fn handle(&self, message: ServerMessage, session: &Session) {
        match message {
            ServerMessage::Account(account) => {
                self.fetch(session, [&account]);
                update(&self.shared, |s| s.account = Some(account));
            }
            ServerMessage::Rooms(rooms) => self.show(rooms, session),
            ServerMessage::Speaking(speaking) => {
                update(&self.shared, |s| {
                    // The voice that arrives tells more precisely who speaks here.
                    let here = session.speakers.borrow();
                    // It does not arrive while this client is deafened.
                    let deafened = self.presence.get().deafened;
                    let nearby = |sender: &u32| {
                        *sender == session.me || (!deafened && here.contains_key(sender))
                    };
                    s.speaking.retain(nearby);
                    s.speaking
                        .extend(speaking.into_iter().filter(|sender| !nearby(sender)));
                });
            }
            ServerMessage::Stats(stats) => update(&self.shared, |s| {
                s.links = if s.joined {
                    stats.iter().map(link).collect()
                } else {
                    BTreeMap::new()
                };
            }),
            ServerMessage::Invite { code, room } => {
                let link = Invite {
                    server: self.server.host.clone(),
                    fingerprint: self.server.fingerprint,
                    code,
                };
                let event = self.event(NewInvite { room, link });
                update(&self.shared, |s| s.invite = Some(event));
            }
            ServerMessage::People(people) => {
                // The others show their initials.
                let first = people.iter().take(SPARE_AVATARS);
                self.fetch(session, first.map(|person| &person.account));
                update(&self.shared, |s| s.people = Some(people));
            }
            ServerMessage::Invites(invites) => {
                update(&self.shared, |s| s.invites = Some(invites));
            }
            ServerMessage::NewPassword { user, password } => {
                let event = self.event(NewPassword { user, password });
                update(&self.shared, |s| s.new_password = Some(event));
            }
            ServerMessage::PasswordChanged => {
                let event = self.event(());
                update(&self.shared, |s| s.password_changed = Some(event));
            }
            ServerMessage::Effect { sender, effect } => {
                // A newer client may play what this one does not have.
                if let Some(effect) = Effect::numbered(effect) {
                    let voice = self.voice.clone();
                    // Making the sound takes too long for the threads of a call.
                    spawn_blocking(move || {
                        let samples = effect.samples();
                        let _ = voice.send(voice::Command::Effect { sender, samples });
                    });
                    let event = self.event(Played { sender, effect });
                    update(&self.shared, |s| s.effect = Some(event));
                } else if let Some(emoji) = Emoji::numbered(effect) {
                    self.sent(Sent {
                        from: sender,
                        to: None,
                        emoji,
                        high_five: false,
                    });
                }
            }
            ServerMessage::Playing(player) => self.played_by(player, session),
            ServerMessage::Versions(versions) => {
                update(&self.shared, |s| {
                    s.versions = Some(versions.into_iter().collect())
                });
            }
            ServerMessage::Error { code } => {
                if code == ErrorCode::AlreadyPlaying {
                    session.asked_to_play.set(false);
                    if session.stopping.take() {
                        // The user stopped that already, and may want something new.
                        session.told.replace(None);
                        session.changed.notify_one();
                        return;
                    }
                    // It answers for the room where this client was when it asked.
                    if self.plays_here(session) {
                        self.wish(None);
                    }
                }
                let mut given_up = false;
                if let Some((Some(_), aim)) = session.moving.get()
                    && matches!(code, ErrorCode::RoomFull | ErrorCode::NoSuchRoom)
                {
                    session.arrived();
                    given_up = self.aims.get() != aim;
                    if !given_up {
                        // The server kept this client where it was.
                        match session.linked.get() {
                            Some(room) => self.want(room),
                            None => self.left(),
                        }
                        if self.source_room.get() != self.wanted.get() {
                            // It was meant for the other room, and took the place of what
                            // plays here.
                            self.wish(None);
                            if session.player.get() == Some(session.me) {
                                session.failed_to_play.set(true);
                                session.changed.notify_one();
                            }
                        }
                    }
                    let rooms = self.shared.borrow().rooms.clone();
                    self.show(rooms, session);
                }
                match code {
                    // Only entering a room is refused like this. The other codes may answer
                    // for something else that the user asked for.
                    ErrorCode::RoomFull if given_up => debug!("a room given up is full"),
                    ErrorCode::RoomFull => self.report_full(),
                    _ => self.report(Problem::Refused(code)),
                }
            }
            ServerMessage::Greeting(_) | ServerMessage::Welcome { .. } => {}
        }
    }

    /// Something flies from one to the other.
    fn thrown(&self, (from, to): (u32, u32), emoji: Emoji, session: &Session) {
        let high_five = emoji == Emoji::Clap
            && session
                .applause
                .borrow_mut()
                .answers(from, to, Instant::now());
        self.sent(Sent {
            from,
            to: Some(to),
            emoji,
            high_five,
        });
        if emoji.hits() {
            let voice = self.voice.clone();
            // Making the sound takes too long for the threads of a call.
            spawn_blocking(move || {
                let samples = if high_five {
                    impact::high_five()
                } else {
                    impact::samples(emoji)
                };
                let sender = from;
                let _ = voice.send(voice::Command::Effect { sender, samples });
            });
        }
    }

    fn sent(&self, sent: Sent) {
        let event = self.event(sent);
        update(&self.shared, |s| {
            if s.emojis.len() == RECENT_EMOJIS {
                s.emojis.remove(0);
            }
            s.emojis.push(event);
        });
    }

    /// Takes over the rooms, and starts or ends the voice with them.
    fn show(&self, rooms: Vec<Room>, session: &Session) {
        self.fetch(
            session,
            rooms
                .iter()
                .flat_map(|room| &room.members)
                .map(|member| &member.account),
        );
        let inside = rooms
            .iter()
            .find(|room| room.members.iter().any(|m| m.sender == session.me));
        let placed = inside.map(|room| room.id);
        session.placed.set(placed);
        if session.moving.get().is_some_and(|(room, _)| room == placed) {
            session.arrived();
        }
        let wanted = self.wanted.get();
        let settled = session.moving.get().is_none();
        let joined = settled && placed.is_some() && placed == wanted;
        match inside {
            Some(room) if joined => {
                let new = session.linked.get() != placed;
                if new {
                    if self.source_room.get() != placed {
                        // It played in the last room, and nobody asked for it here.
                        self.wish(None);
                    }
                    session.unlink();
                    session.linked.set(placed);
                    session.linked_at.set(Instant::now());
                    self.tell(voice::Command::Active(true));
                    self.tell(voice::Command::Link(Some(VoiceLink {
                        connection: session.connection.clone(),
                        room: room.id,
                        me: session.me,
                    })));
                }
                session.changed.notify_one();
                let (came, went) = self.hear(room, session);
                if new {
                    let back = self.inside.replace(wanted) == wanted;
                    self.play(if back {
                        Sound::Restored
                    } else {
                        Sound::Entered
                    });
                } else {
                    if came {
                        self.play(Sound::Joined);
                    }
                    if went {
                        self.play(Sound::Departed);
                    }
                }
            }
            // Still in the last room, on the way to another, which may be full.
            Some(room) if session.linked.get() == placed => {
                self.hear(room, session);
            }
            _ => {
                let gone = wanted.is_some_and(|id| rooms.iter().all(|room| room.id != id));
                let linked = session.linked.get();
                let removed = settled && linked.is_some() && linked == wanted;
                if linked.is_some() {
                    session.unlink();
                    self.tell(voice::Command::Link(None));
                }
                if gone || removed {
                    self.left();
                }
            }
        }
        update(&self.shared, |s| {
            // The user may already want another room, which this client does not know yet.
            s.joined = joined && s.room == placed;
            s.rooms = rooms;
        });
    }

    /// Plays exactly the others in `room`. Returns whether people came and whether
    /// people went. Someone who reconnects did neither.
    fn hear(&self, room: &Room, session: &Session) -> (bool, bool) {
        let others = room.members.iter().filter(|m| m.sender != session.me);
        let others: BTreeMap<_, _> = others.map(|m| (m.sender, m.account.user)).collect();
        let before = session.speakers.replace(others.clone());
        for sender in before.keys().filter(|sender| !others.contains_key(sender)) {
            self.tell(voice::Command::RemoveSpeaker(*sender));
        }
        for (&sender, &user) in &others {
            if !before.contains_key(&sender) {
                self.tell(voice::Command::AddSpeaker { sender, user });
            }
        }
        let (before, now): (BTreeSet<_>, BTreeSet<_>) =
            (before.values().collect(), others.values().collect());
        (!now.is_subset(&before), !before.is_subset(&now))
    }

    /// Asks for the avatars that are not known yet.
    fn fetch<'a>(&self, session: &Session, accounts: impl IntoIterator<Item = &'a Account>) {
        let known = self.avatars.borrow().clone();
        for id in accounts.into_iter().filter_map(|account| account.avatar) {
            if known.contains_key(&id) || !session.asked.borrow_mut().insert(id) {
                continue;
            }
            let connection = session.connection.clone();
            session.start(async move {
                match transfer(&connection, &FileRequest::GetAvatar(id)).await {
                    Ok(FileReply::Avatar(image)) => Transfer::Fetched(id, image.into()),
                    _ => Transfer::NotFetched(id),
                }
            });
        }
    }

    fn transferred(&self, transfer: Transfer, session: &Session) {
        match transfer {
            Transfer::Fetched(id, image) => {
                let in_sight: HashSet<_> = {
                    let shown = self.shared.borrow();
                    let members = shown.rooms.iter().flat_map(|room| &room.members);
                    let others = members.filter_map(|member| member.account.avatar);
                    let mine = shown.account.iter().filter_map(|account| account.avatar);
                    others.chain(mine).collect()
                };
                self.avatars.send_modify(|avatars| {
                    let avatars: &mut HashMap<_, _> = Arc::make_mut(avatars);
                    avatars.insert(id, image);
                    if avatars.len() > in_sight.len() + SPARE_AVATARS {
                        avatars.retain(|known, _| *known == id || in_sight.contains(known));
                    }
                });
                session.asked.borrow_mut().remove(&id);
            }
            // It is asked for again on the next connection.
            Transfer::NotFetched(id) => debug!("no avatar {id:?}"),
            Transfer::Stored(Ok(())) => {}
            Transfer::Stored(Err(problem)) => self.report(problem),
            // It was stopped or changed meanwhile.
            Transfer::Tapped(number, tap) if number != self.taps.get() => voice::retire(tap.ok()),
            Transfer::Tapped(number, Ok(tap)) => {
                if session.player.get() == Some(session.me) {
                    self.tell(voice::Command::Tapped { number, tap });
                } else {
                    voice::retire(Some(tap));
                }
            }
            Transfer::Tapped(_, Err(error)) => {
                info!(%error, "nothing to play");
                self.wish(None);
                self.report(Problem::NoSource);
                session.failed_to_play.set(true);
                session.changed.notify_one();
            }
        }
    }
}

/// Shows the room that the user wants to be in.
pub(crate) fn go_to(snapshot: &mut Snapshot, room: u32) {
    if snapshot.room != Some(room) {
        snapshot.room = Some(room);
        snapshot.joined = false;
        snapshot.links.clear();
    }
}

/// Whether a refusal may pass by itself.
fn passes(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::ServerFull | ErrorCode::TooManyAttempts | ErrorCode::Internal
    )
}

fn link(stats: &LinkStats) -> (u32, Link) {
    let link = Link {
        rtt_ms: stats.rtt_ms,
        loss_permille: stats.loss_permille,
    };
    (stats.sender, link)
}

async fn transfer(connection: &Connection, request: &FileRequest) -> anyhow::Result<FileReply> {
    let (send, recv) = connection.open_bi().await?;
    let mut control_out = ControlSender::new(send);
    control_out.send(request).await?;
    control_out.finish();
    let reply = ControlReceiver::new(recv).recv().await?;
    reply.ok_or_else(|| anyhow::anyhow!("no reply"))
}

/// Writes to the log how the network does during a call.
async fn watch_path(session: &Session) -> End {
    let mut last = session.connection.stats();
    loop {
        sleep(stats::PERIOD).await;
        let now = session.connection.stats();
        if session.linked.get().is_some() {
            info!(
                rtt_ms = now.path.rtt.as_millis(),
                sent = now.path.sent_packets - last.path.sent_packets,
                lost = now.path.lost_packets - last.path.lost_packets,
                sent_bytes = now.udp_tx.bytes - last.udp_tx.bytes,
                received_bytes = now.udp_rx.bytes - last.udp_rx.bytes,
                window = now.path.cwnd,
                mtu = now.path.current_mtu,
                "network"
            );
        }
        last = now;
    }
}

/// Doubles from 250 ms to 10 s. `random`, from 0 to 1, shortens the delay by up to half
/// so that clients do not all return at once.
fn retry_delay(attempt: u32, random: f32) -> Duration {
    let doubled = FIRST_DELAY.saturating_mul(1 << attempt.saturating_sub(1).min(10));
    doubled.min(MAX_DELAY).mul_f32(1.0 - random / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_doubles_up_to_ten_seconds() {
        let delays: Vec<_> = [1, 2, 3, 6, 7, u32::MAX]
            .map(|attempt| retry_delay(attempt, 0.0).as_millis())
            .into();
        assert_eq!(delays, [250, 500, 1_000, 8_000, 10_000, 10_000]);
        assert_eq!(retry_delay(1, 1.0), Duration::from_millis(125));
    }
}

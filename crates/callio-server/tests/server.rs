//! Real clients against a real server on the loopback interface.

use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use bytes::Bytes;
use callio_proto::{
    Account, Auth, AvatarId, ClientMessage, ErrorCode, FileReply, FileRequest, MAX_AVATAR,
    MAX_TITLE, MAX_VERSION, NOT_SIGNED_OUT, Notice, PROTOCOL_VERSION, Player, Presence, Role, Room,
    RoomSettings, SIGNED_OUT, Secret, ServerInfo, ServerMessage, Token, VoiceFlags, VoiceHeader,
    VoicePacket,
};
use callio_server::{Options, Server, Store};
use callio_transport::{
    ConnectError, ControlReceiver, ControlSender, Fingerprint, ServerIdentity, client_endpoint,
    connect,
};
use quinn::{Connection, ConnectionError, Endpoint};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(200);
const PASSWORD: &str = "correct horse";
/// The room every server starts with.
const HALL: u32 = 1;

#[derive(Clone)]
struct TestServer {
    addr: SocketAddr,
    fingerprint: Fingerprint,
    setup_code: String,
}

fn start(open: bool) -> TestServer {
    start_with(Store::in_memory().unwrap(), open)
}

fn start_with(store: Store, open: bool) -> TestServer {
    let identity = ServerIdentity::generate().unwrap();
    let store = Arc::new(store);
    let options = Options {
        open,
        ..Options::default()
    };
    let any = "127.0.0.1:0".parse().unwrap();
    let server = Server::bind(any, &identity, store, options).unwrap();
    let started = TestServer {
        addr: server.local_addr().unwrap(),
        fingerprint: identity.fingerprint(),
        setup_code: server.setup_code().unwrap().to_owned(),
    };
    tokio::spawn(server.run());
    started
}

fn register(name: &str, code: &str) -> Auth {
    Auth::Register {
        name: name.to_owned(),
        password: PASSWORD.to_owned(),
        code: code.to_owned(),
    }
}

fn settings(name: &str, capacity: u8, private: bool) -> RoomSettings {
    RoomSettings {
        name: name.to_owned(),
        capacity,
        private,
    }
}

struct Client {
    _endpoint: Endpoint,
    connection: Connection,
    control_out: ControlSender,
    control_in: ControlReceiver,
    info: ServerInfo,
    sender: u32,
    account: Account,
    token: Option<Token>,
}

impl Client {
    async fn dial(server: &TestServer) -> (Endpoint, Connection) {
        let endpoint = client_endpoint(server.addr).unwrap();
        let connection = connect(&endpoint, server.addr, server.fingerprint)
            .await
            .unwrap();
        (endpoint, connection)
    }

    async fn sign_in(server: &TestServer, auth: Auth) -> Result<Self, ErrorCode> {
        let (endpoint, connection) = Self::dial(server).await;
        let (send, recv) = connection.open_bi().await.unwrap();
        let mut control_out = ControlSender::new(send);
        let mut control_in = ControlReceiver::new(recv);
        let version = PROTOCOL_VERSION;
        let hello = ClientMessage::Hello { version };
        control_out.send(&hello).await.unwrap();
        let Some(ServerMessage::Greeting(info)) = control_in.recv().await.unwrap() else {
            panic!("expected a greeting");
        };
        control_out.send(&ClientMessage::Auth(auth)).await.unwrap();
        match control_in.recv().await.unwrap().unwrap() {
            ServerMessage::Welcome {
                sender,
                account,
                token,
            } => Ok(Self {
                _endpoint: endpoint,
                connection,
                control_out,
                control_in,
                info,
                sender,
                account,
                token,
            }),
            ServerMessage::Error { code } => Err(code),
            other => panic!("unexpected {other:?}"),
        }
    }

    async fn owner(server: &TestServer) -> Self {
        let auth = register("owner", &server.setup_code);
        Self::sign_in(server, auth).await.unwrap()
    }

    /// Someone new on an open server that has its owner, in the hall.
    async fn guest(server: &TestServer, name: &str) -> Self {
        let mut client = Self::sign_in(server, register(name, "")).await.unwrap();
        client.join(HALL).await;
        client
    }

    async fn join(&mut self, room: u32) {
        self.send(ClientMessage::Join { room }).await;
        let me = self.sender;
        self.rooms(|rooms| rooms.iter().any(|r| r.id == room && holds(r, me)))
            .await;
    }

    async fn send(&mut self, message: ClientMessage) {
        self.control_out.send(&message).await.unwrap();
    }

    async fn recv(&mut self) -> ServerMessage {
        let message = timeout(WAIT, self.control_in.recv()).await;
        message.expect("no message in time").unwrap().unwrap()
    }

    async fn until<T>(&mut self, mut wanted: impl FnMut(ServerMessage) -> Option<T>) -> T {
        loop {
            if let Some(found) = wanted(self.recv().await) {
                return found;
            }
        }
    }

    async fn rooms(&mut self, wanted: impl Fn(&[Room]) -> bool) -> Vec<Room> {
        self.until(|message| match message {
            ServerMessage::Rooms(rooms) if wanted(&rooms) => Some(rooms),
            _ => None,
        })
        .await
    }

    /// Asks to sign out. Returns the reason that the server gives for the end.
    async fn sign_out(&mut self) -> Bytes {
        self.send(ClientMessage::SignOut).await;
        match timeout(WAIT, self.connection.closed()).await.unwrap() {
            ConnectionError::ApplicationClosed(close) => close.reason,
            other => panic!("unexpected {other}"),
        }
    }

    async fn refused(&mut self, message: ClientMessage) -> ErrorCode {
        self.send(message).await;
        self.until(|message| match message {
            ServerMessage::Error { code } => Some(code),
            _ => None,
        })
        .await
    }

    async fn create_room(&mut self, settings: RoomSettings) -> u32 {
        let name = settings.name.clone();
        self.send(ClientMessage::CreateRoom(settings)).await;
        let named = |r: &&Room| r.settings.name == name;
        let rooms = self.rooms(|rooms| rooms.iter().any(|r| named(&r))).await;
        rooms.iter().find(named).unwrap().id
    }

    async fn invite(&mut self, room: Option<u32>) -> String {
        self.send(ClientMessage::CreateInvite { room }).await;
        self.until(|message| match message {
            ServerMessage::Invite { code, .. } => Some(code),
            _ => None,
        })
        .await
    }

    async fn file(&self, request: FileRequest) -> FileReply {
        let (send, recv) = self.connection.open_bi().await.unwrap();
        ControlSender::new(send).send(&request).await.unwrap();
        let reply = timeout(WAIT, ControlReceiver::new(recv).recv()).await;
        reply.expect("no reply in time").unwrap().unwrap()
    }

    fn speak(&self, room: u32, sender: u32, payload: &[u8]) {
        self.transmit(room, sender, VoiceFlags::SPEAKING, payload);
    }

    fn play(&self, payload: &[u8]) {
        self.transmit(HALL, self.sender, VoiceFlags::MUSIC, payload);
    }

    async fn told_player(&mut self) -> Option<Player> {
        self.until(|message| match message {
            ServerMessage::Playing(player) => Some(player),
            _ => None,
        })
        .await
    }

    fn transmit(&self, room: u32, sender: u32, flags: VoiceFlags, payload: &[u8]) {
        let header = VoiceHeader {
            room,
            sender,
            epoch: 0,
            seq: 0,
            timestamp: 0,
            flags,
        };
        let datagram = VoicePacket { header, payload }.encode().unwrap();
        self.connection.send_datagram(datagram.into()).unwrap();
    }

    async fn hears(&self, payload: &[u8]) {
        let datagram = timeout(WAIT, self.connection.read_datagram()).await;
        let datagram = datagram.expect("no voice in time").unwrap();
        assert_eq!(VoicePacket::decode(&datagram).unwrap().payload, payload);
    }

    async fn hears_nothing(&self) {
        let heard = timeout(QUIET, self.connection.read_datagram()).await;
        assert!(heard.is_err(), "heard {heard:?}");
    }
}

fn holds(room: &Room, sender: u32) -> bool {
    room.members.iter().any(|member| member.sender == sender)
}

fn jpeg(side: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let image = image::RgbImage::from_pixel(side, side, image::Rgb([200, 80, 40]));
    image
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    bytes.into_inner()
}

#[tokio::test]
async fn the_setup_code_makes_one_owner_and_then_invites_are_needed() {
    let server = start(false);
    let wrong = Client::sign_in(&server, register("eve", "WRONG")).await;
    assert_eq!(wrong.err(), Some(ErrorCode::InvalidCode));

    let mut owner = Client::owner(&server).await;
    assert!(!owner.info.claimed);
    assert_eq!(owner.account.role, Role::Owner);

    for code in [server.setup_code.as_str(), ""] {
        let late = Client::sign_in(&server, register("eve", code)).await;
        assert_eq!(late.err(), Some(ErrorCode::InvalidCode));
    }
    let code = owner.invite(None).await.to_lowercase();
    let bob = Client::sign_in(&server, register("bob", &code))
        .await
        .unwrap();
    assert!(bob.info.claimed);
    assert_eq!(bob.account.role, Role::Member);
}

#[tokio::test]
async fn accounts_sign_in_by_password_or_token_until_they_sign_out() {
    let server = start(true);
    let owner = Client::owner(&server).await;
    let token = Auth::Token(owner.token.unwrap());
    let again = Client::sign_in(&server, token.clone()).await.unwrap();
    assert_eq!((again.account, again.token), (owner.account, None));
    let mut other = Client::sign_in(&server, password("OWNER", PASSWORD))
        .await
        .unwrap();

    let taken = Client::sign_in(&server, register("Owner", "")).await;
    assert_eq!(taken.err(), Some(ErrorCode::NameTaken));
    let mut short = register("shorty", "");
    if let Auth::Register { password, .. } = &mut short {
        "1234567".clone_into(password);
    }
    let short = Client::sign_in(&server, short).await;
    assert_eq!(short.err(), Some(ErrorCode::InvalidPassword));
    let nameless = Client::sign_in(&server, register(" ", "")).await;
    assert_eq!(nameless.err(), Some(ErrorCode::InvalidName));
    let long = Client::sign_in(&server, register("九个字的名字太长了", "")).await;
    assert_eq!(long.err(), Some(ErrorCode::InvalidName));
    let fits = Client::sign_in(&server, register("八个字的名字可以", "")).await;
    assert!(fits.is_ok(), "eight characters fit");

    other.send(ClientMessage::SignOut).await;
    timeout(WAIT, other.connection.closed()).await.unwrap();
    let old = Client::sign_in(&server, Auth::Token(other.token.unwrap())).await;
    assert_eq!(old.err(), Some(ErrorCode::SignedOut));
    assert!(Client::sign_in(&server, token).await.is_ok(), "only one");

    for name in ["owner", "nobody"].repeat(5) {
        let wrong = Client::sign_in(&server, password(name, "wrong horse")).await;
        let code = wrong.err().unwrap();
        assert!(
            matches!(
                code,
                ErrorCode::WrongCredentials | ErrorCode::TooManyAttempts
            ),
            "{code:?}"
        );
    }
    let blocked = Client::sign_in(&server, password("owner", PASSWORD)).await;
    assert_eq!(blocked.err(), Some(ErrorCode::TooManyAttempts));
}

/// The app tells the user when a sign-in may still work, so the server must say so.
#[tokio::test]
async fn a_token_that_stays_is_not_called_signed_out() {
    // In memory, and open twice.
    let file = "file:callio-sign-out?mode=memory&cache=shared";
    let server = start_with(Store::open(Path::new(file)).unwrap(), true);
    let mut owner = Client::owner(&server).await;
    let token = Auth::Token(owner.token.unwrap());
    let mut again = Client::sign_in(&server, token.clone()).await.unwrap();

    let database = rusqlite::Connection::open(file).unwrap();
    let broken = "CREATE TRIGGER broken BEFORE DELETE ON tokens
                  BEGIN SELECT RAISE(ABORT, 'broken'); END";
    database.execute_batch(broken).unwrap();
    assert_eq!(owner.sign_out().await, NOT_SIGNED_OUT);
    assert!(Client::sign_in(&server, token.clone()).await.is_ok());

    database.execute_batch("DROP TRIGGER broken").unwrap();
    assert_eq!(again.sign_out().await, SIGNED_OUT);
    let old = Client::sign_in(&server, token).await;
    assert_eq!(old.err(), Some(ErrorCode::SignedOut));
}

fn password(name: &str, password: &str) -> Auth {
    Auth::Password {
        name: name.to_owned(),
        password: password.to_owned(),
        code: String::new(),
    }
}

async fn people(client: &mut Client) -> Vec<(String, bool)> {
    let listed = client.until(|message| match message {
        ServerMessage::People(people) => Some(people),
        _ => None,
    });
    let people = listed.await.into_iter();
    people.map(|p| (p.account.name, p.online)).collect()
}

async fn closed(client: &Client) {
    timeout(WAIT, client.connection.closed()).await.unwrap();
}

#[tokio::test]
async fn managers_act_only_on_those_below_them() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let mut admin = Client::guest(&server, "admin").await;
    let mut alice = Client::guest(&server, "alice").await;
    let bob = Client::guest(&server, "bob").await;
    let role = Role::Admin;
    let user = admin.account.user;
    owner.send(ClientMessage::SetRole { user, role }).await;
    admin
        .until(|m| matches!(m, ServerMessage::Account(a) if a.role == role).then_some(()))
        .await;

    let on = |client: &Client| {
        let (user, sender) = (client.account.user, client.sender);
        [
            ClientMessage::Kick { sender },
            ClientMessage::RemoveAccount { user },
            ClientMessage::ResetPassword { user },
        ]
    };
    for message in on(&bob).into_iter().chain([
        ClientMessage::ListPeople,
        ClientMessage::ListInvites,
        ClientMessage::RevokeInvite { id: 1 },
    ]) {
        assert_eq!(alice.refused(message).await, ErrorCode::NotAllowed);
    }
    for message in on(&owner).into_iter().chain(on(&admin)) {
        assert_eq!(admin.refused(message).await, ErrorCode::NotAllowed);
    }
    for message in on(&owner) {
        assert_eq!(owner.refused(message).await, ErrorCode::NotAllowed);
    }

    let sender = alice.sender;
    admin.send(ClientMessage::Kick { sender }).await;
    alice.rooms(|rooms| !holds(&rooms[0], sender)).await;
    alice.join(HALL).await;

    let user = alice.account.user;
    admin.send(ClientMessage::RemoveAccount { user }).await;
    let left = people(&mut admin).await;
    let expected = ["owner", "admin", "bob"].map(|name| (name.to_owned(), true));
    assert_eq!(left, expected);
    closed(&alice).await;
    let gone = Client::sign_in(&server, Auth::Token(alice.token.unwrap())).await;
    assert_eq!(gone.err(), Some(ErrorCode::SignedOut));
}

#[tokio::test]
async fn a_reset_password_is_the_only_way_back_in() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let alice = Client::guest(&server, "alice").await;
    let user = alice.account.user;
    owner.send(ClientMessage::ResetPassword { user }).await;
    let reset = owner.until(|message| match message {
        ServerMessage::NewPassword { user, password } => Some((user, password.0)),
        _ => None,
    });
    let (whose, new) = reset.await;
    assert_eq!(whose, user);
    closed(&alice).await;
    let old = Client::sign_in(&server, Auth::Token(alice.token.unwrap())).await;
    assert_eq!(old.err(), Some(ErrorCode::SignedOut));
    let old = Client::sign_in(&server, password("alice", PASSWORD)).await;
    assert_eq!(old.err(), Some(ErrorCode::WrongCredentials));
    let back = Client::sign_in(&server, password("alice", &new)).await;
    assert_eq!(back.unwrap().account.user, user);
}

#[tokio::test]
async fn changing_a_password_signs_out_the_other_devices() {
    const NEW: &str = "battery staple";
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let other = Client::sign_in(&server, password("owner", PASSWORD));
    let other = other.await.unwrap();
    let change = |old: &str, new: &str| ClientMessage::ChangePassword {
        old: Secret(old.to_owned()),
        new: Secret(new.to_owned()),
    };
    let wrong = owner.refused(change("wrong horse", NEW)).await;
    assert_eq!(wrong, ErrorCode::WrongCredentials);
    let short = owner.refused(change(PASSWORD, "short")).await;
    assert_eq!(short, ErrorCode::InvalidPassword);

    owner.send(change(PASSWORD, NEW)).await;
    owner
        .until(|m| (m == ServerMessage::PasswordChanged).then_some(()))
        .await;
    closed(&other).await;
    let old = Client::sign_in(&server, Auth::Token(other.token.unwrap())).await;
    assert_eq!(old.err(), Some(ErrorCode::SignedOut));
    let kept = Client::sign_in(&server, Auth::Token(owner.token.unwrap())).await;
    assert!(kept.is_ok(), "this device stays signed in");
    assert!(
        Client::sign_in(&server, password("owner", NEW))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_revoked_invite_lets_nobody_in() {
    let server = start(false);
    let mut owner = Client::owner(&server).await;
    let room = owner.create_room(settings("secret", 4, true)).await;
    let first = owner.invite(None).await;
    let second = owner.invite(Some(room)).await;
    let used = Client::sign_in(&server, register("alice", &first)).await;
    assert!(used.is_ok());

    let listed = |message| match message {
        ServerMessage::Invites(invites) => Some(invites),
        _ => None,
    };
    owner.send(ClientMessage::ListInvites).await;
    let invites = owner.until(listed).await;
    let shown: Vec<_> = invites.iter().map(|i| (i.room, i.uses)).collect();
    assert_eq!(shown, [(Some(room), 10), (None, 9)]);
    assert!(invites[0].seconds > 6 * 24 * 60 * 60);

    let id = invites[1].id;
    owner.send(ClientMessage::RevokeInvite { id }).await;
    assert_eq!(owner.until(listed).await.len(), 1);
    let late = Client::sign_in(&server, register("bob", &first)).await;
    assert_eq!(late.err(), Some(ErrorCode::InvalidCode));
    let other = Client::sign_in(&server, register("bob", &second)).await;
    assert!(other.is_ok(), "the other one still works");
}

#[test]
fn the_machines_owner_resets_a_password_without_the_app() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let store = Arc::new(Store::in_memory().unwrap());
        let identity = ServerIdentity::generate().unwrap();
        let any = "127.0.0.1:0".parse().unwrap();
        let server = Server::bind(any, &identity, Arc::clone(&store), Options::default()).unwrap();
        let started = TestServer {
            addr: server.local_addr().unwrap(),
            fingerprint: identity.fingerprint(),
            setup_code: server.setup_code().unwrap().to_owned(),
        };
        tokio::spawn(server.run());
        Client::owner(&started).await;
        assert!(callio_server::reset_password(&store, "nobody").is_err());
        let new = callio_server::reset_password(&store, "Owner").unwrap();
        let back = Client::sign_in(&started, password("owner", &new)).await;
        assert_eq!(back.unwrap().account.role, Role::Owner);
    });
}

#[tokio::test]
async fn the_server_tells_its_version() {
    let server = start(true);
    let owner = Client::owner(&server).await;
    let stream = timeout(WAIT, owner.connection.accept_uni()).await.unwrap();
    let notice: Option<Notice> = ControlReceiver::new(stream.unwrap()).recv().await.unwrap();
    let version = env!("CARGO_PKG_VERSION").to_owned();
    assert_eq!(notice, Some(Notice::Version(version)));
}

#[tokio::test]
async fn what_someone_throws_is_told_to_the_room() {
    async fn notice(client: &Client) -> Option<Notice> {
        let stream = timeout(QUIET, client.connection.accept_uni()).await.ok()?;
        ControlReceiver::new(stream.unwrap()).recv().await.unwrap()
    }
    let server = start(true);
    let owner = Client::owner(&server).await;
    let mut alice = Client::guest(&server, "alice").await;
    let bob = Client::guest(&server, "bob").await;
    for client in [&owner, &alice, &bob] {
        assert!(matches!(notice(client).await, Some(Notice::Version(_))));
        assert_eq!(notice(client).await, Some(Notice::PassesThrows));
        assert_eq!(notice(client).await, Some(Notice::PassesMusic));
        assert_eq!(notice(client).await, Some(Notice::PassesVersions));
    }
    let (from, to) = (alice.sender, bob.sender);
    // Nobody else is where the owner is, and nobody hits themselves.
    for to in [owner.sender, from, u32::MAX] {
        alice.send(ClientMessage::Throw { to, emoji: 1 }).await;
    }
    for emoji in [2, 3] {
        alice.send(ClientMessage::Throw { to, emoji }).await;
    }
    let thrown = Some(Notice::Thrown { from, to, emoji: 2 });
    for client in [&alice, &bob] {
        assert_eq!(notice(client).await, thrown);
        assert_eq!(notice(client).await, None, "the second came too fast");
    }
    assert_eq!(notice(&owner).await, None);
}

#[tokio::test]
async fn versions_are_told_to_those_who_tell_theirs() {
    async fn versions(client: &mut Client) -> Vec<(u32, String)> {
        client
            .until(|message| match message {
                ServerMessage::Versions(versions) => Some(versions),
                _ => None,
            })
            .await
    }
    let version = |text: &str| ClientMessage::ClientVersion(text.to_owned());
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    owner.join(HALL).await;
    let mut alice = Client::guest(&server, "alice").await;
    let a = (alice.sender, "1.2.3".to_owned());
    alice.send(version("1.2.3")).await;
    assert_eq!(versions(&mut alice).await, std::slice::from_ref(&a));

    owner
        .send(version(&format!("9\n {}", "x".repeat(99))))
        .await;
    let o = (owner.sender, format!("9{}", "x".repeat(MAX_VERSION - 1)));
    assert_eq!(versions(&mut owner).await, [o.clone(), a.clone()]);
    assert_eq!(versions(&mut alice).await, [o.clone(), a.clone()]);

    // Nobody learns who is in a room that they cannot see.
    let secret = owner.create_room(settings("secret", 4, true)).await;
    owner.join(secret).await;
    assert_eq!(versions(&mut alice).await, std::slice::from_ref(&a));

    // An old client says nothing, and is told nothing that it would not understand.
    let mut old = Client::guest(&server, "old").await;
    owner.join(HALL).await;
    assert_eq!(versions(&mut alice).await, [o, a]);
    let quiet = timeout(QUIET, versions(&mut old)).await;
    assert!(quiet.is_err());
}

#[tokio::test]
async fn an_old_client_is_told_so() {
    let server = start(true);
    let (_endpoint, connection) = Client::dial(&server).await;
    let (send, recv) = connection.open_bi().await.unwrap();
    let version = PROTOCOL_VERSION + 1;
    let hello = ClientMessage::Hello { version };
    ControlSender::new(send).send(&hello).await.unwrap();
    let reply: Option<ServerMessage> = ControlReceiver::new(recv).recv().await.unwrap();
    let code = ErrorCode::UnsupportedVersion;
    assert_eq!(reply, Some(ServerMessage::Error { code }));
}

#[tokio::test]
async fn effects_reach_the_room_but_not_too_often() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let mut alice = Client::guest(&server, "alice").await;
    let mut bob = Client::guest(&server, "bob").await;
    let played = |message| match message {
        ServerMessage::Effect { sender, effect } => Some((sender, effect)),
        _ => None,
    };
    // Nobody is where the owner is.
    owner.send(ClientMessage::PlayEffect { effect: 9 }).await;
    for effect in [200, 201, 202] {
        alice.send(ClientMessage::PlayEffect { effect }).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    alice.send(ClientMessage::PlayEffect { effect: 1 }).await;
    let sender = alice.sender;
    for client in [&mut alice, &mut bob] {
        assert_eq!(client.until(played).await, (sender, 200));
        assert_eq!(client.until(played).await, (sender, 1), "a flood is cut");
    }
    let heard = timeout(QUIET, owner.until(played)).await;
    assert!(heard.is_err(), "the owner is in no room");
}

#[tokio::test]
async fn a_client_that_vanishes_does_not_stay_in_the_room() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let theirs = server.clone();
    let vanished = std::thread::spawn(move || {
        // Without its runtime the client sends nothing any more, like a killed app.
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let client = runtime.block_on(Client::guest(&theirs, "ghost"));
        let sender = client.sender;
        std::mem::forget(client);
        runtime.shutdown_background();
        sender
    });
    let vanished = tokio::task::spawn_blocking(|| vanished.join().unwrap());
    let sender = vanished.await.unwrap();
    owner.rooms(|rooms| holds(&rooms[0], sender)).await;
    let gone = async {
        loop {
            // Something comes at least every two seconds, also when nothing changes.
            if let ServerMessage::Rooms(rooms) = owner.recv().await
                && !holds(&rooms[0], sender)
            {
                return;
            }
        }
    };
    timeout(Duration::from_secs(9), gone).await.unwrap();
    // The owner did nothing either, but is there.
    owner.join(HALL).await;
}

#[tokio::test]
async fn a_client_that_comes_back_is_not_in_the_room_twice() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let room = owner.create_room(settings("small", 2, false)).await;
    // The same person on another device, which stays.
    let mut other = Client::guest(&server, "bob").await;
    other.join(room).await;
    let mut first = Client::sign_in(&server, password("bob", PASSWORD))
        .await
        .unwrap();
    first.join(room).await;

    // The server does not know yet that the first connection is of no use any more.
    let token = Auth::Token(first.token.unwrap());
    let mut second = Client::sign_in(&server, token).await.unwrap();
    let (old, new, stays) = (first.sender, second.sender, other.sender);
    let rooms = second.rooms(|_| true).await;
    assert!(rooms.iter().all(|room| !holds(room, old)), "left behind");
    // There is a place again in the full room.
    second.join(room).await;
    let is_there = |rooms: &[Room]| rooms.iter().any(|r| holds(r, new) && holds(r, stays));
    owner.rooms(is_there).await;
    // A program that still runs is not cut off, or the two would take turns for ever.
    first.rooms(is_there).await;
}

#[tokio::test]
async fn voice_reaches_only_those_in_the_room_who_listen() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let other = owner.create_room(settings("other", 4, false)).await;
    let alice = Client::guest(&server, "alice").await;
    let bob = Client::guest(&server, "bob").await;
    let mut deaf = Client::guest(&server, "deaf").await;
    let presence = Presence {
        muted: true,
        deafened: true,
    };
    deaf.send(ClientMessage::SetPresence(presence)).await;
    let me = deaf.sender;
    deaf.rooms(|rooms| {
        let members = rooms.iter().flat_map(|room| &room.members);
        members
            .into_iter()
            .any(|m| m.sender == me && m.presence == presence)
    })
    .await;
    owner.join(other).await;

    alice.speak(HALL, alice.sender, b"hi");
    bob.hears(b"hi").await;
    tokio::join!(
        alice.hears_nothing(),
        owner.hears_nothing(),
        deaf.hears_nothing()
    );
    // The lobby shows who speaks elsewhere.
    let speaker = alice.sender;
    owner
        .until(|m| (m == ServerMessage::Speaking(vec![speaker])).then_some(()))
        .await;
    owner
        .until(|m| (m == ServerMessage::Speaking(Vec::new())).then_some(()))
        .await;
}

#[tokio::test]
async fn one_at_a_time_plays_to_those_who_listen_together() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    owner.join(HALL).await;
    let mut alice = Client::guest(&server, "alice").await;
    let mut bob = Client::guest(&server, "bob").await;
    let mut quiet = Client::guest(&server, "quiet").await;
    // Knows nothing of this.
    let old = Client::guest(&server, "old").await;
    for client in [&mut owner, &mut alice, &mut bob] {
        client
            .send(ClientMessage::ListenTogether { hear: true })
            .await;
    }
    quiet
        .send(ClientMessage::ListenTogether { hear: false })
        .await;

    alice.play(b"too early");
    bob.hears_nothing().await;
    let start = |title: &str| ClientMessage::StartPlaying {
        title: Some(title.to_owned()),
    };
    alice
        .send(start(&format!(" a\nsong{}", "!".repeat(99))))
        .await;
    let sender = alice.sender;
    for client in [&mut owner, &mut alice, &mut bob, &mut quiet] {
        let player = client.told_player().await.unwrap();
        assert_eq!(player.sender, sender);
        let title = player.title.unwrap();
        assert!(title.starts_with("asong!") && title.len() < MAX_TITLE);
    }
    // Something else is told too, even without a name.
    tokio::time::sleep(Duration::from_millis(300)).await;
    alice
        .send(ClientMessage::StartPlaying { title: None })
        .await;
    for client in [&mut owner, &mut alice, &mut bob, &mut quiet] {
        let player = client.told_player().await.unwrap();
        assert_eq!((player.title, player.turn), (None, 1));
    }
    let start = start("mine");
    assert_eq!(bob.refused(start).await, ErrorCode::AlreadyPlaying);
    bob.play(b"forged");
    alice.play(b"song");
    bob.hears(b"song").await;
    owner.hears(b"song").await;
    tokio::join!(quiet.hears_nothing(), old.hears_nothing());

    let stop = ClientMessage::StopPlaying { sender };
    assert_eq!(bob.refused(stop.clone()).await, ErrorCode::NotAllowed);
    owner.send(stop).await;
    for client in [&mut owner, &mut alice, &mut bob, &mut quiet] {
        assert_eq!(client.told_player().await, None);
    }

    // Who comes later is told, and leaving ends it.
    bob.send(ClientMessage::StartPlaying { title: None }).await;
    assert_eq!(alice.told_player().await.unwrap().sender, bob.sender);
    let mut late = Client::guest(&server, "late").await;
    late.send(ClientMessage::ListenTogether { hear: true })
        .await;
    assert_eq!(late.told_player().await.unwrap().sender, bob.sender);
    bob.send(ClientMessage::Leave).await;
    assert_eq!(late.told_player().await, None);
}

#[tokio::test]
async fn forged_and_malformed_voice_is_dropped() {
    let server = start(true);
    let mut mallory = Client::owner(&server).await;
    let other = mallory.create_room(settings("other", 4, false)).await;
    mallory.join(other).await;
    let alice = Client::guest(&server, "alice").await;
    let bob = Client::guest(&server, "bob").await;

    mallory.speak(HALL, alice.sender, b"forged sender");
    mallory.speak(HALL, mallory.sender, b"wrong room");
    let garbage = Bytes::from_static(b"garbage");
    mallory.connection.send_datagram(garbage).unwrap();
    bob.hears_nothing().await;

    alice.speak(HALL, alice.sender, b"still works");
    bob.hears(b"still works").await;
}

#[tokio::test]
async fn everyone_sees_joins_leaves_roles_and_disconnects() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let mut bob = Client::guest(&server, "bob").await;
    let sender = bob.sender;
    let rooms = owner.rooms(|rooms| holds(&rooms[0], sender)).await;
    assert_eq!(rooms[0].members[0].account.name, "bob");

    owner.join(HALL).await;
    let boss = owner.sender;
    let rooms = bob.rooms(|rooms| holds(&rooms[0], boss)).await;
    let seen = rooms[0].members.iter().find(|m| m.sender == boss);
    assert_eq!(seen.unwrap().account.role, Role::Owner, "members see roles");

    bob.send(ClientMessage::Leave).await;
    owner.rooms(|rooms| !holds(&rooms[0], sender)).await;
    bob.join(HALL).await;
    owner.rooms(|rooms| holds(&rooms[0], sender)).await;
    bob.connection.close(0_u32.into(), b"");
    owner.rooms(|rooms| !holds(&rooms[0], sender)).await;
}

#[tokio::test]
async fn only_managers_change_rooms_and_only_the_owner_appoints_them() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let mut bob = Client::guest(&server, "bob").await;
    let user = bob.account.user;
    let create = ClientMessage::CreateRoom(settings("bob's", 4, false));
    let room = HALL;
    let role = Role::Admin;
    for forbidden in [
        create.clone(),
        ClientMessage::EditRoom {
            room,
            settings: settings("mine", 4, false),
        },
        ClientMessage::DeleteRoom { room },
        ClientMessage::CreateInvite { room: None },
        ClientMessage::SetRole { user, role },
    ] {
        assert_eq!(bob.refused(forbidden).await, ErrorCode::NotAllowed);
    }

    owner.send(ClientMessage::SetRole { user, role }).await;
    bob.until(|m| matches!(m, ServerMessage::Account(a) if a.role == role).then_some(()))
        .await;
    let created = bob.create_room(settings("bob's", 4, false)).await;
    let owner_user = owner.account.user;
    for (user, role) in [
        (owner_user, Role::Member),
        (user, Role::Owner),
        (999, Role::Admin),
    ] {
        let message = ClientMessage::SetRole { user, role };
        assert_eq!(owner.refused(message).await, ErrorCode::NotAllowed);
    }

    // Bad and duplicate settings.
    for (settings, code) in [
        (settings(" ", 4, false), ErrorCode::InvalidRoom),
        (settings("x", 1, false), ErrorCode::InvalidRoom),
        (settings("x", 33, false), ErrorCode::InvalidRoom),
        (settings("BOB'S", 4, false), ErrorCode::RoomNameTaken),
    ] {
        let message = ClientMessage::CreateRoom(settings);
        assert_eq!(bob.refused(message).await, code);
    }

    // Deleting takes everyone out.
    bob.join(created).await;
    owner
        .send(ClientMessage::DeleteRoom { room: created })
        .await;
    bob.rooms(|rooms| rooms.len() == 1 && rooms[0].members.is_empty())
        .await;
}

#[tokio::test]
async fn a_full_room_refuses_without_leaving_the_current_one() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let small = owner.create_room(settings("small", 2, false)).await;
    let mut late = Client::guest(&server, "late").await;
    let friend = Client::guest(&server, "friend").await;
    owner.join(small).await;
    let mut second = Client::guest(&server, "second").await;
    second.join(small).await;

    let code = late.refused(ClientMessage::Join { room: small }).await;
    assert_eq!(code, ErrorCode::RoomFull);
    friend.speak(HALL, friend.sender, b"still here");
    late.hears(b"still here").await;
}

#[tokio::test]
async fn private_rooms_show_only_to_managers_and_the_invited() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let secret = owner.create_room(settings("secret", 4, true)).await;
    let mut bob = Client::guest(&server, "bob").await;
    let hidden = bob.refused(ClientMessage::Join { room: secret }).await;
    assert_eq!(hidden, ErrorCode::NoSuchRoom);

    let wrong = ClientMessage::UseInvite {
        code: "WRONG".to_owned(),
    };
    assert_eq!(bob.refused(wrong).await, ErrorCode::InvalidCode);
    let code = owner.invite(Some(secret)).await;
    bob.send(ClientMessage::UseInvite { code: code.clone() })
        .await;
    bob.rooms(|rooms| rooms.len() == 2).await;
    bob.join(secret).await;

    // A new account gets in with the same link.
    let mut carol = Client::sign_in(&server, register("carol", &code))
        .await
        .unwrap();
    carol.rooms(|rooms| rooms.len() == 2).await;

    // Closing an open room keeps those inside.
    carol.join(HALL).await;
    owner
        .send(ClientMessage::EditRoom {
            room: HALL,
            settings: settings("closed", 4, true),
        })
        .await;
    let inside = carol
        .rooms(|rooms| rooms[0].settings.name == "closed")
        .await;
    assert!(holds(&inside[0], carol.sender));
    let mut dave = Client::sign_in(&server, register("dave", ""))
        .await
        .unwrap();
    dave.rooms(<[Room]>::is_empty).await;

    // A dismissed admin loses the rooms they only managed.
    let user = dave.account.user;
    for (role, count) in [(Role::Admin, 2), (Role::Member, 0)] {
        owner.send(ClientMessage::SetRole { user, role }).await;
        dave.rooms(|rooms| rooms.len() == count).await;
    }
}

#[tokio::test]
async fn avatars_are_checked_stored_and_seen_by_others() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let bob = Client::guest(&server, "bob").await;
    let refused = FileReply::Refused(ErrorCode::InvalidImage);
    let mut broken = jpeg(64);
    broken.truncate(100);
    for image in [
        b"not an image".to_vec(),
        broken,
        jpeg(513),
        vec![0; MAX_AVATAR + 1],
    ] {
        assert_eq!(bob.file(FileRequest::PutAvatar(image)).await, refused);
    }
    let unknown = FileRequest::GetAvatar(AvatarId([1; 16]));
    assert_eq!(owner.file(unknown).await, refused);

    let image = jpeg(256);
    let put = FileRequest::PutAvatar(image.clone());
    assert_eq!(bob.file(put).await, FileReply::Done);
    let avatar = |rooms: &[Room]| {
        let member = rooms[0].members.first()?;
        member.account.avatar
    };
    let rooms = owner.rooms(|rooms| avatar(rooms).is_some()).await;
    let id = avatar(&rooms).unwrap();
    let seen = owner.file(FileRequest::GetAvatar(id)).await;
    assert_eq!(seen, FileReply::Avatar(image));

    assert_eq!(bob.file(FileRequest::RemoveAvatar).await, FileReply::Done);
    owner
        .rooms(|rooms| rooms[0].members.len() == 1 && avatar(rooms).is_none())
        .await;
}

#[tokio::test]
async fn stats_cover_every_member() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    owner.join(HALL).await;
    let bob = Client::guest(&server, "bob").await;
    let wanted = [owner.sender, bob.sender];
    owner
        .until(|message| match message {
            ServerMessage::Stats(stats) => stats.iter().map(|s| s.sender).eq(wanted).then_some(()),
            _ => None,
        })
        .await;
}

#[tokio::test]
async fn a_different_fingerprint_is_refused() {
    let server = start(true);
    let other = ServerIdentity::generate().unwrap().fingerprint();
    let endpoint = client_endpoint(server.addr).unwrap();
    let result = connect(&endpoint, server.addr, other).await;
    assert!(matches!(result, Err(ConnectError::FingerprintMismatch)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_server_makes_no_account_and_keeps_the_invite() {
    let server = start(false);
    let mut owner = Client::owner(&server).await;
    let code = owner.invite(None).await;
    let token = owner.token.unwrap();
    // Not all at once: a busy machine would take too long for some of them.
    let mut others = Vec::new();
    while others.len() < callio_server::MAX_CLIENTS - 1 {
        let mut some = tokio::task::JoinSet::new();
        for _ in others.len()..(others.len() + 23).min(callio_server::MAX_CLIENTS - 1) {
            let server = server.clone();
            some.spawn(async move { Client::sign_in(&server, Auth::Token(token)).await });
        }
        others.extend(some.join_all().await);
    }
    assert!(others.iter().all(Result::is_ok));

    let auth = || register("alice", &code);
    let refused = Client::sign_in(&server, auth()).await;
    assert_eq!(refused.err(), Some(ErrorCode::ServerFull));
    let last = others.pop().unwrap().unwrap();
    last.connection.close(0_u32.into(), b"");
    let entered = async {
        loop {
            match Client::sign_in(&server, auth()).await {
                Ok(alice) => return alice,
                Err(code) => assert_eq!(code, ErrorCode::ServerFull),
            }
        }
    };
    let alice = timeout(WAIT, entered).await.expect("there is a place now");
    assert_eq!(alice.account.name, "alice");
}

#[tokio::test]
async fn an_answered_invite_tells_what_it_opened() {
    let server = start(true);
    let mut owner = Client::owner(&server).await;
    let room = owner.create_room(settings("secret", 4, true)).await;
    let codes = [owner.invite(Some(room)).await, owner.invite(None).await];
    let mut bob = Client::guest(&server, "bob").await;
    // Again for a room that is open already.
    let expected = [(0, Some(room)), (0, Some(room)), (1, None)];
    for (code, room) in expected {
        let code = codes[code].clone();
        bob.send(ClientMessage::UseInvite { code }).await;
        let answer = async {
            loop {
                let stream = bob.connection.accept_uni().await.unwrap();
                let notice = ControlReceiver::new(stream).recv().await.unwrap();
                if let Some(Notice::InviteUsed { room }) = notice {
                    return room;
                }
            }
        };
        assert_eq!(timeout(WAIT, answer).await.unwrap(), room);
    }
}

#[tokio::test]
async fn nobody_floods_a_room_with_voice() {
    let server = start(true);
    let _owner = Client::owner(&server).await;
    let alice = Client::guest(&server, "alice").await;
    let bob = Client::guest(&server, "bob").await;
    let speak = || alice.speak(HALL, alice.sender, b"voice");
    for _ in 0..40 {
        for _ in 0..20 {
            speak();
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let mut heard = 0;
    while let Ok(datagram) = timeout(QUIET, bob.connection.read_datagram()).await {
        datagram.expect("bob is still connected");
        heard += 1;
    }
    // A second's worth, and what the sending itself took.
    assert!((50..300).contains(&heard), "heard {heard} of 800");
    speak();
    bob.hears(b"voice").await;
}

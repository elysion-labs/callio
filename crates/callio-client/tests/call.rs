//! Whole clients with fake devices against a real server.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use callio_audio_device::{
    AudioBackend, AudioError, AudioSelection, AudioSession, Capture, DeviceList, OpenRequest, Tap,
    fake::{FakeBackend, device},
};
use callio_client::{
    Account, AecMode, Auth, Client, ClientConfig, Command, ConnectionState, Effect, Emoji,
    ErrorCode, Meter, MusicQuality, Problem, Quality, Role, Room, RoomSettings, ServerAddress,
    ServerInfo, SignInError, SignOut, Snapshot, Sounds, Source, Suppressor, Talk, Token,
    VoiceSettings, look_up, sign_in,
};
use callio_proto::{ClientMessage, PROTOCOL_VERSION, ServerMessage};
use callio_server::{Options, Server, Store};
use callio_transport::{ControlReceiver, ControlSender, ServerIdentity, server_endpoint};
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use quinn::{Connection, Endpoint};
use rtrb::{Producer, RingBuffer};
use tokio::{
    runtime::Runtime,
    time::{Instant, sleep, timeout},
};

const WAIT: Duration = Duration::from_secs(10);
const PASSWORD: &str = "correct horse";
/// The room every server starts with.
const HALL: u32 = 1;
/// The fake microphones play tones, which are not speech.
const TONE: VoiceSettings = VoiceSettings {
    quality: Quality::Voice,
    aec: AecMode::System,
    // A network would take the tones for noise.
    noise_suppression: Some(Suppressor::Steady),
    automatic_gain: true,
    soften: true,
    limiter: true,
    talk: Talk::Always,
    input_volume: 1.0,
    output_volume: 1.0,
    music_volume: 1.0,
    share_volume: 1.0,
    share_quality: MusicQuality::High,
    // They would pass for voices.
    sounds: Sounds {
        own: false,
        members: false,
        effects: 1.0,
    },
    mute_reminder: false,
};

/// A server that can vanish at once, like a crashed process.
struct TestServer {
    identity: ServerIdentity,
    store: Arc<Store>,
    setup_code: String,
    addr: SocketAddr,
    runtime: Option<Runtime>,
}

impl TestServer {
    fn start() -> Self {
        let mut server = Self {
            identity: ServerIdentity::generate().unwrap(),
            store: Arc::new(Store::in_memory().unwrap()),
            setup_code: String::new(),
            addr: "127.0.0.1:0".parse().unwrap(),
            runtime: None,
        };
        server.resume();
        server
    }

    fn resume(&mut self) {
        let runtime = Runtime::new().unwrap();
        let entered = runtime.enter();
        let server = Server::bind(
            self.addr,
            &self.identity,
            Arc::clone(&self.store),
            Options {
                open: true,
                ..Options::default()
            },
        )
        .unwrap();
        if let Some(code) = server.setup_code() {
            code.clone_into(&mut self.setup_code);
        }
        self.addr = server.local_addr().unwrap();
        runtime.spawn(server.run());
        drop(entered);
        self.runtime = Some(runtime);
    }

    fn crash(&mut self) {
        self.runtime.take().unwrap().shutdown_background();
    }

    fn address(&self) -> ServerAddress {
        ServerAddress {
            host: self.addr.to_string(),
            fingerprint: self.identity.fingerprint(),
        }
    }

    async fn register(&self, name: &str, code: &str) -> Result<Token, SignInError> {
        let auth = Auth::Register {
            name: name.to_owned(),
            password: PASSWORD.to_owned(),
            code: code.to_owned(),
        };
        let answer = sign_in(self.address(), auth).unwrap().await.unwrap();
        answer.map(|(_, token)| token)
    }

    /// A client of a new account. The first one owns the server.
    async fn client(&self, name: &str, audio: &Arc<FakeBackend>) -> Client {
        let claimed = look_up(self.address()).unwrap().await.unwrap();
        let code = if claimed.unwrap().claimed {
            ""
        } else {
            &self.setup_code
        };
        let token = self.register(name, code).await.unwrap();
        self.start_client(token, audio)
    }

    fn start_client(&self, token: Token, audio: &Arc<FakeBackend>) -> Client {
        self.start_with(token, TONE, audio.clone())
    }

    fn start_with(
        &self,
        token: Token,
        voice: VoiceSettings,
        audio: Arc<dyn AudioBackend>,
    ) -> Client {
        let config = ClientConfig {
            server: self.address(),
            token,
            audio: AudioSelection::default(),
            voice,
            volumes: HashMap::new(),
        };
        Client::start(config, audio).unwrap()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if self.runtime.is_some() {
            self.crash();
        }
    }
}

async fn until(client: &Client, what: &str, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let mut snapshots = client.subscribe();
    let result = timeout(WAIT, snapshots.wait_for(|s| wanted(s))).await;
    match result {
        Ok(snapshot) => snapshot.unwrap().clone(),
        Err(_) => panic!("not in time: {what}; {:#?}", client.subscribe().borrow()),
    }
}

fn members(snapshot: &Snapshot) -> impl Iterator<Item = &callio_client::Member> {
    snapshot
        .current()
        .into_iter()
        .flat_map(|room| &room.members)
}

fn find<'a>(snapshot: &'a Snapshot, name: &str) -> Option<&'a Room> {
    snapshot.rooms.iter().find(|r| r.settings.name == name)
}

fn level(audio: &FakeBackend) -> f32 {
    let played = audio.played();
    let recent = &played[played.len().saturating_sub(9_600)..];
    (recent.iter().map(|s| s * s).sum::<f32>() / recent.len().max(1) as f32).sqrt()
}

async fn until_level(audio: &FakeBackend, what: &str, wanted: impl Fn(f32) -> bool) {
    let deadline = Instant::now() + WAIT;
    while !wanted(level(audio)) {
        assert!(Instant::now() < deadline, "{what}: level {}", level(audio));
        sleep(Duration::from_millis(20)).await;
    }
}

/// Like [`until_level`], but ignores what was played before the devices closed.
async fn until_playing(audio: &FakeBackend, what: &str, wanted: bool) {
    let deadline = Instant::now() + WAIT;
    loop {
        let before = audio.played();
        // Longer than what `level` looks at.
        sleep(Duration::from_millis(200)).await;
        if (audio.played() != before && LOUD(level(audio))) == wanted {
            return;
        }
        assert!(Instant::now() < deadline, "{what}");
    }
}

const LOUD: fn(f32) -> bool = |level| level > 0.02;
const SILENT: fn(f32) -> bool = |level| level < 0.001;

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_hear_each_other_and_mute_works() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio).await;
    let bob = server.client("bob", &bob_audio).await;
    until(&bob, "online", |s| s.me.is_some()).await;
    assert!(
        bob_audio.opened().is_empty(),
        "the microphone waits for a room"
    );
    alice.command(Command::Join(HALL));
    bob.command(Command::Join(HALL));

    let snapshot = until(&bob, "both links measured", |s| {
        s.joined && s.links.len() == 2 && !s.waits.is_empty()
    })
    .await;
    let alice_id = until(&alice, "online", |s| s.me.is_some())
        .await
        .me
        .unwrap();
    let names: Vec<_> = members(&snapshot)
        .map(|m| m.account.name.as_str())
        .collect();
    assert_eq!(names, ["alice", "bob"]);
    until_level(&bob_audio, "bob hears alice", LOUD).await;
    let delay = snapshot.voice_delay(alice_id).unwrap();
    assert!((60..700).contains(&delay), "{delay} ms");
    assert_eq!(snapshot.voice_delay(snapshot.me.unwrap()), None);
    until(&bob, "both versions", |s| {
        let versions = s.versions.as_ref();
        versions.is_some_and(|v| v.len() == 2 && v[&alice_id] == env!("CARGO_PKG_VERSION"))
    })
    .await;
    until(&bob, "alice speaks", |s| s.speaking.contains(&alice_id)).await;

    alice.command(Command::SetMuted(true));
    until(&bob, "alice is quiet", |s| !s.speaking.contains(&alice_id)).await;
    until_level(&bob_audio, "bob hears nothing", SILENT).await;
    until(&bob, "alice shows as muted", |s| {
        members(s).any(|m| m.sender == alice_id && m.presence.muted)
    })
    .await;

    alice.shutdown();
    until(&bob, "alice left", |s| members(s).count() == 1).await;
}

/// Commands that follow each other before the server answers.
#[tokio::test(flavor = "multi_thread")]
async fn entering_and_leaving_at_once_ends_where_the_user_wants() {
    let server = TestServer::start();
    let audio = [440.0, 0.0].map(|tone| Arc::new(FakeBackend::new(tone)));
    let alice = server.client("alice", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    alice.command(Command::Join(HALL));
    let alice_id = until(&alice, "in", |s| s.joined).await.me.unwrap();
    let bob_id = until(&bob, "online", |s| s.me.is_some()).await.me.unwrap();

    for _ in 0..3 {
        // Out in the end, and able to enter again.
        bob.command(Command::Join(HALL));
        bob.command(Command::Leave);
        sleep(Duration::from_millis(300)).await;
        until(&alice, "bob is out", |s| members(s).count() == 1).await;
        assert_eq!(bob.subscribe().borrow().room, None);

        // In in the end.
        for command in [Command::Join(HALL), Command::Leave, Command::Join(HALL)] {
            bob.command(command);
        }
        until_playing(&audio[1], "bob hears alice", true).await;
        // From inside the room too.
        for command in [Command::Leave, Command::Join(HALL)] {
            bob.command(command);
        }
        sleep(Duration::from_millis(300)).await;
        until(&bob, "still in", |s| {
            s.joined && members(s).any(|m| m.sender == alice_id)
        })
        .await;
        until(&alice, "bob is in", |s| {
            members(s).any(|m| m.sender == bob_id)
        })
        .await;
        until_playing(&audio[1], "bob still hears alice", true).await;
        bob.command(Command::Leave);
        until_playing(&audio[1], "silence outside", false).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_returns_within_two_seconds_of_the_server() {
    let mut server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio).await;
    let bob = server.client("bob", &bob_audio).await;
    alice.command(Command::Join(HALL));
    bob.command(Command::Join(HALL));
    until_level(&bob_audio, "bob hears alice", LOUD).await;

    server.crash();
    for client in [&alice, &bob] {
        until(client, "loss noticed", |s| {
            matches!(s.connection, ConnectionState::Reconnecting { .. })
        })
        .await;
    }
    until_level(&bob_audio, "silence while offline", SILENT).await;

    server.resume();
    let back = Instant::now();
    until_level(&bob_audio, "voice is back", LOUD).await;
    assert!(
        back.elapsed() < Duration::from_secs(2),
        "{:?}",
        back.elapsed()
    );
    assert_eq!(bob.subscribe().borrow().room, Some(HALL));
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_can_vanish_return_and_change_during_a_call() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio).await;
    let bob = server.client("bob", &bob_audio).await;
    alice.command(Command::Join(HALL));
    bob.command(Command::Join(HALL));
    until_level(&bob_audio, "bob hears alice", LOUD).await;

    let mut devices = DeviceList {
        inputs: vec![device("mic"), device("usb")],
        outputs: vec![device("speakers")],
        default_input: Some("mic".into()),
        default_output: Some("speakers".into()),
    };
    alice_audio.set_devices(devices.clone());
    until(&alice, "usb listed", |s| s.audio.devices.inputs.len() == 2).await;
    alice.command(Command::SelectAudio(AudioSelection {
        input: Some("usb".into()),
        output: None,
    }));
    let uses = |id: &'static str| move |s: &Snapshot| s.audio.input.as_deref() == Some(id);
    until(&alice, "usb in use", uses("usb")).await;

    let usb = devices.inputs.pop().unwrap();
    alice_audio.set_devices(devices.clone());
    alice_audio.lose_streams();
    until(&alice, "back to the default", uses("mic")).await;
    devices.inputs.push(usb);
    alice_audio.set_devices(devices);
    until(&alice, "usb again", uses("usb")).await;

    until_level(&bob_audio, "bob still hears alice", LOUD).await;
    assert_eq!(
        alice.subscribe().borrow().connection,
        ConnectionState::Online
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_without_a_microphone_still_listens() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    bob_audio.set_devices(DeviceList {
        outputs: vec![device("speakers")],
        default_output: Some("speakers".into()),
        ..DeviceList::default()
    });
    let alice = server.client("alice", &alice_audio).await;
    let bob = server.client("bob", &bob_audio).await;
    alice.command(Command::Join(HALL));
    bob.command(Command::Join(HALL));
    until_level(&bob_audio, "bob hears alice", LOUD).await;
    assert_eq!(bob.subscribe().borrow().audio.aec, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_taken_out_of_the_room_stays_out() {
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let owner = server.client("alice", &audio).await;
    let bob = server.client("bob", &audio).await;
    bob.command(Command::Join(HALL));
    let sender = until(&bob, "in the hall", |s| s.joined).await.me.unwrap();
    until(&owner, "bob shows", |s| !s.rooms[0].members.is_empty()).await;
    owner.command(Command::Kick(sender));
    until(&bob, "out", |s| s.room.is_none()).await;

    let version = Some(env!("CARGO_PKG_VERSION").to_owned());
    until(&owner, "the version", |s| s.server_version == version).await;
    owner.command(Command::ListPeople);
    let listed = until(&owner, "the list", |s| s.people.is_some()).await;
    let people = listed.people.unwrap();
    assert_eq!(people.len(), 2);
    let user = people[1].account.user;
    owner.command(Command::RemoveAccount(user));
    let signed_out = SignInError::Refused(ErrorCode::SignedOut);
    until(&bob, "signed out", |s| {
        s.connection == ConnectionState::Failed(signed_out)
    })
    .await;
    until(&owner, "gone from the list", |s| {
        s.people.as_ref().is_some_and(|people| people.len() == 1)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn permanent_failures_stop_the_client() {
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let failed = |error| move |s: &Snapshot| s.connection == ConnectionState::Failed(error);
    let token = server.register("alice", &server.setup_code).await.unwrap();
    let alice = server.start_client(token, &audio);
    until(&alice, "online", |s| s.account.is_some()).await;
    assert_eq!(alice.sign_out().await, SignOut::Revoked);
    let alice = server.start_client(token, &audio);
    let signed_out = SignInError::Refused(ErrorCode::SignedOut);
    until(&alice, "signed out", failed(signed_out)).await;

    let mut impostor = TestServer::start();
    impostor.identity = ServerIdentity::generate().unwrap();
    let deceived = impostor.start_client(Token([7; 32]), &audio);
    let mismatch = SignInError::FingerprintMismatch;
    until(&deceived, "mismatch", failed(mismatch)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_tells_what_is_wrong() {
    let server = TestServer::start();
    let refused = |code| Err(SignInError::Refused(code));
    let taken = server.register("alice", "wrong").await;
    assert_eq!(taken, refused(ErrorCode::InvalidCode));
    server.register("alice", &server.setup_code).await.unwrap();
    let taken = server.register("Alice", "").await;
    assert_eq!(taken, refused(ErrorCode::NameTaken));

    let auth = |password: &str| Auth::Password {
        name: "alice".to_owned(),
        password: password.to_owned(),
        code: String::new(),
    };
    let try_password = async |password| {
        let answer = sign_in(server.address(), auth(password)).unwrap().await;
        answer.unwrap().map(|(account, _)| account.role)
    };
    assert_eq!(try_password(PASSWORD).await, Ok(Role::Owner));
    let wrong = try_password("wrong horse").await;
    assert_eq!(
        wrong,
        Err(SignInError::Refused(ErrorCode::WrongCredentials))
    );

    let nowhere = ServerAddress {
        host: "127.0.0.1:9".to_owned(),
        ..server.address()
    };
    let answer = look_up(nowhere).unwrap().await.unwrap();
    assert_eq!(answer, Err(SignInError::Unreachable));
}

#[tokio::test(flavor = "multi_thread")]
async fn rooms_can_be_made_filled_and_removed() {
    let server = TestServer::start();
    let audio = || Arc::new(FakeBackend::new(0.0));
    let owner = server.client("owner", &audio()).await;
    let bob = server.client("bob", &audio()).await;
    let small = RoomSettings {
        name: "small".to_owned(),
        capacity: 2,
        private: false,
    };
    owner.command(Command::Join(HALL));
    until(&owner, "in the hall", |s| s.joined).await;
    owner.command(Command::CreateRoom(small.clone()));
    let seen = until(&bob, "the new room", |s| find(s, "small").is_some()).await;
    let id = find(&seen, "small").unwrap().id;
    owner.command(Command::Join(id));
    until(&owner, "moved", |s| s.joined && s.room == Some(id)).await;
    let dave = server.client("dave", &audio()).await;
    dave.command(Command::Join(id));
    until(&dave, "the last place", |s| s.joined).await;

    bob.command(Command::Join(HALL));
    until(&bob, "in the hall", |s| s.joined).await;
    bob.command(Command::Join(id));
    let full = Problem::Refused(ErrorCode::RoomFull);
    let back = until(&bob, "full", |s| {
        s.problem.as_ref().is_some_and(|p| p.value == full)
    })
    .await;
    assert_eq!((back.room, back.joined), (Some(HALL), true));
    // Refused, but the user already turned back.
    for command in [Command::Join(id), Command::Leave, Command::Join(HALL)] {
        bob.command(command);
    }
    sleep(Duration::from_millis(300)).await;
    until(&bob, "back in the hall", |s| {
        s.joined && s.room == Some(HALL) && members(s).any(|m| Some(m.sender) == s.me)
    })
    .await;
    bob.command(Command::DeleteRoom(id));
    let denied = Problem::Refused(ErrorCode::NotAllowed);
    until(&bob, "not allowed", |s| {
        s.problem.as_ref().is_some_and(|p| p.value == denied)
    })
    .await;

    owner.command(Command::DeleteRoom(id));
    until(&owner, "out", |s| {
        s.room.is_none() && find(s, "small").is_none()
    })
    .await;

    let user = until(&bob, "signed in", |s| s.account.is_some()).await;
    let user = user.account.unwrap().user;
    owner.command(Command::SetRole(user, Role::Admin));
    until(&bob, "promoted", |s| {
        s.account.as_ref().is_some_and(|a| a.role == Role::Admin)
    })
    .await;
    bob.command(Command::CreateRoom(RoomSettings {
        name: "den".to_owned(),
        capacity: 5,
        private: true,
    }));
    let den = until(&bob, "the den", |s| find(s, "den").is_some()).await;
    let den = find(&den, "den").unwrap().id;
    bob.command(Command::CreateInvite(Some(den)));
    let invite = until(&bob, "an invite", |s| s.invite.is_some()).await;
    let invite = invite.invite.unwrap().value;
    assert_eq!(invite.room, Some(den));
    assert_eq!(invite.link.server, server.addr.to_string());

    let carol = server.client("carol", &audio()).await;
    let first = until(&carol, "rooms", |s| !s.rooms.is_empty()).await;
    assert!(find(&first, "den").is_none(), "private rooms stay hidden");
    // The second time it opens nothing new.
    for _ in 0..2 {
        let last = carol.subscribe().borrow().invite_used.clone();
        carol.command(Command::UseInvite(invite.link.code.clone()));
        let answer = until(&carol, "an answer", |s| s.invite_used != last).await;
        assert_eq!(answer.invite_used.unwrap().value, Some(den));
    }
    until(&carol, "the den", |s| find(s, "den").is_some()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn avatars_reach_the_others() {
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let alice = server.client("alice", &audio).await;
    let bob = server.client("bob", &audio).await;
    until(&alice, "online", |s| s.account.is_some()).await;
    alice.command(Command::Join(HALL));
    let mut image = Vec::new();
    JpegEncoder::new(&mut image)
        .encode_image(&RgbImage::new(64, 64))
        .unwrap();
    alice.command(Command::SetAvatar(Some(image.clone())));
    let avatar = |s: &Snapshot| {
        let mut members = s.rooms.iter().flat_map(|room| &room.members);
        members.find_map(|m| m.account.avatar)
    };
    let seen = until(&bob, "the avatar is known", |s| avatar(s).is_some()).await;
    let id = avatar(&seen).unwrap();
    let mut avatars = bob.avatars();
    let avatars = timeout(WAIT, avatars.wait_for(|a| a.contains_key(&id))).await;
    assert_eq!(avatars.unwrap().unwrap()[&id], image);

    // Someone who starts the app sees their own, in no room.
    let token = server.register("carol", "").await.unwrap();
    let carol = server.start_client(token, &audio);
    until(&carol, "online", |s| s.account.is_some()).await;
    carol.command(Command::SetAvatar(Some(image)));
    until(&carol, "stored", |s| {
        s.account.as_ref().is_some_and(|a| a.avatar.is_some())
    })
    .await;
    carol.shutdown();
    let carol = server.start_client(token, &audio);
    let mut avatars = carol.avatars();
    let own = timeout(WAIT, avatars.wait_for(|a| a.contains_key(&id))).await;
    own.expect("no avatar in time").unwrap();

    alice.command(Command::SetAvatar(None));
    until(&bob, "no avatar", |s| avatar(s).is_none()).await;
    alice.command(Command::SetAvatar(Some(b"not an image".to_vec())));
    let refused = Problem::Refused(ErrorCode::InvalidImage);
    until(&alice, "refused", |s| {
        s.problem.as_ref().is_some_and(|p| p.value == refused)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_settings_apply_during_a_call() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio).await;
    let bob = server.client("bob", &bob_audio).await;
    alice.command(Command::Join(HALL));
    bob.command(Command::Join(HALL));
    until_level(&bob_audio, "bob hears alice", LOUD).await;
    let user = until(&alice, "online", |s| s.account.is_some()).await;
    let user = user.account.unwrap().user;

    for (volume, wanted) in [(0.0, SILENT), (1.0, LOUD)] {
        bob.command(Command::SetVolume { user, volume });
        until_level(&bob_audio, "alice's volume", wanted).await;
    }
    let sender = alice.subscribe().borrow().me.unwrap();
    for (deafened, wanted) in [(true, SILENT), (false, LOUD)] {
        bob.command(Command::SetDeafened(deafened));
        until_level(&bob_audio, "deafened", wanted).await;
        // Bob still sees who speaks. The server tells it every 200 ms.
        sleep(Duration::from_millis(600)).await;
        until(&bob, "alice speaks", |s| s.speaking.contains(&sender)).await;
    }
    for (output_volume, wanted) in [(0.0, SILENT), (1.0, LOUD)] {
        bob.command(Command::SetVoice(VoiceSettings {
            output_volume,
            ..TONE
        }));
        until_level(&bob_audio, "master volume", wanted).await;
    }

    let opened = alice_audio.opened().len();
    let push = VoiceSettings {
        talk: Talk::Push,
        ..TONE
    };
    alice.command(Command::SetVoice(push));
    until_level(&bob_audio, "key up", SILENT).await;
    alice.command(Command::SetPushed(true));
    until_level(&bob_audio, "key down", LOUD).await;
    alice.command(Command::SetVoice(VoiceSettings {
        noise_suppression: None,
        ..TONE
    }));
    sleep(Duration::from_millis(300)).await;
    until_level(&bob_audio, "processing changed", LOUD).await;
    assert_eq!(alice_audio.opened().len(), opened, "devices keep running");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_microphone_can_be_tried_outside_a_room() {
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(440.0));
    let alice = server.client("alice", &audio).await;
    let mut meter = alice.meter();
    alice.command(Command::SetMonitoring(true));
    let loud = |meter: &Meter| meter.level > 0.3;
    timeout(WAIT, meter.wait_for(loud)).await.unwrap().unwrap();
    alice.command(Command::PlayChime);
    until_level(&audio, "chime", |level| level > 0.005).await;
    alice.command(Command::SetMonitoring(false));
    until(&alice, "stopped", |s| s.audio.aec.is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trying_sounds_leaves_the_microphone_off() {
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(440.0));
    let alice = server.client("alice", &audio).await;
    until(&alice, "devices", |s| s.audio.input.is_some()).await;
    alice.command(Command::SetPreviewing(true));
    alice.command(Command::PlayChime);
    until_level(&audio, "chime", |level| level > 0.005).await;
    let opened = audio.opened();
    assert!(!opened.is_empty() && opened.iter().all(|o| o.route.input.is_none()));
    assert!(alice.subscribe().borrow().audio.input.is_some(), "it shows");

    // A call needs it, whatever else shows.
    alice.command(Command::Join(HALL));
    until(&alice, "the microphone", |s| s.audio.aec.is_some()).await;
    alice.command(Command::SetPreviewing(false));
    alice.command(Command::Leave);
    until(&alice, "stopped", |s| s.audio.aec.is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_microphone_that_was_taken_works_once_it_is_free() {
    let server = TestServer::start();
    let audio = [440.0, 0.0].map(|tone| Arc::new(FakeBackend::new(tone)));
    let alice = server.client("alice", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    audio[0].take_microphone(true);
    for client in [&alice, &bob] {
        client.command(Command::Join(HALL));
    }
    until(&alice, "no microphone", |s| s.audio.input_error.is_some()).await;
    sleep(Duration::from_millis(2_500)).await;
    let opened = audio[0].opened();
    let both = opened.iter().filter(|o| o.route.output.is_some());
    assert_eq!(both.count(), 1, "what plays is not interrupted");
    audio[0].take_microphone(false);
    until(&alice, "the microphone", |s| {
        s.audio.input_error.is_none() && s.audio.aec.is_some()
    })
    .await;
    until_level(&audio[1], "bob hears alice", LOUD).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_call_releases_the_devices_and_comes_back() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio).await;
    let bob = server.client("bob", &bob_audio).await;
    alice.command(Command::Join(HALL));
    bob.command(Command::Join(HALL));
    until_level(&bob_audio, "bob hears alice", LOUD).await;

    alice.command(Command::SetHeld(true));
    let held = until(&alice, "held", |s| s.held && s.audio.aec.is_none()).await;
    assert_eq!(held.room, Some(HALL));
    until_level(&bob_audio, "silence while held", SILENT).await;
    let opened = alice_audio.opened().len();
    sleep(Duration::from_millis(1_500)).await;
    assert_eq!(alice_audio.opened().len(), opened, "devices stay released");

    alice.command(Command::SetHeld(false));
    until_level(&bob_audio, "bob hears alice again", LOUD).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sounds_tell_what_happens_unless_turned_off() {
    const AUDIBLE: fn(f32) -> bool = |level| level > 0.005;
    let mut server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let alice = server.client("alice", &audio).await;
    let bob = server.client("bob", &Arc::new(FakeBackend::new(0.0))).await;
    let sounds = |own, members| {
        Command::SetVoice(VoiceSettings {
            sounds: Sounds {
                own,
                members,
                effects: 1.0,
            },
            ..TONE
        })
    };

    alice.command(sounds(true, true));
    alice.command(Command::Join(HALL));
    until_level(&audio, "alice entered", AUDIBLE).await;
    until_level(&audio, "and then", SILENT).await;
    bob.command(Command::Join(HALL));
    until_level(&audio, "bob came", AUDIBLE).await;
    until_level(&audio, "and then", SILENT).await;
    bob.command(Command::Leave);
    until_level(&audio, "bob went", AUDIBLE).await;
    until_level(&audio, "and then", SILENT).await;
    alice.command(Command::SetMuted(true));
    until_level(&audio, "alice muted", AUDIBLE).await;
    until_level(&audio, "and then", SILENT).await;

    server.crash();
    until_level(&audio, "connection lost", AUDIBLE).await;
    until_level(&audio, "and then", SILENT).await;
    server.resume();
    until_level(&audio, "connection restored", AUDIBLE).await;
    until_level(&audio, "and then", SILENT).await;

    // Turning the others' sounds off leaves the own ones.
    alice.command(sounds(true, false));
    until(&bob, "bob is back", |s| {
        s.connection == ConnectionState::Online
    })
    .await;
    bob.command(Command::Join(HALL));
    until(&alice, "bob came again", |s| members(s).count() == 2).await;
    stays_silent(&audio).await;

    let opened = audio.opened().len();
    alice.command(Command::Leave);
    until_level(&audio, "alice left", AUDIBLE).await;
    until(&alice, "microphone stopped", |s| s.audio.aec.is_none()).await;
    alice.command(sounds(false, false));
    sleep(Duration::from_secs(1)).await;
    let last = audio.played();
    sleep(Duration::from_millis(200)).await;
    assert_eq!(audio.played(), last, "the devices closed after the sound");
    assert_eq!(audio.opened().len(), opened, "and did not open again");

    alice.command(Command::Join(HALL));
    until(&alice, "alice is back", |s| s.joined).await;
    alice.command(Command::SetMuted(false));
    stays_silent(&audio).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn speaking_while_muted_reminds_unless_turned_off() {
    const AUDIBLE: fn(f32) -> bool = |level| level > 0.005;
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(440.0));
    let alice = server.client("alice", &audio).await;
    let reminds = |mute_reminder| {
        Command::SetVoice(VoiceSettings {
            // Everything counts as speech.
            talk: Talk::Voice(0.0),
            mute_reminder,
            ..TONE
        })
    };
    alice.command(reminds(false));
    alice.command(Command::SetMuted(true));
    alice.command(Command::Join(HALL));
    until(&alice, "the microphone", |s| s.audio.aec.is_some()).await;
    sleep(Duration::from_secs(2)).await;
    assert_eq!(alice.subscribe().borrow().unheard, None);

    alice.command(Command::SetMuted(false));
    alice.command(reminds(true));
    until_level(&audio, "turning it on plays it", AUDIBLE).await;
    until_level(&audio, "and then", SILENT).await;
    sleep(Duration::from_secs(2)).await;
    assert_eq!(alice.subscribe().borrow().unheard, None, "others hear her");
    alice.command(Command::SetMuted(true));
    until(&alice, "a reminder", |s| s.unheard.is_some()).await;
    until_level(&audio, "its sound", AUDIBLE).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn effects_play_to_everyone_in_the_room_who_wants_them() {
    const AUDIBLE: fn(f32) -> bool = |level| level > 0.02;
    let server = TestServer::start();
    let audio = [(); 3].map(|()| Arc::new(FakeBackend::new(0.0)));
    let alice = server.client("alice", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    let eve = server.client("eve", &audio[2]).await;
    for client in [&alice, &bob] {
        client.command(Command::Join(HALL));
    }
    until(&alice, "both are in", |s| members(s).count() == 2).await;
    until(&bob, "both are in", |s| members(s).count() == 2).await;

    alice.command(Command::PlayEffect(Effect::Correct));
    tokio::join!(
        until_level(&audio[0], "alice hears herself", AUDIBLE),
        until_level(&audio[1], "bob hears alice", AUDIBLE),
    );
    let sender = alice.subscribe().borrow().me.unwrap();
    let shown = until(&bob, "the effect shows", |s| s.effect.is_some()).await;
    let played = shown.effect.unwrap().value;
    assert_eq!((played.sender, played.effect), (sender, Effect::Correct));
    assert_eq!(eve.subscribe().borrow().effect, None, "not in the room");
    until_level(&audio[1], "it ends", SILENT).await;

    // An emoji shows without a sound.
    alice.command(Command::SendEmoji(Emoji::Joy));
    let shown = until(&bob, "the emoji shows", |s| !s.emojis.is_empty()).await;
    let emoji = shown.emojis[0].value;
    assert_eq!((emoji.from, emoji.emoji), (sender, Emoji::Joy));
    assert!(
        eve.subscribe().borrow().emojis.is_empty(),
        "not in the room"
    );
    stays_silent(&audio[1]).await;

    // Whoever does not want to hear someone does not hear their effects either.
    let user = shown.rooms[0].members.iter().find(|m| m.sender == sender);
    let user = user.unwrap().account.user;
    bob.command(Command::SetVolume { user, volume: 0.0 });
    alice.command(Command::PlayEffect(Effect::Wrong));
    until_level(&audio[0], "alice hears herself", AUDIBLE).await;
    stays_silent(&audio[1]).await;

    // Leaving ends what still plays.
    alice.command(Command::PlayEffect(Effect::Gong));
    until_level(&audio[0], "the gong", AUDIBLE).await;
    alice.command(Command::Leave);
    until(&alice, "the devices closed", |s| s.audio.aec.is_none()).await;
    sleep(Duration::from_millis(300)).await;
    let last = audio[0].played();
    sleep(Duration::from_millis(200)).await;
    assert_eq!(audio[0].played(), last);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_thrown_hits_with_a_sound_as_loud_as_effects() {
    const AUDIBLE: fn(f32) -> bool = |level| level > 0.02;
    let server = TestServer::start();
    let audio = [(); 2].map(|()| Arc::new(FakeBackend::new(0.0)));
    let alice = server.client("alice", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    for client in [&alice, &bob] {
        client.command(Command::Join(HALL));
    }
    let both = |s: &Snapshot| s.throws && members(s).count() == 2;
    let a = until(&alice, "both are in", both).await.me.unwrap();
    let b = until(&bob, "both are in", both).await.me.unwrap();
    let last = |s: &Snapshot| s.emojis.last().map(|event| event.value);

    let emoji = Emoji::Bomb;
    alice.command(Command::Throw { to: b, emoji });
    for (client, audio) in [(&alice, &audio[0]), (&bob, &audio[1])] {
        let sent = last(&until(client, "a bomb", |s| last(s).is_some()).await).unwrap();
        assert_eq!((sent.from, sent.to, sent.emoji), (a, Some(b), emoji));
        until_level(audio, "it explodes", AUDIBLE).await;
    }
    until_level(&audio[1], "it ends", SILENT).await;

    // The volume of the effects is theirs too.
    let mut quiet = TONE;
    quiet.sounds.effects = 0.0;
    bob.command(Command::SetVoice(quiet));
    alice.command(Command::Throw { to: b, emoji });
    until_level(&audio[0], "alice hears it", AUDIBLE).await;
    stays_silent(&audio[1]).await;

    // Applause that is answered.
    let emoji = Emoji::Clap;
    alice.command(Command::Throw { to: b, emoji });
    until(&bob, "applause", |s| {
        last(s).is_some_and(|sent| sent.emoji == emoji && !sent.high_five)
    })
    .await;
    bob.command(Command::Throw { to: a, emoji });
    for client in [&alice, &bob] {
        until(client, "a high five", |s| {
            last(s).is_some_and(|sent| sent.from == b && sent.high_five)
        })
        .await;
    }
}

/// Watches for longer than a sound takes to start.
async fn stays_silent(audio: &FakeBackend) {
    for _ in 0..25 {
        sleep(Duration::from_millis(20)).await;
        assert!(SILENT(level(audio)), "level {}", level(audio));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn fast_choices_end_with_the_last_one() {
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let alice = server.client("alice", &audio).await;
    alice.command(Command::Join(HALL));
    until(&alice, "the system was tried", |s| {
        s.audio.system_aec == Some(false)
    })
    .await;
    let opened = audio.opened().len();
    for _ in 0..50 {
        for aec in [AecMode::Off, AecMode::Software, AecMode::System] {
            alice.command(Command::SetVoice(VoiceSettings { aec, ..TONE }));
        }
        // What is known of the devices does not change with the choice.
        assert_eq!(
            alice.subscribe().borrow().audio.system_aec,
            Some(false),
            "no wrong explanation in between"
        );
    }
    for muted in [true, false, true] {
        alice.command(Command::SetMuted(muted));
        assert_eq!(alice.subscribe().borrow().muted, muted, "shows at once");
    }
    alice.command(Command::SetVoice(VoiceSettings {
        aec: AecMode::Off,
        ..TONE
    }));
    until(&alice, "echo cancellation is off", |s| {
        s.audio.aec.is_none() && s.audio.input.is_some()
    })
    .await;
    sleep(Duration::from_millis(200)).await;
    assert!(!audio.opened().last().unwrap().system_aec);
    let times = audio.opened().len() - opened;
    assert!(times < 150, "the devices opened {times} times");
}

fn play(source: Source) -> Command {
    Command::Play {
        source,
        title: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn everyone_hears_that_playing_begins_changes_and_ends() {
    const HEARD: fn(f32) -> bool = |level| level > 0.03;
    const SILENT: fn(f32) -> bool = |level| level < 0.002;
    let server = TestServer::start();
    let audio = [(); 2].map(|()| Arc::new(FakeBackend::new(0.0)));
    let owner = server.client("owner", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    for client in [&owner, &bob] {
        client.command(Command::Join(HALL));
        client.command(Command::SetMuted(true));
        until(client, "music is known", |s| s.joined && s.music).await;
    }
    until(&bob, "both are there", |s| members(s).count() == 2).await;
    // What is there on arrival makes no sound.
    sleep(Duration::from_millis(1_200)).await;
    let everywhere = async |what: &str, level: fn(f32) -> bool| {
        tokio::join!(
            until_level(&audio[0], what, level),
            until_level(&audio[1], what, level)
        );
    };
    everywhere("nothing yet", SILENT).await;

    // This program is silent, so only the sounds are heard.
    bob.command(play(Source::Program(2)));
    everywhere("the beginning", HEARD).await;
    everywhere("the beginning is over", SILENT).await;
    bob.command(play(Source::Output("cable".to_owned())));
    bob.command(play(Source::Program(2)));
    everywhere("the change", HEARD).await;
    everywhere("the change is over", SILENT).await;
    let player = bob.subscribe().borrow().me.unwrap();
    owner.command(Command::StopPlaying(player));
    everywhere("the end", HEARD).await;
    everywhere("the end is over", SILENT).await;

    // Who plays may also just leave.
    bob.command(play(Source::Program(2)));
    everywhere("another beginning", HEARD).await;
    everywhere("that is over too", SILENT).await;
    owner.command(Command::SetVoice(VoiceSettings {
        sounds: callio_client::Sounds {
            members: false,
            ..TONE.sounds
        },
        ..TONE
    }));
    bob.command(Command::Leave);
    until_level(&audio[0], "the end after bob left", HEARD).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_wish_counts() {
    let server = TestServer::start();
    let audio = [(); 2].map(|()| Arc::new(FakeBackend::new(0.0)));
    let owner = server.client("owner", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    owner.command(Command::CreateRoom(RoomSettings {
        name: "den".to_owned(),
        capacity: 2,
        private: false,
    }));
    let den = until(&bob, "the den", |s| find(s, "den").is_some()).await;
    let den = find(&den, "den").unwrap().id;
    for client in [&owner, &bob] {
        client.command(Command::Join(HALL));
        client.command(Command::SetMuted(true));
        until(client, "music is known", |s| s.joined && s.music).await;
    }
    let titled = |number, title: &str| Command::Play {
        source: Source::Program(number),
        title: Some(title.to_owned()),
    };
    let shows = |title: &'static str| move |s: &Snapshot| s.title.as_deref() == Some(title);

    // What is stopped and played again at once goes on, the same or something else.
    bob.command(titled(1, "one"));
    let me = until(&bob, "bob plays", shows("one")).await.me.unwrap();
    for title in ["one", "again", "again"] {
        bob.command(Command::StopPlaying(me));
        bob.command(titled(1, title));
        sleep(Duration::from_millis(500)).await;
        until(&owner, "it goes on", shows(title)).await;
        until_level(&audio[0], "music", LOUD).await;
    }

    // Something chosen for a room that is full takes the place of nothing here.
    let mut others = Vec::new();
    for name in ["carol", "dave"] {
        let other = server.client(name, &Arc::new(FakeBackend::new(0.0))).await;
        other.command(Command::Join(den));
        until(&other, "in the den", |s| s.joined).await;
        others.push(other);
    }
    bob.command(Command::Join(den));
    bob.command(titled(2, "other"));
    let full = Problem::Refused(ErrorCode::RoomFull);
    until(&bob, "full", |s| {
        s.problem.as_ref().is_some_and(|p| p.value == full)
    })
    .await;
    sleep(Duration::from_millis(500)).await;
    let title = owner.subscribe().borrow().title.clone();
    assert_ne!(title.as_deref(), Some("other"), "it was for the den");
    bob.command(titled(1, "last"));
    until(&owner, "it can begin again", shows("last")).await;
    until_level(&audio[0], "music", LOUD).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_plays_does_not_follow_into_another_room() {
    let mut server = TestServer::start();
    let audio = [(); 2].map(|()| Arc::new(FakeBackend::new(0.0)));
    let owner = server.client("owner", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    owner.command(Command::CreateRoom(RoomSettings {
        name: "den".to_owned(),
        capacity: 5,
        private: false,
    }));
    let den = until(&bob, "the den", |s| find(s, "den").is_some()).await;
    let den = find(&den, "den").unwrap().id;
    owner.command(Command::Join(den));
    bob.command(Command::Join(HALL));
    until(&bob, "music is known", |s| s.joined && s.music).await;
    bob.command(play(Source::Program(1)));
    until(&bob, "bob plays", |s| {
        s.player.is_some() && s.player == s.me
    })
    .await;

    // The server is gone when bob goes to the other room, but he does not know yet.
    server.crash();
    bob.command(Command::Join(den));
    {
        let bob = bob.subscribe();
        let bob = bob.borrow();
        assert_eq!(bob.room, Some(den), "it shows at once");
        assert_eq!(bob.connection, ConnectionState::Online);
    }
    until(&bob, "lost", |s| s.connection != ConnectionState::Online).await;
    server.resume();
    until(&bob, "in the den", |s| s.joined && s.room == Some(den)).await;
    sleep(Duration::from_secs(1)).await;
    assert_eq!(bob.subscribe().borrow().player, None);
    // It can still be asked for.
    bob.command(play(Source::Program(1)));
    until(&bob, "bob plays there", |s| {
        s.player.is_some() && s.player == s.me
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_plays_and_the_others_set_how_loud_they_hear_it() {
    let mut server = TestServer::start();
    let audio = [(); 3].map(|()| Arc::new(FakeBackend::new(0.0)));
    let mut clients = Vec::new();
    for (name, audio) in ["owner", "bob", "carol"].into_iter().zip(&audio) {
        let client = server.client(name, audio).await;
        client.command(Command::Join(HALL));
        client.command(Command::SetMuted(true));
        until(&client, "music is known", |s| s.joined && s.music).await;
        clients.push(client);
    }
    let [owner, bob, carol] = clients.try_into().ok().unwrap();
    until(&bob, "everyone is there", |s| members(s).count() == 3).await;

    carol.command(Command::SetWatching(true));
    bob.command(play(Source::Program(1)));
    let me = until(&bob, "bob plays", |s| {
        s.player.is_some() && s.player == s.me
    })
    .await;
    let player = me.me;
    for (client, audio) in [(&owner, &audio[0]), (&carol, &audio[2])] {
        until(client, "the others know", |s| s.player == player).await;
        until_level(audio, "music", LOUD).await;
    }
    let mut bands = carol.bands();
    let seen = bands.wait_for(|bands| bands.iter().any(|band| *band > 0.5));
    timeout(WAIT, seen).await.expect("no spectrum").unwrap();
    assert!(!LOUD(level(&audio[1])), "bob hears it from the program");
    let speaking = carol.subscribe().borrow().speaking.clone();
    assert!(speaking.is_empty(), "music is not speech");

    carol.command(play(Source::Everything));
    let refused = Problem::Refused(ErrorCode::AlreadyPlaying);
    until(&carol, "one at a time", |s| {
        s.problem.as_ref().is_some_and(|p| p.value == refused)
    })
    .await;

    // Only for carol.
    let silent = VoiceSettings {
        music_volume: 0.0,
        ..TONE
    };
    carol.command(Command::SetVoice(silent));
    until_level(&audio[2], "carol turned it off", |level| !LOUD(level)).await;
    until_level(&audio[0], "the owner did not", LOUD).await;
    carol.command(Command::SetVoice(TONE));
    until_level(&audio[2], "carol turned it on", LOUD).await;

    // Bob changes what he plays without a stop.
    bob.command(Command::Play {
        source: Source::Program(2),
        title: Some("browser".to_owned()),
    });
    let title = |s: &Snapshot| s.title.as_deref() == Some("browser");
    let changed = until(&owner, "what plays now", title).await;
    assert_eq!(changed.player, player, "bob still plays");
    until_level(&audio[0], "nothing is heard of it", |level| level < 0.005).await;
    bob.command(play(Source::Program(1)));
    until_level(&audio[0], "the first one again", LOUD).await;

    // It goes on when the connection is back.
    server.crash();
    until(&bob, "lost", |s| s.connection != ConnectionState::Online).await;
    assert_eq!(bob.subscribe().borrow().player, None);
    server.resume();
    let back = until(&bob, "plays again", |s| {
        s.player.is_some() && s.player == s.me
    })
    .await;
    until(&owner, "hears it again", |s| s.player == back.me).await;
    until_level(&audio[0], "music again", LOUD).await;

    owner.command(Command::StopPlaying(back.me.unwrap()));
    for client in [&owner, &bob, &carol] {
        until(client, "a manager stopped it", |s| s.player.is_none()).await;
    }
    until_level(&audio[0], "it is over", |level| !LOUD(level)).await;

    // The end of the program ends it too.
    bob.command(play(Source::Program(1)));
    until(&owner, "plays once more", |s| s.player.is_some()).await;
    until_level(&audio[0], "music once more", LOUD).await;
    audio[1].end_programs();
    until(&owner, "the program ended", |s| s.player.is_none()).await;
    let no_source = |s: &Snapshot| {
        let problem = s.problem.as_ref();
        problem.map_or(0, |p| {
            assert_eq!(p.value, Problem::NoSource);
            p.number
        })
    };
    let told = no_source(&bob.subscribe().borrow());
    assert!(told > 0, "the user learns why it stopped");
    bob.command(play(Source::Program(1)));
    until(&bob, "nothing to play", |s| no_source(s) > told).await;
    until(&owner, "stays free", |s| s.player.is_none()).await;
}

/// Devices whose microphone hears only what the test gives it.
struct Fed {
    devices: FakeBackend,
    microphone: Mutex<Option<Producer<f32>>>,
}

impl Fed {
    fn new() -> Self {
        Self {
            devices: FakeBackend::new(0.0),
            microphone: Mutex::default(),
        }
    }

    fn hear(&self, samples: impl IntoIterator<Item = f32>) {
        let mut microphone = self.microphone.lock().unwrap();
        let microphone = microphone.as_mut().expect("the microphone runs");
        for sample in samples {
            microphone.push(sample).expect("the client keeps up");
        }
    }

    /// Hears silence for `time`, as fast as it passes.
    async fn silence(&self, time: Duration) {
        for _ in 0..time.as_millis() / 20 {
            self.hear([0.0; 960]);
            sleep(Duration::from_millis(20)).await;
        }
    }
}

impl AudioBackend for Fed {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        self.devices.devices()
    }

    fn open(&self, request: &OpenRequest) -> AudioSession {
        let mut session = self.devices.open(request);
        if session.capture.is_some() {
            let (microphone, samples) = RingBuffer::new(96_000);
            *self.microphone.lock().unwrap() = Some(microphone);
            session.capture = Some(Ok(Capture {
                samples,
                channels: 1,
                system_aec: false,
                buffer: 480,
            }));
        }
        session
    }
}

fn tone(samples: usize) -> impl Iterator<Item = f32> {
    let step = std::f32::consts::TAU * 440.0 / 48_000.0;
    (0..samples).map(move |i| 0.4 * (i as f32 * step).sin())
}

/// How loud [`tone`] was in the last second, at most. Another sound does not count, such as
/// the rumble of 90 Hz with which the filters answer the end of a tone.
fn tone_in(audio: &FakeBackend) -> f32 {
    let step = std::f32::consts::TAU * 440.0 / 48_000.0;
    let played = audio.played();
    let loudness = played.as_chunks::<1_920>().0.iter().map(|frame| {
        let left = frame.iter().step_by(2).enumerate();
        let (sine, cosine) = left.fold((0.0, 0.0), |(sine, cosine), (i, sample)| {
            let angle = i as f32 * step;
            (sine + sample * angle.sin(), cosine + sample * angle.cos())
        });
        f32::hypot(sine, cosine) / 480.0
    });
    loudness.fold(0.0, f32::max)
}

#[tokio::test(flavor = "multi_thread")]
async fn half_a_frame_does_not_pass_a_change() {
    what_waits_does_not_pass_a_change(480).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn more_than_a_frame_does_not_pass_a_change() {
    what_waits_does_not_pass_a_change(1_440).await;
}

/// More than the client processes at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_backlog_does_not_pass_a_change() {
    what_waits_does_not_pass_a_change(15_360).await;
}

/// The microphone hears `waiting` samples right before something changes. They must not
/// come out after it.
async fn what_waits_does_not_pass_a_change(waiting: usize) {
    const PUSH: VoiceSettings = VoiceSettings {
        talk: Talk::Push,
        ..TONE
    };
    /// A voice that never counts as one.
    const QUIET: VoiceSettings = VoiceSettings {
        talk: Talk::Voice(2.0),
        ..TONE
    };
    let server = TestServer::start();
    let audio = [(); 2].map(|()| Arc::new(FakeBackend::new(0.0)));
    let owner = server.client("owner", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    owner.command(Command::CreateRoom(RoomSettings {
        name: "den".to_owned(),
        capacity: 5,
        private: false,
    }));
    let den = until(&bob, "the den", |s| find(s, "den").is_some()).await;
    let den = find(&den, "den").unwrap().id;
    bob.command(Command::Join(den));
    until(&bob, "in the den", |s| s.joined).await;
    let token = server.register("alice", "").await.unwrap();

    let into_the_den = [Command::Join(den)];
    let cases = [
        ("another room", HALL, TONE, into_the_den.to_vec()),
        ("unmuting", den, TONE, vec![Command::SetMuted(false)]),
        ("the key", den, PUSH, vec![Command::SetPushed(true)]),
        ("from the key", den, PUSH, vec![Command::SetVoice(TONE)]),
        (
            "from a threshold",
            den,
            QUIET,
            vec![Command::SetVoice(TONE)],
        ),
        (
            "a new way to work",
            den,
            PUSH,
            vec![Command::SetVoice(VoiceSettings {
                limiter: false,
                ..TONE
            })],
        ),
    ];
    for (what, room, settings, changes) in &cases {
        let microphone = Arc::new(Fed::new());
        let alice = server.start_with(token, *settings, microphone.clone());
        alice.command(Command::SetMuted(*what == "unmuting"));
        alice.command(Command::Join(*room));
        until(&alice, "alice is in", |s| s.joined && s.audio.aec.is_some()).await;
        microphone.silence(Duration::from_millis(400)).await;
        microphone.hear(tone(waiting));
        // The backlog meets the change. The rest waits for its frame to fill up.
        if waiting < 15_360 {
            sleep(Duration::from_millis(300)).await;
        }
        for change in changes {
            alice.command(change.clone());
        }
        if *room == HALL {
            until(&alice, "in the den", |s| s.joined).await;
        }
        let mut peak = 0.0_f32;
        for _ in 0..8 {
            microphone.silence(Duration::from_millis(100)).await;
            peak = peak.max(tone_in(&audio[1]));
        }
        assert!(peak < 0.003, "{what} with {waiting} samples: {peak}");

        // And what comes after it is heard.
        microphone.hear(tone(9_600));
        until_level(&audio[1], what, LOUD).await;
        alice.shutdown();
        until(&bob, "alice left", |s| members(s).count() == 1).await;
        // The next case starts without a trace of this one.
        let deadline = Instant::now() + WAIT;
        while tone_in(&audio[1]) >= 0.001 {
            assert!(Instant::now() < deadline, "{what}: it does not end");
            sleep(Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_chosen_on_the_way_into_another_room_plays_there() {
    let server = TestServer::start();
    let audio = [(); 2].map(|()| Arc::new(FakeBackend::new(0.0)));
    let owner = server.client("owner", &audio[0]).await;
    let bob = server.client("bob", &audio[1]).await;
    owner.command(Command::CreateRoom(RoomSettings {
        name: "den".to_owned(),
        capacity: 5,
        private: false,
    }));
    let den = until(&bob, "the den", |s| find(s, "den").is_some()).await;
    let den = find(&den, "den").unwrap().id;
    let titled = |title: &str| Command::Play {
        source: Source::Program(1),
        title: Some(title.to_owned()),
    };
    let plays = |title: &'static str| {
        move |s: &Snapshot| s.player.is_some() && s.player == s.me && s.title == Some(title.into())
    };
    bob.command(Command::Join(HALL));
    until(&bob, "music is known", |s| s.joined && s.music).await;
    bob.command(titled("first"));
    until(&bob, "bob plays", plays("first")).await;

    let ways = [
        (den, vec![Command::Join(den)]),
        (HALL, vec![Command::Join(HALL)]),
        // Out and back into the same room.
        (HALL, vec![Command::Leave, Command::Join(HALL)]),
        (den, vec![Command::Leave, Command::Join(den)]),
    ];
    for (title, (room, way)) in ["one", "two", "three", "four"].into_iter().zip(ways) {
        owner.command(Command::Join(room));
        until(&owner, "the owner is there", |s| s.joined).await;
        for command in way {
            let leaves = command == Command::Leave;
            bob.command(command);
            if leaves {
                until(&bob, "bob left", |s| s.room.is_none()).await;
            }
        }
        bob.command(titled(title));
        until(&bob, title, plays(title)).await;
        until(&owner, title, |s| s.title.as_deref() == Some(title)).await;
        // It is not taken back.
        sleep(Duration::from_millis(400)).await;
        assert!(plays(title)(&bob.subscribe().borrow()), "{title}");
        until_level(&audio[0], title, LOUD).await;
    }

    // What nobody chose again stays behind.
    bob.command(Command::Join(HALL));
    until(&bob, "in the hall", |s| s.joined).await;
    sleep(Duration::from_millis(400)).await;
    assert_eq!(bob.subscribe().borrow().player, None);
}

/// Devices that take a while to listen to a program.
struct Slow(Arc<FakeBackend>);

impl Slow {
    const TIME: Duration = Duration::from_millis(400);
}

impl AudioBackend for Slow {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        self.0.devices()
    }

    fn open(&self, request: &OpenRequest) -> AudioSession {
        self.0.open(request)
    }

    fn listen(&self, source: Source) -> Result<Tap, AudioError> {
        std::thread::sleep(Self::TIME);
        self.0.listen(source)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_call_plays_nothing_to_the_others_until_it_goes_on() {
    let server = TestServer::start();
    let audio = [(); 2].map(|()| Arc::new(FakeBackend::new(0.0)));
    let owner = server.client("owner", &audio[0]).await;
    let token = server.register("bob", "").await.unwrap();
    let bob = server.start_with(token, TONE, Arc::new(Slow(Arc::clone(&audio[1]))));
    for client in [&owner, &bob] {
        client.command(Command::Join(HALL));
        client.command(Command::SetMuted(true));
        until(client, "music is known", |s| s.joined && s.music).await;
    }
    let plays = |s: &Snapshot| s.player.is_some() && s.player == s.me;
    bob.command(play(Source::Program(1)));
    until(&bob, "bob plays", plays).await;
    until_level(&audio[0], "music", LOUD).await;

    // What plays already.
    bob.command(Command::SetHeld(true));
    until_level(&audio[0], "silence while held", SILENT).await;
    for _ in 0..50 {
        sleep(Duration::from_millis(20)).await;
        assert!(SILENT(level(&audio[0])), "level {}", level(&audio[0]));
    }
    assert!(plays(&bob.subscribe().borrow()), "bob keeps his turn");
    assert!(owner.subscribe().borrow().player.is_some());
    bob.command(Command::SetHeld(false));
    until_level(&audio[0], "music again", LOUD).await;

    // What is on its way when the call is held, and what is chosen then.
    bob.command(play(Source::Output("cable".to_owned())));
    sleep(Slow::TIME / 4).await;
    bob.command(Command::SetHeld(true));
    until_level(&audio[0], "silence again", SILENT).await;
    bob.command(play(Source::Program(1)));
    // The sound that tells of the change.
    until_level(&audio[0], "a cue", LOUD).await;
    until_level(&audio[0], "it is over", SILENT).await;
    for _ in 0..50 {
        sleep(Duration::from_millis(20)).await;
        assert!(SILENT(level(&audio[0])), "level {}", level(&audio[0]));
    }
    // Too fast for what the first change started.
    for held in [false, true, false] {
        bob.command(Command::SetHeld(held));
    }
    until_level(&audio[0], "the last choice", LOUD).await;

    // Nothing is left of a program that ended meanwhile.
    bob.command(Command::SetHeld(true));
    until_level(&audio[0], "silence once more", SILENT).await;
    audio[1].end_programs();
    bob.command(Command::SetHeld(false));
    until(&bob, "nothing to play", |s| {
        let problem = s.problem.as_ref().map(|p| p.value);
        problem == Some(Problem::NoSource) && s.player.is_none()
    })
    .await;
}

/// Lets one client in like a server from before versions were told.
async fn serve_like_an_old_version(endpoint: Endpoint) {
    let (_connection, mut to, _from) = welcome_like_an_old_version(&endpoint).await;
    // It says something now and then, as every server does.
    while to.send(&ServerMessage::Rooms(Vec::new())).await.is_ok() {
        sleep(Duration::from_secs(1)).await;
    }
}

async fn welcome_like_an_old_version(
    endpoint: &Endpoint,
) -> (Connection, ControlSender, ControlReceiver) {
    let connection = endpoint.accept().await.unwrap().await.unwrap();
    let (send, recv) = connection.accept_bi().await.unwrap();
    let (mut to, mut from) = (ControlSender::new(send), ControlReceiver::new(recv));
    let hello = from.recv().await.unwrap();
    assert!(matches!(hello, Some(ClientMessage::Hello { .. })));
    let info = ServerInfo {
        version: PROTOCOL_VERSION,
        name: "old".to_owned(),
        claimed: true,
        open: true,
    };
    to.send(&ServerMessage::Greeting(info)).await.unwrap();
    let auth = from.recv().await.unwrap();
    assert!(matches!(auth, Some(ClientMessage::Auth(_))));
    let welcome = ServerMessage::Welcome {
        sender: 1,
        account: Account::default(),
        token: None,
    };
    to.send(&welcome).await.unwrap();
    (connection, to, from)
}

/// It closes the connection whether it could remove the token or not.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_server_that_keeps_the_token_is_found_out() {
    let mut server = TestServer::start();
    server.crash();
    let endpoint = server_endpoint(server.addr, &server.identity).unwrap();
    let old = tokio::spawn(async move {
        loop {
            let (connection, _to, mut from) = welcome_like_an_old_version(&endpoint).await;
            while !matches!(
                from.recv().await,
                Ok(Some(ClientMessage::SignOut) | None) | Err(_)
            ) {}
            connection.close(0_u32.into(), b"");
        }
    });
    let audio = Arc::new(FakeBackend::new(0.0));
    let alice = server.start_client(Token([7; 32]), &audio);
    until(&alice, "online", |s| s.account.is_some()).await;
    assert_eq!(alice.sign_out().await, SignOut::Unconfirmed);
    old.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_reaches_a_server_that_comes_back() {
    let mut server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let token = server.register("alice", &server.setup_code).await.unwrap();
    let alice = server.start_client(token, &audio);
    until(&alice, "online", |s| s.account.is_some()).await;
    server.crash();
    until(&alice, "lost", |s| s.connection != ConnectionState::Online).await;
    let signing_out = tokio::spawn(alice.sign_out());
    sleep(Duration::from_millis(500)).await;
    server.resume();
    assert_eq!(signing_out.await.unwrap(), SignOut::Revoked);
    let again = sign_in(server.address(), Auth::Token(token)).unwrap();
    let signed_out = Err(SignInError::Refused(ErrorCode::SignedOut));
    assert_eq!(again.await.unwrap(), signed_out);
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_does_not_wait_forever_for_the_server() {
    let mut server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let alice = server.client("alice", &audio).await;
    until(&alice, "online", |s| s.account.is_some()).await;
    server.crash();
    let outcome = timeout(2 * WAIT, alice.sign_out()).await;
    assert_eq!(outcome, Ok(SignOut::Unconfirmed));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_version_of_the_last_server_program_is_forgotten() {
    let mut server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let owner = server.client("owner", &audio).await;
    until(&owner, "the version", |s| s.server_version.is_some()).await;
    server.crash();
    until(&owner, "lost", |s| s.connection != ConnectionState::Online).await;
    let endpoint = server_endpoint(server.addr, &server.identity).unwrap();
    let old = tokio::spawn(serve_like_an_old_version(endpoint));
    let back = until(&owner, "back", |s| s.connection == ConnectionState::Online).await;
    assert_eq!(back.server_version, None);
    owner.shutdown();
    old.abort();
}

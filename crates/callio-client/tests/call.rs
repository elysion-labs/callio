//! Whole clients with fake devices against a real server.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use callio_audio_device::{
    AudioSelection, DeviceList,
    fake::{FakeBackend, device},
};
use callio_client::{
    Client, ClientConfig, Command, ConnectionState, ErrorCode, Failure, Snapshot, VoiceSettings,
};
use callio_server::Server;
use callio_transport::ServerIdentity;
use tokio::{
    runtime::Runtime,
    time::{Instant, sleep, timeout},
};

const WAIT: Duration = Duration::from_secs(10);

/// A server that can vanish at once, like a crashed process.
struct TestServer {
    identity: ServerIdentity,
    addr: SocketAddr,
    runtime: Option<Runtime>,
}

impl TestServer {
    fn start() -> Self {
        let mut server = Self {
            identity: ServerIdentity::generate().unwrap(),
            addr: "127.0.0.1:0".parse().unwrap(),
            runtime: None,
        };
        server.resume();
        server
    }

    fn resume(&mut self) {
        let runtime = Runtime::new().unwrap();
        let entered = runtime.enter();
        let server = Server::bind(self.addr, &self.identity).unwrap();
        self.addr = server.local_addr().unwrap();
        runtime.spawn(server.run());
        drop(entered);
        self.runtime = Some(runtime);
    }

    fn crash(&mut self) {
        self.runtime.take().unwrap().shutdown_background();
    }

    fn client(&self, name: &str, audio: &Arc<FakeBackend>) -> Client {
        let config = ClientConfig {
            server: self.addr.to_string(),
            fingerprint: self.identity.fingerprint(),
            name: name.to_owned(),
            audio: AudioSelection::default(),
            voice: VoiceSettings {
                voice_threshold: None,
                ..VoiceSettings::default()
            },
        };
        Client::start(config, audio.clone()).unwrap()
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

const LOUD: fn(f32) -> bool = |level| level > 0.02;
const SILENT: fn(f32) -> bool = |level| level < 0.001;

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_hear_each_other_and_mute_works() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio);
    let bob = server.client("bob", &bob_audio);
    until(&bob, "online", |s| s.me.is_some()).await;
    assert!(
        bob_audio.opened().is_empty(),
        "the microphone waits for a room"
    );
    alice.command(Command::Join(1));
    bob.command(Command::Join(1));

    let snapshot = until(&bob, "both links measured", |s| {
        s.members.len() == 2 && s.members.values().all(|m| m.link.is_some())
    })
    .await;
    let alice_id = until(&alice, "online", |s| s.me.is_some())
        .await
        .me
        .unwrap();
    assert_eq!(snapshot.members[&alice_id].name, "alice");
    until_level(&bob_audio, "bob hears alice", LOUD).await;
    until(&bob, "alice speaks", |s| s.members[&alice_id].speaking).await;

    alice.command(Command::SetMuted(true));
    until(&bob, "alice is quiet", |s| !s.members[&alice_id].speaking).await;
    until_level(&bob_audio, "bob hears nothing", SILENT).await;

    alice.shutdown();
    until(&bob, "alice left", |s| s.members.len() == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_returns_within_two_seconds_of_the_server() {
    let mut server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio);
    let bob = server.client("bob", &bob_audio);
    alice.command(Command::Join(7));
    bob.command(Command::Join(7));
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
    assert_eq!(bob.subscribe().borrow().room, Some(7));
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_can_vanish_return_and_change_during_a_call() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio);
    let bob = server.client("bob", &bob_audio);
    alice.command(Command::Join(1));
    bob.command(Command::Join(1));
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
    let alice = server.client("alice", &alice_audio);
    let bob = server.client("bob", &bob_audio);
    alice.command(Command::Join(1));
    bob.command(Command::Join(1));
    until_level(&bob_audio, "bob hears alice", LOUD).await;
    assert_eq!(bob.subscribe().borrow().audio.aec, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn permanent_failures_stop_the_client() {
    let server = TestServer::start();
    let audio = Arc::new(FakeBackend::new(0.0));
    let nameless = server.client(" ", &audio);
    let failed = |failure| move |s: &Snapshot| s.connection == ConnectionState::Failed(failure);
    let refused = Failure::Refused(ErrorCode::InvalidName);
    until(&nameless, "refused", failed(refused)).await;

    let mut impostor = TestServer::start();
    impostor.identity = ServerIdentity::generate().unwrap();
    let deceived = impostor.client("bob", &audio);
    let mismatch = Failure::FingerprintMismatch;
    until(&deceived, "mismatch", failed(mismatch)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_call_releases_the_devices_and_comes_back() {
    let server = TestServer::start();
    let (alice_audio, bob_audio) = (
        Arc::new(FakeBackend::new(440.0)),
        Arc::new(FakeBackend::new(0.0)),
    );
    let alice = server.client("alice", &alice_audio);
    let bob = server.client("bob", &bob_audio);
    alice.command(Command::Join(1));
    bob.command(Command::Join(1));
    until_level(&bob_audio, "bob hears alice", LOUD).await;

    alice.command(Command::SetHeld(true));
    let held = until(&alice, "held", |s| s.held && s.audio.aec.is_none()).await;
    assert_eq!(held.room, Some(1));
    until_level(&bob_audio, "silence while held", SILENT).await;
    let opened = alice_audio.opened().len();
    sleep(Duration::from_millis(1_500)).await;
    assert_eq!(alice_audio.opened().len(), opened, "devices stay released");

    alice.command(Command::SetHeld(false));
    until_level(&bob_audio, "bob hears alice again", LOUD).await;
}

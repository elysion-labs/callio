//! The user's flows, on the real engine with fake devices and a real server.

use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::Duration,
};

use callio_audio_device::{
    AudioSelection, DeviceList,
    fake::{FakeBackend, device},
};
use callio_client::{Client, ClientConfig, Command, VoiceSettings};
use callio_server::Server;
use callio_transport::ServerIdentity;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage};
use tokio::runtime::Runtime;

const WAIT: Duration = Duration::from_secs(10);

fn devices() -> &'static Arc<FakeBackend> {
    static DEVICES: OnceLock<Arc<FakeBackend>> = OnceLock::new();
    DEVICES.get_or_init(|| {
        let backend = FakeBackend::new(440.0);
        backend.set_devices(DeviceList {
            inputs: vec![device("mic")],
            outputs: vec![device("speaker"), device("headset")],
            default_input: Some("mic".to_owned()),
            default_output: Some("speaker".to_owned()),
        });
        Arc::new(backend)
    })
}

#[component]
fn TestApp() -> impl IntoElement {
    nsh_app_callio::app_with(devices().clone())
}

struct TestServer {
    identity: ServerIdentity,
    addr: SocketAddr,
    runtime: Runtime,
}

impl TestServer {
    fn start() -> Self {
        let runtime = Runtime::new().unwrap();
        let identity = ServerIdentity::generate().unwrap();
        let entered = runtime.enter();
        let server = Server::bind("127.0.0.1:0".parse().unwrap(), &identity).unwrap();
        let addr = server.local_addr().unwrap();
        runtime.spawn(server.run());
        drop(entered);
        Self {
            identity,
            addr,
            runtime,
        }
    }

    fn friend(&self, name: &str, room: u32) -> Client {
        let config = ClientConfig {
            server: self.addr.to_string(),
            fingerprint: self.identity.fingerprint(),
            name: name.to_owned(),
            audio: AudioSelection::default(),
            voice: VoiceSettings::default(),
        };
        let client = Client::start(config, Arc::new(FakeBackend::new(0.0))).unwrap();
        client.command(Command::Join(room));
        client
    }

    /// The app with everything filled in for this server.
    fn app(&self, room: u32, fingerprint: &str) -> Headless {
        let entries = [
            ("server", self.addr.to_string()),
            ("fingerprint", fingerprint.to_owned()),
            ("name", "小明".to_owned()),
            ("room", room.to_string()),
        ];
        start(entries.map(|(key, value)| (key.to_owned(), value)).to_vec())
    }
}

fn start(storage: Vec<(String, String)>) -> Headless {
    let mut app = Headless::start(EngineConfig {
        storage: Some(MemoryStorage::new(storage)),
        ..EngineConfig::new(Root::of::<TestApp>())
    })
    .unwrap();
    app.wait_for("加入语音房间").unwrap();
    app
}

#[test]
fn joins_mutes_picks_a_device_and_leaves() {
    let server = TestServer::start();
    let friend = server.friend("小红", 7);
    let mut app = server.app(7, &server.identity.fingerprint().to_string());

    app.press("role:button[加入]").unwrap();
    app.wait_for_within("text:房间 7", WAIT).unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();
    app.wait_for_within("text:小明", WAIT).unwrap();
    app.wait_for_within("text:/^\\d+ ms$/", WAIT).unwrap();
    app.wait_for_within("text:回声消除：软件", WAIT).unwrap();

    app.press("text:静音").unwrap();
    app.wait_for_within("text:取消静音", WAIT).unwrap();

    app.press("label:扬声器").unwrap();
    app.press("text:headset").unwrap();
    app.wait_until("the headset opens", WAIT, |_| {
        let opened = devices().opened();
        let last = opened
            .last()
            .and_then(|request| request.route.output.clone());
        last.as_deref() == Some("headset")
    })
    .unwrap();

    app.press("text:离开").unwrap();
    app.wait_for_within("加入语音房间", WAIT).unwrap();
    let mut friends = friend.subscribe();
    let left = server.runtime.block_on(async {
        tokio::time::timeout(WAIT, friends.wait_for(|s| s.members.len() == 1))
            .await
            .is_ok()
    });
    assert!(left, "others see that the app left");
}

#[test]
fn a_wrong_fingerprint_ends_the_attempt_and_says_why() {
    let server = TestServer::start();
    let mut app = server.app(1, &"ab".repeat(32));
    app.press("role:button[加入]").unwrap();
    app.wait_for_within("text:/证书与指纹不符/", WAIT).unwrap();
    app.wait_for("加入语音房间").unwrap();
}

#[test]
fn says_what_is_missing_in_the_form() {
    let mut app = start(Vec::new());
    app.press("role:button[加入]").unwrap();
    app.wait_for("请填写服务器地址").unwrap();
    app.type_text("label:服务器地址", "localhost").unwrap();
    app.press("role:button[加入]").unwrap();
    app.wait_for("text:/证书指纹不对/").unwrap();
}

#[test]
fn shows_reconnecting_when_the_server_vanishes() {
    let server = TestServer::start();
    let mut app = server.app(3, &server.identity.fingerprint().to_string());
    app.press("role:button[加入]").unwrap();
    app.wait_for_within("text:小明", WAIT).unwrap();
    server.runtime.shutdown_background();
    app.wait_for_within("text:/正在重连/", WAIT).unwrap();
    app.press("text:离开").unwrap();
    app.wait_for_within("加入语音房间", WAIT).unwrap();
}

//! The user's flows, on the real engine with fake devices and a real server.

use std::{
    collections::HashMap,
    io::Cursor,
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::Duration,
};

use callio_audio_device::{
    AudioSelection, DeviceList,
    fake::{FakeBackend, device},
};
use callio_client::{
    Auth, Client, ClientConfig, Command, Role, RoomSettings, ServerAddress, Snapshot, Talk, Token,
    VoiceSettings, sign_in,
};
use callio_server::{Options, Server, Store};
use callio_transport::{Link, ServerIdentity};
use image::{DynamicImage, ImageFormat, RgbImage};
use nsh_core::{Checked, ImageData, picker::PickedFile, prelude::*};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage};
use tokio::runtime::Runtime;

const WAIT: Duration = Duration::from_secs(10);
const PASSWORD: &str = "correct horse";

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
    setup_code: String,
    runtime: Runtime,
}

impl TestServer {
    fn start() -> Self {
        let runtime = Runtime::new().unwrap();
        let identity = ServerIdentity::generate().unwrap();
        let entered = runtime.enter();
        let options = Options {
            name: "小屋".to_owned(),
            open: true,
        };
        let store = Arc::new(Store::in_memory().unwrap());
        let any = "127.0.0.1:0".parse().unwrap();
        let server = Server::bind(any, &identity, store, options).unwrap();
        let addr = server.local_addr().unwrap();
        let setup_code = server.setup_code().unwrap().to_owned();
        runtime.spawn(server.run());
        drop(entered);
        Self {
            identity,
            addr,
            setup_code,
            runtime,
        }
    }

    fn address(&self) -> ServerAddress {
        ServerAddress {
            host: self.addr.to_string(),
            fingerprint: self.identity.fingerprint(),
        }
    }

    fn link(&self, code: &str) -> String {
        Link {
            server: self.addr.to_string(),
            fingerprint: self.identity.fingerprint(),
            code: code.to_owned(),
        }
        .to_string()
    }

    fn register(&self, name: &str, code: &str) -> Token {
        let auth = Auth::Register {
            name: name.to_owned(),
            password: PASSWORD.to_owned(),
            code: code.to_owned(),
        };
        let answer = sign_in(self.address(), auth).unwrap();
        self.runtime.block_on(answer).unwrap().unwrap().1
    }

    /// Another client. The first name owns the server.
    fn friend(&self, name: &str, code: &str, tone: f32) -> Client {
        let config = ClientConfig {
            server: self.address(),
            token: self.register(name, code),
            audio: AudioSelection::default(),
            voice: VoiceSettings {
                talk: Talk::Always,
                ..VoiceSettings::default()
            },
            volumes: HashMap::new(),
        };
        Client::start(config, Arc::new(FakeBackend::new(tone))).unwrap()
    }

    fn until(&self, client: &Client, what: &str, wanted: impl Fn(&Snapshot) -> bool) {
        let mut snapshots = client.subscribe();
        let seen = self.runtime.block_on(async {
            tokio::time::timeout(WAIT, snapshots.wait_for(|s| wanted(s)))
                .await
                .is_ok()
        });
        assert!(seen, "{what}: {:#?}", client.subscribe().borrow());
    }

    /// The app as it starts when the user signed in before.
    fn app(&self, token: Token) -> Headless {
        let token = token.0.iter().map(|byte| format!("{byte:02x}")).collect();
        let entries = [
            ("server", self.addr.to_string()),
            ("fingerprint", self.identity.fingerprint().to_string()),
            ("server-name", "小屋".to_owned()),
            ("token", token),
        ];
        let entries = entries.map(|(key, value)| (key.to_owned(), value));
        let mut app = start(entries.to_vec());
        app.wait_for_within("text:大厅", WAIT).unwrap();
        app
    }
}

fn picked(bytes: Vec<u8>) -> PickedFile {
    PickedFile::new("picture.png", "image/png", ImageData::new(bytes))
}

fn start(storage: Vec<(String, String)>) -> Headless {
    Headless::start(EngineConfig {
        storage: Some(MemoryStorage::new(storage)),
        ..EngineConfig::new(Root::of::<TestApp>())
    })
    .unwrap()
}

#[test]
fn an_owner_sets_up_the_server_and_makes_a_room() {
    let server = TestServer::start();
    let mut app = start(Vec::new());
    app.wait_for("text:和朋友开口就聊").unwrap();
    app.press("role:button[连接服务器]").unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for("text:/链接不完整/").unwrap();
    let link = server.link(&server.setup_code);
    app.type_text("label:邀请链接", &link).unwrap();
    app.press("role:button[下一步]").unwrap();

    app.wait_for_within("text:创建所有者账号", WAIT).unwrap();
    app.type_text("label:名字", "小明").unwrap();
    app.type_text("label:密码", "short").unwrap();
    app.press("role:button[创建]").unwrap();
    app.wait_for("text:密码至少 8 位").unwrap();
    app.type_text("label:密码", " but longer now").unwrap();
    app.press("role:button[创建]").unwrap();
    app.wait_for_within("text:检查声音", WAIT).unwrap();
    app.wait_until("the microphone runs", WAIT, |_| {
        !devices().opened().is_empty()
    })
    .unwrap();
    app.press("role:button[进入房间列表]").unwrap();
    app.wait_for_within("text:大厅", WAIT).unwrap();

    app.press("text:新建房间").unwrap();
    app.wait_for("label:房间名").unwrap();
    app.press("role:button[创建]").unwrap();
    app.wait_for("text:/房间名应为/").unwrap();
    app.type_text("label:房间名", "开黑").unwrap();
    app.press("role:button[创建]").unwrap();
    app.wait_for_within("text:开黑", WAIT).unwrap();

    app.press("label:邀请朋友").unwrap();
    app.wait_for_within("text:/^callio:/", WAIT).unwrap();
    app.press("role:button[复制链接]").unwrap();
    app.wait_for("text:已复制邀请链接").unwrap();
}

#[test]
fn joins_mutes_picks_a_device_and_leaves() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));

    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();
    app.wait_for_within("text:小明（我）", WAIT).unwrap();
    app.wait_for_within("label:/小红，所有者/", WAIT).unwrap();
    app.wait_for_within("text:/^\\d+ ms$/", WAIT).unwrap();

    app.press("label:静音").unwrap();
    app.wait_for_within("label:取消静音", WAIT).unwrap();
    server.until(&friend, "others see it", |s| {
        let mut members = s.rooms[0].members.iter();
        members.any(|m| m.account.name == "小明" && m.presence.muted)
    });
    app.press("label:关闭声音").unwrap();
    app.wait_for_within("label:恢复声音", WAIT).unwrap();
    app.press("label:取消静音").unwrap();
    app.wait_for_within("label:关闭声音", WAIT).unwrap();

    app.press("label:设置").unwrap();
    app.press("label:扬声器").unwrap();
    app.press("text:headset").unwrap();
    app.wait_until("the headset opens", WAIT, |_| {
        let opened = devices().opened();
        opened
            .iter()
            .any(|request| request.route.output.as_deref() == Some("headset"))
    })
    .unwrap();
    app.press("text:声音").unwrap();
    app.press("text:高音质").unwrap();
    app.wait_until("stereo opens", WAIT, |_| {
        devices().opened().iter().any(|request| request.stereo)
    })
    .unwrap();
    app.press("text:提示音").unwrap();
    for switch in ["label:操作提示音", "label:成员进出提示音"] {
        let is_on = |app: &Headless| app.screen().accessibility_state(switch).unwrap().checked;
        assert_eq!(is_on(&app), Some(Checked::True), "{switch} starts on");
        app.press(switch).unwrap();
        assert_eq!(is_on(&app), Some(Checked::False), "{switch} turns off");
    }
    app.press("label:关闭").unwrap();

    app.press("label:返回房间列表").unwrap();
    app.wait_for("text:通话中").unwrap();
    app.press("label:离开房间").unwrap();
    server.until(&friend, "the app left", |s| s.rooms[0].members.len() == 1);
    app.wait_for_gone("text:通话中", WAIT).unwrap();
}

#[test]
fn owners_silence_and_appoint_people() {
    let server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    let friend = server.friend("小红", "", 440.0);
    friend.command(Command::Join(1));
    let mut app = server.app(token);
    app.press("text:大厅").unwrap();
    app.wait_for_within("label:/小红，正在说话/", WAIT).unwrap();
    app.press("text:小红").unwrap();
    app.press("role:button[只对我静音]").unwrap();
    app.wait_for("text:恢复这个人的声音").unwrap();
    app.press("role:button[设为管理员]").unwrap();
    app.wait_for_within("text:取消管理员", WAIT).unwrap();
    server.until(&friend, "appointed", |s| {
        s.account.as_ref().is_some_and(|a| a.role == Role::Admin)
    });
    app.press("label:关闭").unwrap();
    app.wait_for_within("label:/小红，管理员.*你听不到/", WAIT)
        .unwrap();

    // A friend who becomes an admin can delete the room under everyone.
    server.until(&friend, "in the room", |s| s.joined);
    friend.command(Command::EditRoom(
        1,
        RoomSettings {
            name: "客厅".to_owned(),
            capacity: 8,
            private: false,
        },
    ));
    app.wait_for_within("text:客厅", WAIT).unwrap();
    friend.command(Command::DeleteRoom(1));
    app.wait_for_within("text:你已不在房间里", WAIT).unwrap();
}

#[test]
fn a_picked_picture_becomes_the_avatar() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    let mut app = server.app(server.register("小明", ""));
    app.answer_picks_myself();
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小明（我）", WAIT).unwrap();
    app.press("label:设置").unwrap();
    app.press("text:账号").unwrap();
    app.press("role:button[更换头像]").unwrap();
    assert!(app.pending_pick().is_some(), "the picker opens");
    let mut png = Cursor::new(Vec::new());
    DynamicImage::from(RgbImage::new(640, 480))
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    app.answer_pick(vec![picked(png.into_inner())]).unwrap();
    app.wait_for_within("role:button[移除头像]", WAIT).unwrap();
    let mut avatars = friend.avatars();
    let arrived = server.runtime.block_on(async {
        tokio::time::timeout(WAIT, avatars.wait_for(|avatars| !avatars.is_empty()))
            .await
            .is_ok()
    });
    assert!(arrived, "others get the picture");

    app.press("role:button[移除头像]").unwrap();
    app.wait_for_gone("role:button[移除头像]", WAIT).unwrap();
    app.press("role:button[更换头像]").unwrap();
    assert!(app.pending_pick().is_some(), "the picker opens");
    app.answer_pick(vec![picked(b"no picture".to_vec())])
        .unwrap();
    app.wait_for_within("text:/这张图片用不了/", WAIT).unwrap();
}

#[test]
fn a_wrong_fingerprint_says_why() {
    let server = TestServer::start();
    let mut app = start(Vec::new());
    app.wait_for("role:button[连接服务器]").unwrap();
    app.press("role:button[连接服务器]").unwrap();
    app.press("text:手动填写").unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for("text:请填写服务器地址").unwrap();
    app.type_text("label:服务器地址", &server.addr.to_string())
        .unwrap();
    app.type_text("label:证书指纹", "abab").unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for("text:/现在是 4 位/").unwrap();
    app.type_text("label:证书指纹", &"ab".repeat(30)).unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:/证书与指纹不符/", WAIT).unwrap();
}

#[test]
fn a_lost_session_asks_to_sign_in_again() {
    let server = TestServer::start();
    server.register("小红", &server.setup_code);
    let token = server.register("小明", "");
    let mut app = server.app(token);
    app.press("label:设置").unwrap();
    app.press("text:账号").unwrap();
    app.press("role:button[退出登录]").unwrap();
    app.wait_for("text:退出登录？").unwrap();
    app.press("role:button[退出登录]").unwrap();
    app.wait_for_within("text:和朋友开口就聊", WAIT).unwrap();

    let entries = [
        ("server", server.addr.to_string()),
        ("fingerprint", server.identity.fingerprint().to_string()),
        ("server-name", "小屋".to_owned()),
        ("token", "07".repeat(32)),
    ];
    let mut app = start(entries.map(|(k, v)| (k.to_owned(), v)).to_vec());
    app.wait_for_within("text:登录已失效，请重新登录", WAIT)
        .unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:/已连接到“小屋”/", WAIT).unwrap();
}

#[test]
fn shows_reconnecting_when_the_server_vanishes() {
    let server = TestServer::start();
    let mut app = server.app(server.register("小明", &server.setup_code));
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小明（我）", WAIT).unwrap();
    server.runtime.shutdown_background();
    app.wait_for_within("text:/正在重连/", WAIT).unwrap();
    app.press("label:离开房间").unwrap();
    app.wait_for_within("label:设置", WAIT).unwrap();
}

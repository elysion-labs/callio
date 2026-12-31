//! The user's flows, on the real engine with fake devices and a real server.

use std::{
    collections::HashMap,
    io::Cursor,
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use callio_audio_device::{
    AudioSelection, DeviceList,
    fake::{FakeBackend, device},
};
use callio_client::{
    Auth, Client, ClientConfig, Command, ConnectionState, Effect, Emoji, ErrorCode, Role,
    RoomSettings, ServerAddress, SignInError, Snapshot, Source, Talk, Token, VoiceSettings,
    sign_in,
};
use callio_proto::ServerMessage;
use callio_server::{Options, Server, Store};
use callio_transport::{ControlSender, Link, ServerIdentity, server_endpoint};
use image::{DynamicImage, ImageFormat, RgbImage};
use nsh_core::{
    Checked, EventKind, EventPayload, ImageData, PayloadValue, ROOT_ID,
    desktop::{DesktopCommand, MenuItem, Tray},
    picker::PickedFile,
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{DragOptions, Headless, MemoryStorage, Screen};
use tokio::{net::UdpSocket, runtime::Runtime, sync::watch};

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
    store: Arc<Store>,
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
        let server = Server::bind(any, &identity, Arc::clone(&store), options).unwrap();
        let addr = server.local_addr().unwrap();
        let setup_code = server.setup_code().unwrap().to_owned();
        runtime.spawn(server.run());
        drop(entered);
        Self {
            identity,
            addr,
            setup_code,
            store,
            runtime,
        }
    }

    /// Ends the server and frees its address.
    fn stop(&mut self) {
        let old = std::mem::replace(&mut self.runtime, Runtime::new().unwrap());
        old.shutdown_timeout(WAIT);
    }

    /// Runs it again after [`Self::stop`], at the same address and with the same accounts.
    fn serve(&self) {
        let _entered = self.runtime.enter();
        let options = Options {
            name: "小屋".to_owned(),
            open: true,
        };
        let store = Arc::clone(&self.store);
        let server = Server::bind(self.addr, &self.identity, store, options).unwrap();
        self.runtime.spawn(server.run());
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

    /// Whether someone can still sign in with it.
    fn takes(&self, token: Token) -> bool {
        let answer = sign_in(self.address(), Auth::Token(token)).unwrap();
        match self.runtime.block_on(answer).unwrap() {
            Ok(_) => true,
            Err(SignInError::Refused(ErrorCode::SignedOut)) => false,
            Err(error) => panic!("{error:?}"),
        }
    }

    /// Another client. The first name owns the server.
    fn friend(&self, name: &str, code: &str, tone: f32) -> Client {
        let config = ClientConfig {
            server: self.address(),
            token: self.register(name, code),
            audio: AudioSelection::default(),
            voice: VoiceSettings {
                talk: Talk::Always,
                // Tones are noise to it.
                noise_suppression: None,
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
        let mut app = start(self.signed_in(token));
        app.wait_for_within("text:大厅", WAIT).unwrap();
        app
    }

    fn signed_in(&self, token: Token) -> Vec<(String, String)> {
        let token = token.0.iter().map(|byte| format!("{byte:02x}")).collect();
        let entries = [
            ("server", self.addr.to_string()),
            ("fingerprint", self.identity.fingerprint().to_string()),
            ("server-name", "小屋".to_owned()),
            ("token", token),
        ];
        entries.map(|(key, value)| (key.to_owned(), value)).to_vec()
    }
}

fn picked(bytes: Vec<u8>) -> PickedFile {
    PickedFile::new("picture.png", "image/png", ImageData::new(bytes))
}

fn start(storage: Vec<(String, String)>) -> Headless {
    Headless::start(config(storage)).unwrap()
}

fn config(storage: Vec<(String, String)>) -> EngineConfig {
    EngineConfig {
        storage: Some(MemoryStorage::new(storage)),
        ..EngineConfig::new(Root::of::<TestApp>())
    }
}

/// The app as a phone shows it.
fn start_on_a_phone(storage: Vec<(String, String)>) -> Headless {
    let mut config = config(storage);
    config.environment.os = Os::Android;
    config.environment.idiom = Idiom::Phone;
    config.environment.window = size(px(390.0), px(844.0));
    Headless::start(config).unwrap()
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
    app.wait_for_within("text:选个头像", WAIT).unwrap();
    app.press("role:button[跳过]").unwrap();
    app.wait_for_within("text:检查声音", WAIT).unwrap();
    app.wait_until("the microphone runs", WAIT, |_| {
        !devices().opened().is_empty()
    })
    .unwrap();
    app.press("role:button[进入房间列表]").unwrap();
    app.wait_for_within("text:大厅", WAIT).unwrap();

    app.press("text:添加房间").unwrap();
    app.wait_for("label:房间名").unwrap();
    app.press("role:button[创建]").unwrap();
    app.wait_for("text:/房间名应为/").unwrap();
    app.type_text("label:房间名", "开黑").unwrap();
    // A look at the other tab loses nothing.
    app.press("text:加入私有房间").unwrap();
    app.wait_for("label:邀请链接").unwrap();
    let typed = |app: &Headless, field: &str| {
        let typed = app.screen().input_text(field).unwrap();
        typed.unwrap_or_default().to_owned()
    };
    assert_eq!(typed(&app, "label:邀请链接"), "");
    app.press("text:新建").unwrap();
    app.wait_for("label:房间名").unwrap();
    assert_eq!(typed(&app, "label:房间名"), "开黑");
    app.press("role:button[创建]").unwrap();
    app.wait_for_within("text:开黑", WAIT).unwrap();

    app.press("text:开黑").unwrap();
    app.wait_for_within("label:更多", WAIT).unwrap();
    app.press("label:更多").unwrap();
    app.press("text:房间设置").unwrap();
    app.wait_for("role:button[删除房间]").unwrap();
    app.press("label:关闭").unwrap();
    app.press("label:返回房间列表").unwrap();
    app.wait_for("text:添加房间").unwrap();

    app.press("label:成员和邀请").unwrap();
    app.press("role:button[邀请朋友]").unwrap();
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
    app.press("text:提示").unwrap();
    for switch in [
        "label:操作提示音",
        "label:成员进出提示音",
        "label:静音时说话提醒",
    ] {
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
fn everyone_sees_and_hears_an_effect() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();

    app.press("label:音效").unwrap();
    app.press("text:掌声").unwrap();
    server.until(&friend, "applause", |s| {
        let played = s.effect.as_ref().map(|event| event.value.effect);
        played == Some(Effect::Applause)
    });
    app.press("label:关闭").unwrap();
    friend.command(Command::PlayEffect(Effect::Gong));
    app.wait_for_within("label:/小红.*刚放了铜锣/", WAIT)
        .unwrap();
    app.wait_for_gone("label:/小红.*刚放了/", WAIT).unwrap();

    // The board belongs to the room.
    app.press("label:音效").unwrap();
    app.wait_for("text:掌声").unwrap();
    friend.command(Command::DeleteRoom(1));
    app.wait_for_gone("text:掌声", WAIT).unwrap();
}

#[test]
fn a_member_plays_and_hears_music() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();

    // What is heard is chosen from the start.
    app.wait_for_within("label:一起听", WAIT).unwrap();
    app.press("role:button[一起听]").unwrap();
    app.wait_for_within("label:/正在出声/", WAIT).unwrap();
    app.press("role:button[开始]").unwrap();
    app.wait_for_within("text:你正在播放 player", WAIT).unwrap();
    server.until(&friend, "the friend hears of it", |s| s.player.is_some());

    app.press("label:你正在播放 player，切换或停止").unwrap();
    app.wait_for("label:发给大家的音量").unwrap();
    // Something else takes its place, and the box stays.
    app.press("text:输出设备").unwrap();
    app.press("label:speakers").unwrap();
    app.wait_for("text:停止播放").unwrap();
    server.until(&friend, "a device has no name", |s| {
        s.player.is_some() && s.title.is_none()
    });
    app.press("text:停止播放").unwrap();
    app.wait_for_gone("label:/^你正在播放/", WAIT).unwrap();
    server.until(&friend, "it stopped", |s| s.player.is_none());

    // A member can only set how loud others are.
    friend.command(Command::Play {
        source: Source::Everything,
        title: Some("哔哩哔哩".to_owned()),
    });
    app.wait_for_within("text:小红 正在播放 哔哩哔哩", WAIT)
        .unwrap();
    app.press("role:button[一起听]").unwrap();
    app.wait_for("label:音量").unwrap();
    assert!(app.screen().id("text:停止播放").is_err());
    app.press("label:关闭").unwrap();
    app.press("label:返回房间列表").unwrap();
    app.wait_for_gone("text:小红 正在播放 哔哩哔哩", WAIT)
        .unwrap();
    app.wait_for("text:通话中").unwrap();
    app.press("label:回到 大厅").unwrap();
    app.wait_for_within("text:小红 正在播放 哔哩哔哩", WAIT)
        .unwrap();

    // The box goes with the music.
    app.press("label:小红 正在播放 哔哩哔哩，调节音量").unwrap();
    app.wait_for("label:音量").unwrap();
    let player = friend.subscribe().borrow().me.unwrap();
    friend.command(Command::StopPlaying(player));
    app.wait_for_gone("label:音量", WAIT).unwrap();
}

#[test]
fn a_manager_stops_what_others_play() {
    let server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    let friend = server.friend("小红", "", 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(token);
    app.press("text:大厅").unwrap();
    friend.command(Command::Play {
        source: Source::Everything,
        title: Some("哔哩哔哩".to_owned()),
    });
    app.wait_for_within("text:小红 正在播放 哔哩哔哩", WAIT)
        .unwrap();

    app.press("label:更多").unwrap();
    app.wait_for("text:房间设置").unwrap();
    app.press("text:一起听").unwrap();
    app.press("text:停止播放").unwrap();
    app.wait_for_gone("text:小红 正在播放 哔哩哔哩", WAIT)
        .unwrap();
    server.until(&friend, "it stopped", |s| s.player.is_none());

    app.press("label:更多").unwrap();
    app.press("text:房间设置").unwrap();
    app.wait_for("text:删除房间").unwrap();
}

#[test]
fn a_member_learns_that_a_manager_stopped_the_music() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    app.press("text:大厅").unwrap();
    app.wait_for_within("label:一起听", WAIT).unwrap();
    app.press("role:button[一起听]").unwrap();
    app.press("text:输出设备").unwrap();
    app.wait_for_within("text:cable", WAIT).unwrap();
    app.press("text:speakers").unwrap();
    app.press("role:button[开始]").unwrap();
    app.wait_for_within("text:你正在播放", WAIT).unwrap();
    server.until(&friend, "the friend hears of it", |s| s.player.is_some());
    let player = friend.subscribe().borrow().player.unwrap();
    friend.command(Command::StopPlaying(player));
    app.wait_for_within("text:管理员停止了播放", WAIT).unwrap();
}

#[test]
fn an_emoji_shows_on_the_avatar_of_who_sent_it() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();

    app.press("label:表情").unwrap();
    app.press("label:爱心").unwrap();
    app.wait_for_within("label:/小明（我）.*刚发了爱心/", WAIT)
        .unwrap();
    server.until(&friend, "a heart", |s| {
        let last = s.emojis.last().map(|event| event.value);
        last.is_some_and(|sent| sent.emoji == Emoji::Heart && sent.to.is_none())
    });
    friend.command(Command::SendEmoji(Emoji::Party));
    app.wait_for_within("label:/小红.*刚发了庆祝/", WAIT)
        .unwrap();
    app.wait_for_gone("label:/刚发了/", WAIT).unwrap();

    // The board closes with the choice, and belongs to the room.
    app.wait_for_gone("label:爱心", WAIT).unwrap();
    app.press("label:表情").unwrap();
    app.wait_for("label:爱心").unwrap();
    friend.command(Command::DeleteRoom(1));
    app.wait_for_gone("label:爱心", WAIT).unwrap();
}

#[test]
fn emoji_are_thrown_at_people() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();
    // They are listed before this one has joined.
    app.wait_for_within("label:表情", WAIT).unwrap();
    let me = |s: &Snapshot| {
        let mut members = s.rooms.iter().flat_map(|room| &room.members);
        let me = members.find(|member| Some(member.sender) != s.me);
        me.map(|member| member.sender)
    };
    let last = |s: &Snapshot| s.emojis.last().map(|event| event.value);

    // One press chooses what, the next ones at whom.
    app.press("label:表情").unwrap();
    app.press("text:互动").unwrap();
    app.press("label:番茄").unwrap();
    app.press("label:/小红.*按下扔番茄/").unwrap();
    app.wait_for_within("label:/小红.*中了番茄/", WAIT).unwrap();
    server.until(&friend, "a tomato", |s| {
        last(s).is_some_and(|sent| sent.emoji == Emoji::Tomato && sent.to == s.me)
    });
    app.press("label:放下番茄").unwrap();
    app.wait_for_gone("label:/按下扔/", WAIT).unwrap();

    // Or it is dragged there. Nobody hits themselves.
    let middle = |app: &Headless, selector: &str| {
        let id = app.screen().id(selector).unwrap();
        let nodes = app.screen().layout_nodes();
        let bounds = nodes.iter().find(|node| node.id == id).unwrap().bounds;
        (
            bounds.origin.x + bounds.size.width / 2.0,
            bounds.origin.y + bounds.size.height / 2.0,
        )
    };
    let drag = |app: &mut Headless, emoji: &str, onto: &str| {
        let (from, to) = (middle(app, emoji), middle(app, onto));
        let by = point(to.0 - from.0, to.1 - from.1);
        let hold = DragOptions::default().hold(Duration::from_millis(700));
        app.drag(emoji, by, hold).unwrap();
    };
    app.press("label:表情").unwrap();
    app.press("label:鸡蛋").unwrap();
    app.wait_for_gone("label:鸡蛋", WAIT).unwrap();
    drag(&mut app, "label:放下鸡蛋", "label:/小明（我）/");
    app.wait_for_gone("label:/中了/", WAIT).unwrap();
    drag(&mut app, "label:放下鸡蛋", "label:/小红/");
    app.wait_for_within("label:/小红.*中了鸡蛋/", WAIT).unwrap();
    server.until(&friend, "an egg", |s| {
        last(s).is_some_and(|sent| sent.emoji == Emoji::Egg)
    });

    // Applause that comes back is a high five.
    server.until(&friend, "someone else", |s| me(s).is_some());
    let to = me(&friend.subscribe().borrow()).unwrap();
    app.press("label:放下鸡蛋").unwrap();
    app.press("label:表情").unwrap();
    app.press("label:鼓掌").unwrap();
    app.press("label:/小红.*按下扔鼓掌/").unwrap();
    app.wait_for_within("label:/小红.*中了鼓掌/", WAIT).unwrap();
    let emoji = Emoji::Clap;
    friend.command(Command::Throw { to, emoji });
    app.wait_for_within("label:/小明（我）.*刚击了掌/", WAIT)
        .unwrap();
    app.wait_for("label:/小红.*刚击了掌/").unwrap();
}

#[test]
fn animals_and_their_friends_are_thrown_too() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();
    // They are listed before this one has joined.
    app.wait_for_within("label:表情", WAIT).unwrap();
    for (name, emoji) in [
        ("小羊冲撞", Emoji::Sheep),
        ("猫爪", Emoji::CatPaw),
        ("咸鱼", Emoji::Fish),
        ("小黄鸭", Emoji::Duck),
        ("泡泡", Emoji::Bubble),
        ("小柯基", Emoji::Corgi),
    ] {
        app.press("label:表情").unwrap();
        app.press("text:互动").unwrap();
        app.press(&format!("label:{name}")).unwrap();
        app.press(&format!("label:/小红.*按下扔{name}/")).unwrap();
        app.wait_for_within(&format!("label:/小红.*中了{name}/"), WAIT)
            .unwrap();
        server.until(&friend, name, |s| {
            s.emojis
                .last()
                .is_some_and(|event| event.value.emoji == emoji)
        });
        app.press(&format!("label:放下{name}")).unwrap();
    }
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
    app.wait_for("text:恢复声音").unwrap();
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
fn the_shown_version_is_the_packages() {
    let manifest = include_str!("../nsh.json");
    let version = env!("CARGO_PKG_VERSION");
    assert!(manifest.contains(&format!("\"version\": \"{version}\"")));
    let server = TestServer::start();
    let mut app = server.app(server.register("小明", &server.setup_code));
    app.press("label:设置").unwrap();
    app.press("text:版本").unwrap();
    app.wait_for("text:服务器版本").unwrap();
    let shown = format!("text:{version}");
    app.wait_until("both versions", WAIT, |screen| {
        screen.count(&shown) == Ok(2)
    })
    .unwrap();
    app.wait_for("label:项目主页").unwrap();
    app.wait_for("label:导出日志").unwrap();
    // A build that is no package looks for no update.
    assert_eq!(app.screen().count("label:有新版本"), Ok(0));
    app.press("label:更新日志").unwrap();
    app.wait_until("the changelog", WAIT, |screen| {
        screen.count("label:导出日志") == Ok(0)
    })
    .unwrap();
}

#[test]
fn someones_delays_and_version_show() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 440.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();
    app.press("text:小红").unwrap();
    app.wait_for("text:网络延迟").unwrap();
    app.wait_for("text:声音延迟").unwrap();
    app.wait_for_within("text:/^约 [0-9]+ ms$/", WAIT).unwrap();
    app.wait_for("text:客户端版本").unwrap();
    let version = format!("text:{}", env!("CARGO_PKG_VERSION"));
    app.wait_for_within(&version, WAIT).unwrap();
}

#[test]
fn the_user_learns_what_is_in_the_log_and_can_stop_it() {
    let server = TestServer::start();
    let mut app = server.app(server.register("小明", &server.setup_code));
    app.press("label:设置").unwrap();
    app.press("text:版本").unwrap();
    let switch = "label:记录日志";
    app.wait_for(switch).unwrap();
    let is_on = |app: &Headless| app.screen().accessibility_state(switch).unwrap().checked;
    assert_eq!(is_on(&app), Some(Checked::True));
    app.press(switch).unwrap();
    assert_eq!(is_on(&app), Some(Checked::False));
    app.press("label:导出日志").unwrap();
    app.wait_for("text:日志里没有").unwrap();
    app.press("role:button[取消]").unwrap();
    app.wait_for_gone("text:日志里没有", WAIT).unwrap();
}

#[test]
fn owners_manage_accounts_passwords_and_invites() {
    let server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    let friend = server.friend("小红", "", 0.0);
    friend.command(Command::Join(1));
    let mut app = start_on_a_phone(server.signed_in(token));
    app.wait_for_within("text:大厅", WAIT).unwrap();
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();

    app.press("text:小红").unwrap();
    app.press("label:移出房间").unwrap();
    app.wait_for("text:把“小红”移出房间？").unwrap();
    app.press("role:button[移出房间]").unwrap();
    server.until(&friend, "out of the room", |s| s.room.is_none());
    app.wait_for_gone("text:小红", WAIT).unwrap();

    app.press("label:返回房间列表").unwrap();
    app.wait_for("label:成员和邀请").unwrap();
    app.press("label:成员和邀请").unwrap();
    app.wait_for_within("text:成员（2）", WAIT).unwrap();
    app.wait_for("text:所有者 · 在线").unwrap();
    app.press("label:/小红，成员 · 在线/").unwrap();
    let is_admin = |screen: &Screen| {
        let state = screen.accessibility_state("label:管理员");
        state.unwrap().checked == Some(Checked::True)
    };
    app.wait_for("label:管理员").unwrap();
    assert!(!is_admin(app.screen()));
    app.press("label:管理员").unwrap();
    app.wait_until("she is an admin", WAIT, is_admin).unwrap();

    app.press("label:重置密码").unwrap();
    app.wait_for("text:重置“小红”的密码？").unwrap();
    app.press("role:button[重置密码]").unwrap();
    app.wait_for_within("text:/^[2-9A-Z]{4}(-[2-9A-Z]{4}){2}$/", WAIT)
        .unwrap();
    server.until(&friend, "signed out", |s| {
        matches!(s.connection, ConnectionState::Failed(_))
    });
    app.press("role:button[复制密码]").unwrap();
    app.wait_for("text:已复制新密码").unwrap();

    app.press("label:移除账号").unwrap();
    app.wait_for("text:移除“小红”？").unwrap();
    app.press("role:button[移除账号]").unwrap();
    app.wait_for_within("text:成员（1）", WAIT).unwrap();

    app.press("text:邀请记录").unwrap();
    app.wait_for_within("text:没有还能用的邀请。", WAIT)
        .unwrap();
    app.press("role:button[邀请朋友]").unwrap();
    app.wait_for_within("text:/^callio:/", WAIT).unwrap();
    app.press("label:关闭").unwrap();
    app.wait_for_within("text:还能用 10 次 · 7 天后过期", WAIT)
        .unwrap();
    app.press("role:button[撤销]").unwrap();
    app.wait_for_within("text:没有还能用的邀请。", WAIT)
        .unwrap();
    app.press("label:关闭").unwrap();
    app.wait_for_gone("text:邀请记录", WAIT).unwrap();

    app.press("label:设置").unwrap();
    app.press("text:账号").unwrap();
    app.wait_for("label:修改密码").unwrap();
    app.press("label:修改密码").unwrap();
    app.press("role:button[修改]").unwrap();
    app.wait_for("text:请输入当前密码").unwrap();
    app.type_text("label:当前密码", "wrong horse").unwrap();
    app.type_text("label:新密码", "battery staple").unwrap();
    app.press("role:button[修改]").unwrap();
    app.wait_for_within("text:当前密码不对", WAIT).unwrap();
    // Typing adds to what is there. A new form is empty.
    app.press("label:关闭").unwrap();
    app.wait_for_gone("label:当前密码", WAIT).unwrap();
    app.press("label:修改密码").unwrap();
    app.type_text("label:当前密码", PASSWORD).unwrap();
    app.type_text("label:新密码", "battery staple").unwrap();
    app.press("role:button[修改]").unwrap();
    app.wait_for_within("text:密码已修改", WAIT).unwrap();
    app.wait_for_gone("label:当前密码", WAIT).unwrap();
}

/// What the system reports of the oldest copy that it did not report yet.
fn answer_copy(app: &mut Headless, written: bool) {
    let written = EventPayload::Map(vec![("written", PayloadValue::Bool(written))]);
    let control = app.engine().control();
    control.dispatch_event(ROOT_ID, EventKind::ClipboardWrite, written);
    app.catch_up();
}

#[test]
fn what_could_not_be_copied_stays() {
    const PASSWORD_SHOWN: &str = "text:/^[2-9A-Z]{4}(-[2-9A-Z]{4}){2}$/";
    let server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    server.register("小红", "");
    let mut config = config(server.signed_in(token));
    config.environment.clipboard_write_result = true;
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("text:大厅", WAIT).unwrap();
    app.press("label:成员和邀请").unwrap();
    app.wait_for_within("label:/小红，成员/", WAIT).unwrap();

    app.press("role:button[邀请朋友]").unwrap();
    app.wait_for_within("text:/^callio:/", WAIT).unwrap();
    app.press("role:button[复制链接]").unwrap();
    answer_copy(&mut app, false);
    app.wait_for("text:/^没有复制成功/").unwrap();
    app.wait_for("text:/^callio:/").unwrap();
    assert!(app.screen().id("text:已复制邀请链接").is_err());
    // The answer comes when the user already looks at something else.
    app.press("role:button[复制链接]").unwrap();
    app.press("label:关闭").unwrap();
    app.wait_for("text:全部成员").unwrap();
    app.press("label:/小红，成员/").unwrap();
    app.press("label:重置密码").unwrap();
    app.press("role:button[重置密码]").unwrap();
    app.wait_for_within(PASSWORD_SHOWN, WAIT).unwrap();
    answer_copy(&mut app, true);
    app.wait_for("text:已复制邀请链接").unwrap();
    app.wait_for(PASSWORD_SHOWN).unwrap();

    app.press("role:button[复制密码]").unwrap();
    answer_copy(&mut app, false);
    app.wait_for("text:/^没有复制成功/").unwrap();
    app.wait_for(PASSWORD_SHOWN).unwrap();
    app.press("role:button[复制密码]").unwrap();
    answer_copy(&mut app, true);
    app.wait_for("text:已复制新密码").unwrap();
    app.wait_for_gone(PASSWORD_SHOWN, WAIT).unwrap();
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
    app.press("label:更换头像").unwrap();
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
    app.press("label:更换头像").unwrap();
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

fn sign_out(app: &mut Headless) {
    app.press("label:设置").unwrap();
    app.press("text:账号").unwrap();
    app.press("role:button[退出登录]").unwrap();
    app.wait_for("text:退出登录？").unwrap();
    app.press("role:button[退出登录]").unwrap();
    app.wait_for_within("text:和朋友开口就聊", WAIT).unwrap();
}

#[test]
fn signing_out_while_reconnecting_ends_the_sign_in_on_the_server() {
    let mut server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    let mut app = server.app(token);
    server.stop();
    app.wait_for_within("text:/正在重连/", WAIT).unwrap();
    sign_out(&mut app);
    server.serve();
    let begun = Instant::now();
    while server.takes(token) {
        assert!(begun.elapsed() < WAIT, "the token still works");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn signing_out_without_the_server_tells_that_the_sign_in_may_still_work() {
    let mut server = TestServer::start();
    let mut app = server.app(server.register("小明", &server.setup_code));
    server.stop();
    app.wait_for_within("text:/正在重连/", WAIT).unwrap();
    sign_out(&mut app);
    app.wait_for_within("text:/服务器没有确认/", 2 * WAIT)
        .unwrap();
}

#[test]
fn the_link_that_made_the_owner_signs_in_again() {
    let server = TestServer::start();
    let link = server.link(&server.setup_code);
    server.register("小明", &server.setup_code);
    let mut app = start(Vec::new());
    app.wait_for("text:和朋友开口就聊").unwrap();
    app.press("role:button[连接服务器]").unwrap();
    app.type_text("label:邀请链接", &link).unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:/已连接到“小屋”/", WAIT).unwrap();
    app.press("text:登录").unwrap();
    app.type_text("label:名字", "小明").unwrap();
    app.type_text("label:密码", PASSWORD).unwrap();
    app.press("role:button[登录]").unwrap();
    app.wait_for_within("text:选个头像", WAIT).unwrap();
}

#[test]
fn how_people_sound_is_kept_after_signing_out() {
    let server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    let friend = server.friend("小红", "", 440.0);
    friend.command(Command::Join(1));
    let mut app = server.app(token);
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();
    app.press("text:小红").unwrap();
    app.press("role:button[只对我静音]").unwrap();
    app.wait_for("text:恢复声音").unwrap();
    app.press("label:关闭").unwrap();
    app.press("label:离开房间").unwrap();

    app.wait_for_within("label:设置", WAIT).unwrap();
    app.press("label:设置").unwrap();
    app.press("text:账号").unwrap();
    app.press("role:button[退出登录]").unwrap();
    app.wait_for("text:退出登录？").unwrap();
    app.press("role:button[退出登录]").unwrap();
    app.wait_for_within("text:和朋友开口就聊", WAIT).unwrap();
    app.press("role:button[连接服务器]").unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:/已连接到“小屋”/", WAIT).unwrap();
    app.type_text("label:名字", "小明").unwrap();
    app.type_text("label:密码", PASSWORD).unwrap();
    app.press("role:button[登录]").unwrap();
    app.wait_for_within("text:选个头像", WAIT).unwrap();
    app.press("role:button[跳过]").unwrap();
    app.wait_for_within("role:button[进入房间列表]", WAIT)
        .unwrap();
    app.press("role:button[进入房间列表]").unwrap();
    app.wait_for_within("text:大厅", WAIT).unwrap();
    app.press("text:大厅").unwrap();
    app.wait_for_within("label:/小红.*你听不到/", WAIT).unwrap();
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

#[test]
fn another_server_gets_no_password_or_code_of_the_last_one() {
    let (first, second) = (TestServer::start(), TestServer::start());
    let mut app = start(Vec::new());
    app.wait_for("text:和朋友开口就聊").unwrap();
    app.press("role:button[连接服务器]").unwrap();
    app.type_text("label:邀请链接", &first.link(&first.setup_code))
        .unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:创建所有者账号", WAIT).unwrap();
    app.type_text("label:名字", "小明").unwrap();
    app.type_text("label:密码", PASSWORD).unwrap();

    app.press("role:button[返回]").unwrap();
    app.press("text:手动填写").unwrap();
    app.wait_for("label:服务器地址").unwrap();
    let address = second.address();
    app.type_text("label:服务器地址", &address.host).unwrap();
    app.type_text("label:证书指纹", &address.fingerprint.to_string())
        .unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("label:一次性密码", WAIT).unwrap();
    app.type_text("label:一次性密码", &second.setup_code)
        .unwrap();
    app.press("role:button[创建]").unwrap();
    app.wait_for("text:密码至少 8 位").unwrap();
    // What was typed for this one stays when the user looks back.
    app.press("role:button[返回]").unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("label:密码", WAIT).unwrap();
    app.type_text("label:密码", PASSWORD).unwrap();
    app.press("role:button[创建]").unwrap();
    app.wait_for_within("text:选个头像", WAIT).unwrap();
}

#[test]
fn an_invite_opens_a_private_room() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    server.until(&friend, "online", |s| s.me.is_some());
    friend.command(Command::CreateRoom(RoomSettings {
        name: "密室".to_owned(),
        capacity: 4,
        private: true,
    }));
    let is_new = |s: &Snapshot| s.rooms.iter().any(|room| room.settings.name == "密室");
    server.until(&friend, "the room exists", is_new);
    let room = friend.subscribe().borrow().rooms[1].id;
    friend.command(Command::CreateInvite(Some(room)));
    server.until(&friend, "the invite", |s| s.invite.is_some());
    let invite = friend.subscribe().borrow().invite.clone().unwrap();

    let mut app = server.app(server.register("小明", ""));
    assert!(app.wait_for("text:密室").is_err(), "it is private");
    app.press("text:加入私有房间").unwrap();
    app.press("role:button[加入]").unwrap();
    app.wait_for("text:请粘贴邀请链接").unwrap();
    app.type_text("label:邀请链接", &invite.value.link.to_string())
        .unwrap();
    app.press("role:button[加入]").unwrap();
    app.wait_for_within("text:可以进入“密室”了", WAIT).unwrap();
    app.wait_for_gone("label:邀请链接", WAIT).unwrap();
    app.wait_for("text:密室").unwrap();
    app.wait_for_gone("text:可以进入“密室”了", WAIT).unwrap();

    // The same one again also ends with an answer.
    let link = invite.value.link.to_string();
    app.press("text:加入私有房间").unwrap();
    app.type_text("label:邀请链接", &link).unwrap();
    app.press("role:button[加入]").unwrap();
    app.wait_for_within("text:可以进入“密室”了", WAIT).unwrap();
    app.wait_for_gone("label:邀请链接", WAIT).unwrap();

    // One that only makes accounts opens nothing, and the next one is not ignored.
    let number = invite.number;
    friend.command(Command::CreateInvite(None));
    let newer = |s: &Snapshot| s.invite.as_ref().is_some_and(|i| i.number > number);
    server.until(&friend, "another invite", newer);
    let other = friend.subscribe().borrow().invite.clone().unwrap();
    app.press("text:加入私有房间").unwrap();
    app.type_text("label:邀请链接", &other.value.link.to_string())
        .unwrap();
    app.press("role:button[加入]").unwrap();
    app.wait_for_within("text:这个邀请只能用来注册账号", WAIT)
        .unwrap();
    app.wait_for("label:邀请链接").unwrap();
}

#[test]
fn a_phone_opens_and_closes_the_drawer() {
    let server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    let mut app = start_on_a_phone(server.signed_in(token));
    app.wait_for_within("text:大厅", WAIT).unwrap();
    for _ in 0..2 {
        app.press("label:设置").unwrap();
        app.wait_for("text:提示").unwrap();
        app.press("text:设备").unwrap();
        app.wait_for("label:扬声器").unwrap();
        app.press("text:提示").unwrap();
        app.wait_for("label:震动反馈").unwrap();
        app.press("label:震动反馈").unwrap();
        app.press("label:关闭").unwrap();
        app.wait_for_gone("label:震动反馈", WAIT).unwrap();
    }
    app.press("label:设置").unwrap();
    app.wait_for("label:震动反馈").unwrap();
    app.back().unwrap();
    app.wait_for_gone("label:震动反馈", WAIT).unwrap();
    app.wait_for("text:大厅").unwrap();
}

#[test]
fn a_phone_plays_all_it_sounds_with_one_press() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = start_on_a_phone(server.signed_in(server.register("小明", "")));
    app.wait_for_within("text:大厅", WAIT).unwrap();
    app.press("text:大厅").unwrap();
    app.wait_for_within("role:button[一起听]", WAIT).unwrap();
    app.press("role:button[一起听]").unwrap();
    app.wait_for_within("text:你正在播放", WAIT).unwrap();
    server.until(&friend, "it plays without a name", |s| {
        s.player.is_some() && s.title.is_none()
    });

    app.press("role:button[一起听]").unwrap();
    app.wait_for("label:发给大家的音量").unwrap();
    assert!(app.screen().id("text:输出设备").is_err());
    app.press("text:停止播放").unwrap();
    app.wait_for_gone("label:/^你正在播放/", WAIT).unwrap();
    server.until(&friend, "it stopped", |s| s.player.is_none());
}

/// Dialogs over each other: what to press for each, and what only it shows.
type Dialogs = &'static [(&'static [&'static str], &'static str)];

const OVER_THE_ROOMS: &[Dialogs] = &[
    &[
        (&["label:设置", "text:版本"], "text:应用版本"),
        (&["label:更新日志"], "text:当前版本"),
    ],
    &[
        (&["label:设置", "text:版本"], "text:应用版本"),
        (&["label:导出日志"], "role:button[继续导出]"),
    ],
    &[
        (&["label:设置", "text:账号"], "label:修改密码"),
        (&["label:修改密码"], "label:当前密码"),
    ],
    &[
        (&["label:设置"], "label:退出登录"),
        (&["label:退出登录"], "role:button[取消]"),
    ],
    &[
        (&["label:成员和邀请"], "text:全部成员"),
        (&["label:/小红，成员/"], "label:移除账号"),
        (&["label:重置密码"], "role:button[取消]"),
    ],
    &[
        (&["label:成员和邀请"], "text:全部成员"),
        (&["label:/小红，成员/"], "label:重置密码"),
        (&["label:移除账号"], "role:button[取消]"),
    ],
    &[
        (&["label:成员和邀请"], "text:全部成员"),
        (&["role:button[邀请朋友]"], "text:/^callio:/"),
    ],
    &[(&["text:添加房间"], "label:房间名")],
];

/// Android asks by itself what to play.
const TO_PLAY: &[Dialogs] = &[&[(&["label:更多", "text:一起听"], "text:输出设备")]];

const OVER_A_ROOM: &[Dialogs] = &[
    &[
        (&["label:更多", "text:房间设置"], "label:房间名"),
        (&["role:button[删除房间]"], "text:/^删除“/"),
    ],
    &[
        (&["text:小红"], "text:丢包"),
        (&["role:button[移出房间]"], "role:button[取消]"),
    ],
    &[(&["label:音效"], "text:掌声")],
    &[(&["label:表情"], "label:爱心")],
    &[(&["label:设置", "text:设备"], "label:扬声器")],
];

/// Back leaves one dialog at a time, and what opens after it still does. The system must
/// not close the dialog by itself: the app would go on to count it as open.
fn goes_back_through(app: &mut Headless, all: &[Dialogs]) {
    for dialogs in all {
        for (presses, shows) in *dialogs {
            for press in *presses {
                app.wait_for_within(press, WAIT).unwrap();
                app.press(press).unwrap();
            }
            app.wait_for_within(shows, WAIT).unwrap();
        }
        for (at, (_, shows)) in dialogs.iter().enumerate().rev() {
            app.back().unwrap();
            app.wait_for_gone(shows, WAIT).unwrap();
            if let Some((_, before)) = at.checked_sub(1).map(|at| dialogs[at]) {
                app.wait_for(before).unwrap();
            }
        }
    }
}

fn goes_back_everywhere(
    server: &TestServer,
    start: fn(Vec<(String, String)>) -> Headless,
    more: &[Dialogs],
) {
    let token = server.register("小明", &server.setup_code);
    let friend = server.friend("小红", "", 0.0);
    friend.command(Command::Join(1));
    let mut app = start(server.signed_in(token));
    app.wait_for_within("text:1 / 32", WAIT).unwrap();
    goes_back_through(&mut app, OVER_THE_ROOMS);
    app.press("text:大厅").unwrap();
    app.wait_for_within("text:小红", WAIT).unwrap();
    goes_back_through(&mut app, OVER_A_ROOM);
    goes_back_through(&mut app, more);

    // An open list goes before its dialog.
    app.press("label:设置").unwrap();
    app.press("label:扬声器").unwrap();
    app.wait_for("text:headset").unwrap();
    app.back().unwrap();
    app.wait_for_gone("text:headset", WAIT).unwrap();
    app.wait_for("label:扬声器").unwrap();
    app.back().unwrap();
    app.wait_for_gone("label:扬声器", WAIT).unwrap();
    app.wait_for("text:小红").unwrap();
}

#[test]
fn back_on_a_phone_leaves_the_other_drawers_working() {
    goes_back_everywhere(&TestServer::start(), start_on_a_phone, &[]);
}

#[test]
fn escape_leaves_the_other_dialogs_working() {
    goes_back_everywhere(&TestServer::start(), start, TO_PLAY);
}

#[test]
fn a_card_shows_only_who_is_there() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = server.app(server.register("小明", ""));
    for _ in 0..3 {
        app.wait_for_within("text:1 / 32", WAIT).unwrap();
        app.wait_for_within("text:小", WAIT).unwrap();
        friend.command(Command::Leave);
        app.wait_for_within("text:0 / 32", WAIT).unwrap();
        app.wait_for_gone("text:小", Duration::from_secs(1))
            .unwrap();
        friend.command(Command::Join(1));
    }
}

/// The app in a window of its own.
fn start_in_a_window(storage: Vec<(String, String)>) -> Headless {
    let mut config = config(storage);
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    Headless::start(config).unwrap()
}

/// The icon beside the clock, as the app set it last.
fn tray(app: &Headless) -> Option<Tray> {
    let mut commands = app.screen().commands().iter().rev();
    commands.find_map(|(_, command)| match command {
        nsh_core::Command::Desktop(command) => match &**command {
            DesktopCommand::SetTray(tray) => Some(tray.clone()),
            _ => None,
        },
        _ => None,
    })?
}

/// What the system reports when an item of the icon's menu or the icon is chosen.
fn choose(app: &mut Headless, id: u32) {
    let id = EventPayload::Map(vec![("id", PayloadValue::Number(f64::from(id)))]);
    let control = app.engine().control();
    control.dispatch_event(ROOT_ID, EventKind::Menu, id);
}

fn choose_in_tray(app: &mut Headless, label: &str) {
    let menu = tray(app).unwrap().menu;
    let id = menu.iter().find_map(|item| match item {
        MenuItem::Action(action) if action.label == label => Some(action.id),
        _ => None,
    });
    choose(app, id.unwrap_or_else(|| panic!("no {label} in {menu:?}")));
}

fn until_tray(app: &mut Headless, tooltip: &str) {
    let end = std::time::Instant::now() + WAIT;
    while tray(app).is_none_or(|tray| tray.tooltip != tooltip) {
        assert!(std::time::Instant::now() < end, "{:?}", tray(app));
        std::thread::sleep(Duration::from_millis(20));
        app.catch_up();
    }
}

fn until_shown(app: &mut Headless, shown: bool) {
    let end = std::time::Instant::now() + WAIT;
    while app.window_state("main").unwrap().unwrap().visible != shown {
        assert!(std::time::Instant::now() < end, "visible is not {shown}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_call_goes_on_beside_the_clock() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let mut app = start_in_a_window(server.signed_in(server.register("小明", "")));
    app.wait_for_within("text:大厅", WAIT).unwrap();
    until_tray(&mut app, "Callio");
    app.press("text:大厅").unwrap();
    until_tray(&mut app, "Callio · 大厅");

    app.press_window_close("main").unwrap();
    until_shown(&mut app, false);
    assert!(!app.quit());
    choose_in_tray(&mut app, "麦克风");
    server.until(&friend, "muted from the tray", |s| {
        let mut members = s.rooms.iter().flat_map(|room| &room.members);
        members.any(|m| m.account.name == "小明" && m.presence.muted)
    });
    until_tray(&mut app, "Callio · 大厅 · 麦克风已关");

    let click = tray(&app).unwrap().click;
    choose(&mut app, click);
    until_shown(&mut app, true);
    app.wait_for("text:小红").unwrap();
    app.press_window_close("main").unwrap();
    until_shown(&mut app, false);
    app.reopen().unwrap();
    until_shown(&mut app, true);

    choose_in_tray(&mut app, "离开“大厅”");
    until_tray(&mut app, "Callio");
    app.press_window_close("main").unwrap();
    choose_in_tray(&mut app, "退出");
    let end = std::time::Instant::now() + WAIT;
    while !app.quit() {
        assert!(std::time::Instant::now() < end, "it does not quit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The left and the right edge of the small bar on the desktop.
fn edges_of_mini(app: &mut Headless) -> (f32, f32) {
    let bounds = app.window_state("mini").unwrap().unwrap().bounds;
    let left = bounds.origin.x.0;
    (left, left + bounds.size.width.0)
}

#[test]
fn a_bar_on_the_desktop_shows_the_room_while_the_window_is_closed() {
    let server = TestServer::start();
    let friend = server.friend("小红", &server.setup_code, 0.0);
    friend.command(Command::Join(1));
    let other = server.friend("小刚", "", 0.0);
    let mut app = start_in_a_window(server.signed_in(server.register("小明", "")));
    app.wait_for_within("text:大厅", WAIT).unwrap();
    // Outside a room there is nothing to show.
    app.press_window_close("main").unwrap();
    until_shown(&mut app, false);
    assert_eq!(app.window_ids().unwrap(), ["main"]);
    app.reopen().unwrap();
    until_shown(&mut app, true);

    app.press("text:大厅").unwrap();
    until_tray(&mut app, "Callio · 大厅");
    assert_eq!(app.window_ids().unwrap(), ["main"]);
    app.press_window_close("main").unwrap();
    app.wait_for_within("text:2 人", WAIT).unwrap();
    let (left, right) = edges_of_mini(&mut app);
    assert!(right > 1_800.0, "it is not on the right: {left}, {right}");

    // It grows to the left.
    other.command(Command::Join(1));
    app.wait_for_within("text:3 人", WAIT).unwrap();
    let (wider, same) = edges_of_mini(&mut app);
    assert!(wider < left, "{wider} is not left of {left}");
    assert!((same - right).abs() < 0.5, "{same} is not {right}");

    assert!(app.wait_for("id:mini-people").is_err());
    app.hover("text:3 人").unwrap();
    app.wait_for("id:mini-people").unwrap();

    app.reopen().unwrap();
    app.wait_for_gone("text:3 人", WAIT).unwrap();
    assert_eq!(app.window_ids().unwrap(), ["main"]);

    app.press("label:设置").unwrap();
    app.press("label:悬浮窗").unwrap();
    app.press_window_close("main").unwrap();
    until_shown(&mut app, false);
    assert_eq!(app.window_ids().unwrap(), ["main"]);
}

#[test]
fn without_the_tray_closing_the_window_quits() {
    let mut app = start_in_a_window(vec![(
        "preferences".to_owned(),
        r#"{"tray":false}"#.to_owned(),
    )]);
    app.wait_for("text:和朋友开口就聊").unwrap();
    assert!(tray(&app).is_none());
    app.press_window_close("main").unwrap();
    assert!(app.quit());
}

/// A server of another version, which refuses everyone.
async fn refuse_all(endpoint: quinn::Endpoint) {
    while let Some(incoming) = endpoint.accept().await {
        let Ok(connection) = incoming.await else {
            continue;
        };
        tokio::spawn(async move {
            let (send, _recv) = connection.accept_bi().await.unwrap();
            let mut control = ControlSender::new(send);
            let code = ErrorCode::UnsupportedVersion;
            let _ = control.send(&ServerMessage::Error { code }).await;
            connection.closed().await;
        });
    }
}

#[test]
fn a_server_of_another_version_lets_nobody_in_until_it_is_updated() {
    let mut server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    let storage = server.signed_in(token);
    let refuse = |server: &mut TestServer| {
        server.stop();
        let entered = server.runtime.enter();
        let endpoint = server_endpoint(server.addr, &server.identity).unwrap();
        server.runtime.spawn(refuse_all(endpoint));
        drop(entered);
    };
    refuse(&mut server);

    let mut app = start(storage);
    app.wait_for_within("text:版本不兼容", WAIT).unwrap();
    app.wait_for_gone("text:大厅", WAIT).unwrap();
    // Nobody looked for a newer app here, so nobody knows which of the two is old.
    app.wait_for("text:/^请确认 Callio 和服务器都是最新版本/")
        .unwrap();
    app.press("role:button[重试]").unwrap();
    app.wait_for_within("text:版本还是不兼容", WAIT).unwrap();

    // The same from the form.
    app.press("role:button[换个服务器]").unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:版本不兼容", WAIT).unwrap();
    app.press("role:button[换个服务器]").unwrap();
    server.stop();
    server.serve();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:名字", WAIT).unwrap();

    // The account is still there. Nobody signs in again.
    refuse(&mut server);
    let mut app = start(server.signed_in(token));
    app.wait_for_within("text:版本不兼容", WAIT).unwrap();
    server.stop();
    server.serve();
    app.press("role:button[重试]").unwrap();
    app.wait_for_within("text:大厅", WAIT).unwrap();
}

/// The way to a server, on which its answers can be held up.
struct SlowWay {
    addr: SocketAddr,
    is_open: watch::Sender<bool>,
}

impl SlowWay {
    fn to(server: &TestServer) -> Self {
        Self::again(server, "127.0.0.1:0".parse().unwrap())
    }

    /// It ends with the runtime of the server. This makes another one at its address.
    fn again(server: &TestServer, addr: SocketAddr) -> Self {
        let _entered = server.runtime.enter();
        let bind = |addr| std::net::UdpSocket::bind(addr).unwrap();
        let socket = |socket: std::net::UdpSocket| {
            socket.set_nonblocking(true).unwrap();
            Arc::new(UdpSocket::from_std(socket).unwrap())
        };
        let front = bind(addr);
        let addr = front.local_addr().unwrap();
        let front = socket(front);
        let target = server.addr;
        let (is_open, opened) = watch::channel(true);
        tokio::spawn(async move {
            let mut ways = HashMap::new();
            let mut packet = [0; 2_048];
            loop {
                // Windows tells here that an earlier packet found nobody.
                let Ok((length, client)) = front.recv_from(&mut packet).await else {
                    continue;
                };
                let back = ways.entry(client).or_insert_with(|| {
                    let back = socket(bind("127.0.0.1:0".parse().unwrap()));
                    let (front, answers) = (Arc::clone(&front), Arc::clone(&back));
                    let mut opened = opened.clone();
                    tokio::spawn(async move {
                        let mut packet = [0; 2_048];
                        loop {
                            let Ok(length) = answers.recv(&mut packet).await else {
                                continue;
                            };
                            if opened.wait_for(|open| *open).await.is_err() {
                                return;
                            }
                            let _ = front.send_to(&packet[..length], client).await;
                        }
                    });
                    back
                });
                let _ = back.send_to(&packet[..length], target).await;
            }
        });
        Self { addr, is_open }
    }

    fn link(&self, server: &TestServer, code: &str) -> String {
        Link {
            server: self.addr.to_string(),
            fingerprint: server.identity.fingerprint(),
            code: code.to_owned(),
        }
        .to_string()
    }

    fn close(&self) {
        self.is_open.send_replace(false);
    }

    /// Lets the answers through and gives the app time to take them.
    fn open(&self, app: &mut Headless) {
        self.is_open.send_replace(true);
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(20));
            app.catch_up();
        }
    }
}

fn find(app: &mut Headless, link: &str) {
    app.type_text("label:邀请链接", link).unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for("text:正在连接").unwrap();
}

#[test]
fn a_server_that_answers_after_the_user_went_back_is_ignored() {
    let (first, second) = (TestServer::start(), TestServer::start());
    first.register("小红", &first.setup_code);
    let way = SlowWay::to(&first);
    let mut app = start(Vec::new());
    app.wait_for("text:和朋友开口就聊").unwrap();
    app.press("role:button[连接服务器]").unwrap();
    way.close();
    find(&mut app, &way.link(&first, ""));
    app.press("role:button[返回]").unwrap();
    app.wait_for("text:和朋友开口就聊").unwrap();
    way.open(&mut app);
    app.wait_for("text:和朋友开口就聊").unwrap();

    // Another server does not have to wait for the first one, and stays.
    app.press("role:button[连接服务器]").unwrap();
    way.close();
    app.wait_for("role:button[下一步]").unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for("text:正在连接").unwrap();
    app.press("role:button[返回]").unwrap();
    app.press("role:button[连接服务器]").unwrap();
    app.press("text:手动填写").unwrap();
    app.wait_for("label:服务器地址").unwrap();
    let address = second.address();
    app.type_text("label:服务器地址", &address.host).unwrap();
    app.type_text("label:证书指纹", &address.fingerprint.to_string())
        .unwrap();
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("text:创建所有者账号", WAIT).unwrap();
    way.open(&mut app);
    app.wait_for("text:创建所有者账号").unwrap();
}

#[test]
fn a_sign_in_that_ends_after_the_user_went_back_is_ignored() {
    let server = TestServer::start();
    server.register("小明", &server.setup_code);
    let way = SlowWay::to(&server);
    let storage = MemoryStorage::new(Vec::new());
    let mut config = config(Vec::new());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:和朋友开口就聊").unwrap();
    app.press("role:button[连接服务器]").unwrap();
    find(&mut app, &way.link(&server, ""));
    app.wait_for_within("text:注册账号", WAIT).unwrap();
    app.press("text:登录").unwrap();
    app.type_text("label:名字", "小明").unwrap();
    app.type_text("label:密码", PASSWORD).unwrap();
    way.close();
    app.press("role:button[登录]").unwrap();
    app.press("role:button[返回]").unwrap();
    way.open(&mut app);
    app.wait_for("role:button[下一步]").unwrap();
    assert!(!storage.entries().contains_key("token"));

    // The next time counts.
    app.press("role:button[下一步]").unwrap();
    app.wait_for_within("role:button[登录]", WAIT).unwrap();
    app.press("role:button[登录]").unwrap();
    app.wait_for_within("text:选个头像", WAIT).unwrap();
    assert!(storage.entries().contains_key("token"));
}

#[test]
fn a_retry_that_works_after_the_user_left_for_another_server_is_ignored() {
    let mut server = TestServer::start();
    let token = server.register("小明", &server.setup_code);
    server.stop();
    let entered = server.runtime.enter();
    let endpoint = server_endpoint(server.addr, &server.identity).unwrap();
    server.runtime.spawn(refuse_all(endpoint));
    drop(entered);
    let way = SlowWay::to(&server);
    let mut storage = server.signed_in(token);
    storage[0].1 = way.addr.to_string();
    let mut app = start(storage);
    app.wait_for_within("text:版本不兼容", WAIT).unwrap();

    server.stop();
    server.serve();
    let way = SlowWay::again(&server, way.addr);
    way.close();
    app.press("role:button[重试]").unwrap();
    app.wait_for("text:正在连接").unwrap();
    app.press("role:button[换个服务器]").unwrap();
    way.open(&mut app);
    app.wait_for("role:button[下一步]").unwrap();
}

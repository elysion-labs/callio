//! What happens at midnight. It changes the clock of the whole process, so it stands alone.

use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use callio_audio_device::fake::FakeBackend;
use callio_client::{Auth, ServerAddress, sign_in};
use callio_server::{Options, Server, Store};
use callio_transport::ServerIdentity;
use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage};
use tokio::runtime::Runtime;

const WAIT: Duration = Duration::from_secs(10);

fn devices() -> &'static Arc<FakeBackend> {
    static DEVICES: OnceLock<Arc<FakeBackend>> = OnceLock::new();
    DEVICES.get_or_init(|| Arc::new(FakeBackend::new(0.0)))
}

#[component]
fn TestApp() -> impl IntoElement {
    nsh_app_callio::app_with(devices().clone())
}

fn is_heard() -> bool {
    devices().played().iter().any(|sample| sample.abs() > 0.02)
}

fn until_heard(heard: bool) {
    let begin = std::time::Instant::now();
    while is_heard() != heard {
        assert!(begin.elapsed() < WAIT, "it is heard: {}", !heard);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Starts a server, signs in and gives what the app keeps of it.
fn signed_in(runtime: &Runtime) -> Vec<(String, String)> {
    let _entered = runtime.enter();
    let identity = ServerIdentity::generate().unwrap();
    let options = Options {
        name: "小屋".to_owned(),
        open: true,
    };
    let store = Arc::new(Store::in_memory().unwrap());
    let any = "127.0.0.1:0".parse().unwrap();
    let server = Server::bind(any, &identity, store, options).unwrap();
    let host = server.local_addr().unwrap().to_string();
    let auth = Auth::Register {
        name: "小明".to_owned(),
        password: "correct horse".to_owned(),
        code: server.setup_code().unwrap().to_owned(),
    };
    runtime.spawn(server.run());
    let fingerprint = identity.fingerprint();
    let address = ServerAddress {
        host: host.clone(),
        fingerprint,
    };
    let answer = sign_in(address, auth).unwrap();
    let token = runtime.block_on(answer).unwrap().unwrap().1;
    let token = token.0.iter().map(|byte| format!("{byte:02x}")).collect();
    [
        ("server", host),
        ("fingerprint", fingerprint.to_string()),
        ("server-name", "小屋".to_owned()),
        ("token", token),
    ]
    .map(|(key, value)| (key.to_owned(), value))
    .to_vec()
}

#[test]
fn the_new_year_begins_with_a_show_that_can_be_skipped_and_seen_again() {
    let runtime = Runtime::new().unwrap();
    let mut config = EngineConfig {
        storage: Some(MemoryStorage::new(signed_in(&runtime))),
        ..EngineConfig::new(Root::of::<TestApp>())
    };
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    nsh_app_callio::pretend_new_year_in(Duration::from_secs(9));
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("text:大厅", WAIT).unwrap();
    app.press("text:大厅").unwrap();
    app.wait_for_within("label:表情", WAIT).unwrap();

    // Nothing tells of it before. What sounds is only the greeting of the room.
    app.press("label:表情").unwrap();
    app.press("text:互动").unwrap();
    app.wait_for("label:小羊冲撞").unwrap();
    assert!(app.screen().id("label:新年").is_err());
    assert!(app.screen().id("text:跳过").is_err());
    until_heard(false);

    // It comes over whatever is open, and leaves that alone.
    app.wait_for_within("text:跳过", WAIT).unwrap();
    until_heard(true);
    app.press("text:跳过").unwrap();
    app.wait_for_gone("text:跳过", WAIT).unwrap();
    until_heard(false);
    app.wait_for("label:小羊冲撞").unwrap();

    app.press("label:关闭").unwrap();
    app.press("label:表情").unwrap();
    app.press("label:新年").unwrap();
    app.wait_for_within("text:跳过", WAIT).unwrap();
    until_heard(true);
    app.press_key("Escape").unwrap();
    app.wait_for_gone("text:跳过", WAIT).unwrap();
    until_heard(false);

    // Left alone, it ends by itself.
    app.press("label:表情").unwrap();
    app.press("label:新年").unwrap();
    app.wait_for_within("text:跳过", WAIT).unwrap();
    app.wait_for_gone("text:跳过", Duration::from_secs(20))
        .unwrap();
}

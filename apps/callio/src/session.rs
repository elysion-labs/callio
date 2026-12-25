//! The state of the app: one call at most, and what the user typed last time.

use std::sync::Arc;

use callio_client::{
    AudioBackend, AudioSelection, Client, ClientConfig, Command, ConnectionState, ErrorCode,
    Failure, Fingerprint, MemberState, Snapshot, VoiceSettings,
};
use nsh_core::{
    LayoutAnimation, LayoutCurve, LayoutTransition, element::SignalEquals, prelude::*,
    storage::Storage,
};
use tokio::sync::watch;

use crate::{
    platform::{self, CallEvent, CallService},
    ui::motion,
};

const DEFAULT_PORT: u16 = 7340;

/// What the user fills in to join.
#[derive(Clone, Copy)]
pub(crate) struct Form {
    pub(crate) server: Signal<String>,
    pub(crate) fingerprint: Signal<String>,
    pub(crate) name: Signal<String>,
    pub(crate) room: Signal<String>,
}

impl Form {
    fn load() -> Self {
        let field = |key: &str| signal(Storage::get_item(key).unwrap_or_default());
        let form = Self {
            server: field("server"),
            fingerprint: field("fingerprint"),
            name: field("name"),
            room: field("room"),
        };
        if form.room.with_untracked(String::is_empty) {
            form.room.set("1".to_owned());
        }
        form
    }

    fn save(&self) {
        for (key, field) in [
            ("server", self.server),
            ("fingerprint", self.fingerprint),
            ("name", self.name),
            ("room", self.room),
        ] {
            // Losing it costs only typing it again.
            let _ = Storage::set_item(key, field.get_untracked().trim());
        }
    }

    /// The client's settings and the room, or what is wrong with the input.
    fn parse(&self) -> Result<(ClientConfig, u32), &'static str> {
        let text = |field: Signal<String>| field.get_untracked().trim().to_owned();
        let mut server = text(self.server);
        if server.is_empty() {
            return Err("请填写服务器地址");
        }
        if !server.contains(':') {
            server = format!("{server}:{DEFAULT_PORT}");
        }
        let fingerprint: Fingerprint = text(self.fingerprint)
            .parse()
            .map_err(|_| "证书指纹不对，应为服务器启动时显示的 64 位十六进制")?;
        let name = text(self.name);
        if name.is_empty() {
            return Err("请填写名字");
        }
        let room = text(self.room).parse().map_err(|_| "房间号应为数字")?;
        let config = ClientConfig {
            server,
            fingerprint,
            name,
            audio: AudioSelection {
                input: Storage::get_item("input"),
                output: Storage::get_item("output"),
            },
            voice: VoiceSettings::default(),
        };
        Ok((config, room))
    }
}

/// A call that runs. Dropping it ends the call.
struct Call {
    client: Client,
    service: CallService,
}

/// The app's state and the only way to change it.
#[derive(Clone, Copy)]
pub(crate) struct Session {
    pub(crate) form: Form,
    audio: Stored<Arc<dyn AudioBackend>>,
    call: Stored<Option<Call>>,
    room: Signal<Option<u32>>,
    updates: Signal<Option<watch::Receiver<Snapshot>>>,
    snapshot: Signal<Snapshot>,
    selection: Signal<AudioSelection>,
    joining: Signal<bool>,
    error: Signal<Option<SharedString>>,
}

impl Session {
    pub(crate) fn new(audio: Arc<dyn AudioBackend>) -> Self {
        let session = Self {
            form: Form::load(),
            audio: stored(audio),
            call: stored(None),
            room: signal(None),
            updates: signal_with(None, SignalEquals::Never),
            snapshot: signal(Snapshot::default()),
            selection: signal(AudioSelection::default()),
            joining: signal(false),
            error: signal(None),
        };
        // A new call reruns the effect, which ends the task of the last one.
        effect(move || {
            let Some(mut updates) = session.updates.get() else {
                return;
            };
            spawn(async move {
                loop {
                    let snapshot = updates.borrow_and_update().clone();
                    session.apply(snapshot);
                    if updates.changed().await.is_err() {
                        return;
                    }
                }
            });
        });
        let (events, mut requests) = tokio::sync::mpsc::unbounded_channel();
        platform::listen(events);
        spawn(async move {
            while let Some(event) = requests.recv().await {
                match event {
                    CallEvent::ToggleMuted => session.toggle_muted(),
                    CallEvent::Leave => session.leave(),
                    CallEvent::Hold(held) => session.command(Command::SetHeld(held)),
                }
            }
        });
        session
    }

    /// Whether a call runs or is being connected.
    pub(crate) fn in_call(&self) -> bool {
        self.room.with(Option::is_some)
    }

    pub(crate) fn room(&self) -> u32 {
        self.room.get().unwrap_or_default()
    }

    /// Waiting for the user's answer about permissions.
    pub(crate) fn joining(&self) -> bool {
        self.joining.get()
    }

    /// Why joining did not work or the call ended.
    pub(crate) fn error(&self) -> Option<SharedString> {
        self.error.get()
    }

    pub(crate) fn snapshot<T>(&self, read: impl FnOnce(&Snapshot) -> T) -> T {
        self.snapshot.with(read)
    }

    /// The members with this client first.
    pub(crate) fn members(&self) -> Vec<(u32, MemberState)> {
        self.snapshot(|s| {
            let mut members: Vec<_> = s.members.iter().map(|(id, m)| (*id, m.clone())).collect();
            members.sort_by_key(|(id, _)| Some(*id) != s.me);
            members
        })
    }

    /// The devices the user chose. `None` follows the system.
    pub(crate) fn selection(&self) -> AudioSelection {
        self.selection.get()
    }

    pub(crate) fn join(&self) {
        if self.joining.get_untracked() || self.room.get_untracked().is_some() {
            return;
        }
        self.form.save();
        let (config, room) = match self.form.parse() {
            Ok(parsed) => parsed,
            Err(message) => return self.error.set(Some(message.into())),
        };
        self.error.set(None);
        self.joining.set(true);
        let session = *self;
        spawn(async move {
            // Without the microphone the user can still listen.
            platform::request_permissions().await;
            session.joining.set(false);
            session.start(config, room);
        });
    }

    fn start(&self, config: ClientConfig, room: u32) {
        self.selection.set(config.audio.clone());
        let client = match Client::start(config, self.audio.with(|audio| Arc::clone(audio))) {
            Ok(client) => client,
            Err(error) => {
                return self
                    .error
                    .set(Some(format!("无法启动通话：{error}").into()));
            }
        };
        client.command(Command::Join(room));
        let updates = client.subscribe();
        let service = CallService::start(room);
        batch(|| {
            self.snapshot.set(Snapshot::default());
            self.call
                .with(|call| *call = Some(Call { client, service }));
            self.room.set(Some(room));
            self.updates.set(Some(updates));
        });
    }

    /// Ends the call.
    pub(crate) fn leave(&self) {
        batch(|| {
            self.updates.set(None);
            self.room.set(None);
        });
        // Ends without waiting for the network.
        drop(self.call.with(Option::take));
    }

    pub(crate) fn toggle_muted(&self) {
        let muted = self.snapshot.with_untracked(|s| s.muted);
        self.command(Command::SetMuted(!muted));
    }

    pub(crate) fn select_input(&self, input: Option<String>) {
        self.select("input", input, |selection| &mut selection.input);
    }

    pub(crate) fn select_output(&self, output: Option<String>) {
        self.select("output", output, |selection| &mut selection.output);
    }

    fn select(
        &self,
        key: &str,
        device: Option<String>,
        field: impl FnOnce(&mut AudioSelection) -> &mut Option<String>,
    ) {
        match &device {
            // Forgetting the choice costs only choosing it again.
            Some(device) => drop(Storage::set_item(key, device.as_str())),
            None => Storage::remove_item(key),
        }
        self.selection
            .update(|selection| *field(selection) = device);
        self.command(Command::SelectAudio(self.selection.get_untracked()));
    }

    fn command(&self, command: Command) {
        self.call.with(|call| {
            if let Some(call) = call {
                call.client.command(command);
            }
        });
    }

    fn apply(&self, next: Snapshot) {
        if let Some(reason) = end_reason(&next) {
            self.error.set(Some(reason.into()));
            self.leave();
            return;
        }
        let moved = self
            .snapshot
            .with_untracked(|s| !s.members.keys().eq(next.members.keys()));
        if moved && !reduce_motion() {
            let transition = LayoutTransition::new(LayoutCurve::EaseInEaseOut, motion::BASE);
            animate_layout(LayoutAnimation::all(transition));
        }
        self.call.with(|call| {
            if let Some(call) = call {
                call.service.show(next.muted, next.held);
            }
        });
        self.snapshot.set(next);
    }
}

/// Why the client cannot stay in the room, in the user's words.
fn end_reason(snapshot: &Snapshot) -> Option<&'static str> {
    let code = match (&snapshot.connection, snapshot.refused) {
        (ConnectionState::Failed(Failure::FingerprintMismatch), _) => {
            return Some("服务器证书与指纹不符。请核对指纹，或联系管理员");
        }
        (ConnectionState::Failed(Failure::Refused(code)), _) => *code,
        (_, Some(code)) => code,
        _ => return None,
    };
    Some(match code {
        ErrorCode::UnsupportedVersion => "版本与服务器不兼容，请更新 Callio",
        ErrorCode::InvalidName => "名字太长，请换一个短些的",
        ErrorCode::RoomFull => "房间已满",
        ErrorCode::UnexpectedMessage => "服务器拒绝了请求，请重试",
    })
}

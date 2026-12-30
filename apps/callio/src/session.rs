//! The state of the app and the only way to change it.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use callio_client::{
    Account, AudioBackend, AudioError, Avatars, BANDS, Bands, Client, ClientConfig, Command,
    ConnectionState, Effect, Emoji, ErrorCode, Invite, Member, Meter, Problem, Role, Room,
    RoomSettings, Secret, Sent, SignInError, SignOut, Snapshot, Source, party,
};
use nsh_core::{
    LayoutAnimation, LayoutCurve, LayoutTransition,
    element::{ImageSrc, SignalEquals, open_url, pick_images, set_clipboard_text},
    geometry::DevicePixels,
    picker::PickRequest,
    prelude::*,
};
use nsh_updater::Available;
use tokio::sync::watch;

use crate::{
    journal::{self, Load},
    new_year::{self, Next},
    pages::acts::{Act, Scene},
    picture,
    platform::{self, CallEvent, CallService},
    preferences::{Hearing, People, Preferences, TalkMode, load_people, save_people},
    setup::{Field, Saved, Setup, ask, explain, refusal},
    ui::{Feel, Icon, enable_haptics, feel, motion},
    updates::{self, Search},
};

/// Where to get the app when it cannot replace itself.
const INCOMPATIBLE: SignInError = SignInError::Refused(ErrorCode::UnsupportedVersion);
const RELEASES: &str = "https://github.com/elysion-labs/callio/releases/latest";
const TOAST_TIME: Duration = Duration::from_millis(2_600);
/// How long it shows who played an effect.
const EFFECT_TIME: Duration = Duration::from_millis(2_000);
/// How long it shows who sent an emoji and whom it hit, in milliseconds.
pub(crate) const ON_AVATAR_MS: f32 = 3_000.0;
/// Often enough for the eye.
const METER_INTERVAL: Duration = Duration::from_millis(50);
/// A held key opens the microphone this fast.
const KEY_INTERVAL: Duration = Duration::from_millis(20);
/// How long a phone may share its sound without playing it to the room.
const UNUSED: Duration = Duration::from_secs(3);
/// How often a running app looks for a newer version.
const UPDATE_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Looking more often than this finds nothing new.
const UPDATE_PAUSE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Welcome,
    FindServer,
    SignIn,
    ChoosePicture,
    CheckSound,
    Rooms,
    Room,
    /// The server speaks another version of the protocol. There is no way to the rooms.
    Incompatible,
}

/// What shows over the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialog {
    Settings,
    /// Someone in the room, by sender.
    Person(u32),
    /// A room to change.
    Room(u32),
    /// Makes a room or opens a private one.
    AddRoom,
    DeleteRoom(u32),
    /// The first invite to this private room, or to the server, with a number over `after`.
    Invite {
        room: Option<u32>,
        after: u64,
    },
    SignOut,
    /// The board of sound effects.
    Effects,
    /// The emoji to send or to throw.
    Emojis,
    /// Starts to play to the room, or sets how loud it is.
    Listen,
    /// Takes someone out of the room, by sender.
    Kick(u32),
    /// Everyone with an account, and the invites that still work.
    People,
    /// One of them, by account, like the next two.
    Account(u32),
    RemoveAccount(u32),
    ResetPassword(u32),
    /// The first password that this account got with a number over `after`.
    NewPassword {
        user: u32,
        after: u64,
    },
    ChangePassword,
    /// What is in the log, before the user gives it to someone.
    ExportLog,
    /// The newer version of the app.
    Update,
    /// What changed in each version.
    Changelog,
}

/// The parts of [`Dialog::Emojis`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shelf {
    /// Those that float away from the user's own avatar.
    Show,
    /// Those that are thrown at someone.
    Throw,
}

/// The parts of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Devices,
    Sound,
    Talk,
    Cues,
    Account,
    Version,
}

/// The show for the new year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Party {
    Ready,
    Runs,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Toast {
    number: u64,
    pub(crate) icon: Icon,
    pub(crate) message: SharedString,
}

/// What shows on someone's avatar for a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnAvatar {
    /// They played it.
    Effect(Effect),
    /// They sent it.
    Emoji(Emoji),
    /// Someone threw it at them.
    Hit(Emoji),
    /// They gave someone a high five.
    HighFive,
}

/// What the user can play to the room.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Playable {
    pub(crate) source: Source,
    pub(crate) name: String,
    pub(crate) icon: Option<ImageSrc>,
    /// Whether it is heard now.
    pub(crate) sounds: bool,
}

/// All of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Playables {
    pub(crate) programs: Vec<Playable>,
    pub(crate) outputs: Vec<Playable>,
}

/// What a running client reports.
struct Reports {
    snapshot: watch::Receiver<Snapshot>,
    avatars: watch::Receiver<Avatars>,
    meter: watch::Receiver<Meter>,
    bands: watch::Receiver<Bands>,
}

#[derive(Clone, Copy)]
pub(crate) struct Session {
    pub(crate) setup: Setup,
    pub(crate) tab: Signal<Tab>,
    /// The tab of [`Dialog::People`].
    pub(crate) lists_invites: Signal<bool>,
    /// The root's, for what outlives a page.
    owner: Stored<Owner>,
    audio: Stored<Arc<dyn AudioBackend>>,
    client: Stored<Option<Client>>,
    service: Stored<Option<CallService>>,
    reports: Signal<Option<Reports>>,
    server: Signal<Option<Saved>>,
    snapshot: Signal<Snapshot>,
    pictures: Signal<HashMap<callio_client::AvatarId, ImageSrc>>,
    meter: Signal<Meter>,
    /// How loud the tones are of what someone plays, where it shows.
    bands: Signal<Bands>,
    /// This device can play to the room.
    can_play: Signal<bool>,
    /// The system lets this phone play its sound to the room.
    shares: Signal<bool>,
    /// What the user plays to the room, or did last.
    source: Signal<Option<Source>>,
    /// The end of what the user plays needs no message.
    ends_playing: Stored<bool>,
    pub(crate) preferences: Signal<Preferences>,
    people: Signal<People>,
    page: Signal<Page>,
    /// Stays set while the dialog closes, so its content does not vanish first.
    dialog: Signal<Option<Dialog>>,
    dialog_open: Signal<bool>,
    /// Dialogs to go back to.
    behind: Stored<Vec<Dialog>>,
    /// What people did just now, by sender, with the numbers of the events.
    on_avatars: Signal<BTreeMap<u32, (u64, OnAvatar)>>,
    /// Where the avatars in the room are, by sender.
    avatars: Stored<HashMap<u32, ElementRef>>,
    stage: Stored<Option<ElementRef>>,
    /// What moves on the stage.
    scenes: Signal<Vec<Scene>>,
    pub(crate) shelf: Signal<Shelf>,
    /// What the next presses on people throw at them.
    in_hand: Signal<Option<Emoji>>,
    /// Whether the show for the new year is ready to begin, or runs.
    party: Signal<Option<Party>>,
    /// Counts the shows.
    parties: Stored<u64>,
    toast: Signal<Option<Toast>>,
    toast_leaving: Signal<bool>,
    /// Counts the toasts.
    toasts: Stored<u64>,
    /// Whether the user was muted before turning the sound off.
    was_muted: Stored<bool>,
    /// The window is closed, and only the icon beside the clock is left.
    pub(crate) window_hidden: Signal<bool>,
    /// An invite to a private room was sent. Its answer has a number over this.
    opening: Signal<Option<u64>>,
    /// The same for a new invite and for a new password. One at a time, so that nobody
    /// gets what was meant for someone else.
    inviting: Stored<Option<u64>>,
    resetting: Stored<Option<u64>>,
    /// The account on the server of [`Page::Incompatible`], if there is one already.
    waiting: Stored<Option<Saved>>,
    /// A newer version of the app.
    update: Signal<Option<Available>>,
    /// Whether that is known.
    search: Signal<Search>,
    /// How much of it has arrived, from 0 to 1, while it comes in.
    downloaded: Signal<Option<f32>>,
    /// The package, once it is here.
    package: Stored<Option<PathBuf>>,
    /// When the app last looked for a newer version.
    looked: Stored<Option<Instant>>,
}

/// Whether there is nothing to choose from: Android gives the sound of all apps at once.
pub(crate) fn plays_all_at_once() -> bool {
    os() == nsh_core::platform::Os::Android
}

impl Session {
    pub(crate) fn new(audio: Arc<dyn AudioBackend>) -> Self {
        let session = Self {
            setup: Setup::new(),
            tab: signal(Tab::Devices),
            lists_invites: signal(false),
            owner: stored(Owner::current()),
            audio: stored(audio),
            client: stored(None),
            service: stored(None),
            reports: signal_with(None, SignalEquals::Never),
            server: signal_with(None, SignalEquals::Never),
            snapshot: signal(Snapshot::default()),
            pictures: signal(HashMap::new()),
            meter: signal(Meter::default()),
            bands: signal([0.0; BANDS]),
            can_play: signal(false),
            shares: signal(false),
            source: signal(None),
            ends_playing: stored(false),
            preferences: signal(Preferences::load()),
            people: signal(load_people()),
            page: signal(Page::Welcome),
            dialog: signal(None),
            dialog_open: signal(false),
            behind: stored(Vec::new()),
            on_avatars: signal(BTreeMap::new()),
            avatars: stored(HashMap::new()),
            stage: stored(None),
            scenes: signal(Vec::new()),
            shelf: signal(Shelf::Show),
            in_hand: signal(None),
            party: signal(None),
            parties: stored(0),
            toast: signal(None),
            toast_leaving: signal(false),
            toasts: stored(0),
            was_muted: stored(false),
            window_hidden: signal(false),
            opening: signal(None),
            inviting: stored(None),
            resetting: stored(None),
            waiting: stored(None),
            update: signal(None),
            search: signal(Search::Never),
            downloaded: signal(None),
            package: stored(None),
            looked: stored(None),
        };
        enable_haptics(session.preferences.with_untracked(|p| p.haptics));
        session.follow_client();
        session.follow_talk_key();
        session.follow_system();
        session.follow_load();
        session.wait_for_new_year();
        session.look_for_update();
        set_interval(UPDATE_INTERVAL, move || session.look_for_update());
        session.follow_settings();
        session.follow_player();
        if let Some(saved) = Saved::load()
            && session.start(saved)
        {
            session.page.set(Page::Rooms);
        }
        session
    }

    /// Takes over what the client reports. A new client reruns the effect, which ends
    /// the tasks of the last one.
    fn follow_client(self) {
        effect(move || {
            let reports = self.reports.with(|reports| {
                reports.as_ref().map(|r| {
                    (
                        r.snapshot.clone(),
                        r.avatars.clone(),
                        r.meter.clone(),
                        r.bands.clone(),
                    )
                })
            });
            let Some((mut snapshots, mut avatars, meters, mut bands)) = reports else {
                return;
            };
            spawn(async move {
                loop {
                    let snapshot = snapshots.borrow_and_update().clone();
                    self.apply(snapshot);
                    if snapshots.changed().await.is_err() {
                        return;
                    }
                }
            });
            spawn(async move {
                while avatars.changed().await.is_ok() {
                    let avatars = avatars.borrow_and_update().clone();
                    self.pictures.update(|pictures| {
                        pictures.retain(|id, _| avatars.contains_key(id));
                        for (id, jpeg) in avatars.iter() {
                            pictures.entry(*id).or_insert_with(|| picture::source(jpeg));
                        }
                    });
                }
            });
            spawn(async move {
                while bands.changed().await.is_ok() {
                    let bands = *bands.borrow_and_update();
                    self.bands.set(bands);
                }
            });
            set_interval(METER_INTERVAL, move || {
                let meter = *meters.borrow();
                if self.meter.get_untracked() != meter {
                    self.meter.set(meter);
                }
            });
        });
    }

    /// Outside a call, runs the microphone only where a meter shows, and the output where
    /// sounds can be tried.
    fn follow_settings(self) {
        let needed = computed(move || {
            if self.window_hidden.get() {
                return (false, false);
            }
            if self.page.get() == Page::CheckSound {
                return (true, self.party.get().is_some());
            }
            let shown = self.dialog_open.get() && self.dialog.get() == Some(Dialog::Settings);
            let tab = shown.then(|| self.tab.get());
            let measures = match tab {
                Some(Tab::Devices) => true,
                Some(Tab::Talk) => self.preferences.with(|p| p.talk == TalkMode::Voice),
                _ => false,
            };
            let previews = tab == Some(Tab::Cues) || self.party.get().is_some();
            (measures, previews)
        });
        effect(move || {
            let (measures, previews) = needed.get();
            // A new client starts with neither.
            self.reports.with(|_| ());
            // What begins comes first, or the devices would close in between.
            if previews {
                self.command(Command::SetPreviewing(true));
            }
            self.command(Command::SetMonitoring(measures));
            if !previews {
                self.command(Command::SetPreviewing(false));
            }
        });
    }

    /// Celebrates the new year when it begins while the app runs.
    fn wait_for_new_year(self) {
        spawn(async move {
            let mut waited = false;
            let left = loop {
                match new_year::next(waited) {
                    Next::Look(after) => timer(after).await,
                    Next::Prepare(left) => break left,
                    Next::Nothing => return,
                }
                waited = true;
            };
            self.celebrate(left).await;
        });
    }

    /// Shows it again to the user alone.
    pub(crate) fn celebrate_again(&self) {
        let session = *self;
        session.close();
        if session.party.get_untracked().is_none() {
            session
                .owner
                .get()
                .run(|| drop(spawn(session.celebrate(Duration::ZERO))));
        }
    }

    /// Prepares the show, which begins after `left`.
    async fn celebrate(self, left: Duration) {
        let begin = Instant::now() + left;
        self.party.set(Some(Party::Ready));
        let samples = background(async { party::samples() }).await;
        timer(begin.saturating_duration_since(Instant::now())).await;
        // Only the call goes on while the window is closed.
        let hidden = self.window_hidden.get_untracked();
        if let Ok(samples) = samples
            && !(hidden && self.snapshot.with_untracked(|s| s.room.is_none()))
        {
            self.command(Command::PlayHere(samples));
        }
        if hidden {
            return self.party.set(None);
        }
        let number = self.parties.with(|count| {
            *count += 1;
            *count
        });
        self.party.set(Some(Party::Runs));
        timer(Duration::from_secs_f32(party::LENGTH)).await;
        if self.parties.get() == number && self.celebrates() {
            self.party.set(None);
        }
    }

    /// Whether the show runs.
    pub(crate) fn celebrates(&self) -> bool {
        self.party.get() == Some(Party::Runs)
    }

    pub(crate) fn end_celebration(&self) {
        // One that begins next is another one.
        self.parties.with(|count| *count += 1);
        self.command(Command::PlayHere(Vec::new()));
        self.party.set(None);
    }

    /// Finds out whether this device can play to the room, and measures what is played
    /// where the user sees it.
    fn follow_player(self) {
        let audio = self.audio.with(|audio| Arc::clone(audio));
        spawn(async move {
            let can_play = background(async move { audio.can_listen() }).await;
            self.can_play.set(can_play.unwrap_or_default());
        });
        let watched = computed(move || {
            if self.window_hidden.get() {
                return false;
            }
            self.page.get() == Page::Room && self.player().is_some() && !reduce_motion()
        });
        effect(move || {
            // A new client does not measure.
            self.reports.with(|_| ());
            self.command(Command::SetWatching(watched.get()));
        });
    }

    /// Watches the key that opens the microphone, while it is needed.
    fn follow_talk_key(self) {
        let key = computed(move || {
            let watched = self
                .preferences
                .with(|p| (p.talk == TalkMode::Push).then_some(p.key));
            watched.filter(|_| self.snapshot.with(|s| s.room.is_some()))
        });
        effect(move || {
            let held = stored(false);
            self.command(Command::SetPushed(false));
            if let Some(key) = key.get() {
                set_interval(KEY_INTERVAL, move || {
                    let now = platform::held(key);
                    if held.replace(now) != now {
                        self.command(Command::SetPushed(now));
                    }
                });
            }
        });
    }

    /// Writes the log, if the user lets it: measures the app while a call runs, and notes
    /// what the system does.
    fn follow_load(self) {
        let writes = computed(move || self.preferences.with(|p| p.log));
        effect(move || journal::allow(writes.get()));
        let changes = computed(move || (lifecycle(), network()));
        effect(move || {
            let (lifecycle, network) = changes.get();
            if writes.get() {
                journal::write_state("changed", lifecycle, network);
            }
        });
        let calls = computed(move || self.snapshot.with(|s| s.room.is_some()));
        effect(move || {
            if writes.get() && calls.get() {
                let load = stored(Load::new());
                set_interval(Load::TURN, move || {
                    let lifecycle = untracked(lifecycle);
                    load.with(|load| load.turn(lifecycle, || self.shows()));
                });
            }
        });
    }

    /// What is on the screen, for the log. The numbers of people and rooms stay out.
    fn shows(self) -> String {
        untracked(|| {
            let page = format!("{:?}", self.page.get());
            let dialog = self.dialog.get().filter(|_| self.dialog_open.get());
            let dialog = dialog.map(|dialog| format!("{dialog:?}"));
            let dialog = dialog.as_deref().and_then(|d| d.split([' ', '(']).next());
            let mut shows = page;
            for more in [
                dialog,
                self.window_hidden.get().then_some("window hidden"),
                self.player().is_some().then_some("music"),
                (!self.scenes.with(Vec::is_empty)).then_some("emoji fly"),
            ]
            .into_iter()
            .flatten()
            {
                shows.push_str(", ");
                shows.push_str(more);
            }
            shows
        })
    }

    /// Obeys the notification and the system.
    fn follow_system(self) {
        let (events, mut requests) = tokio::sync::mpsc::unbounded_channel();
        platform::listen(events);
        self.unshare_when_unused();
        spawn(async move {
            while let Some(event) = requests.recv().await {
                match event {
                    CallEvent::ToggleMuted => self.toggle_muted(),
                    CallEvent::Leave => self.leave(),
                    CallEvent::Hold(held) => self.command(Command::SetHeld(held)),
                    CallEvent::State => {
                        let (lifecycle, network) = untracked(|| (lifecycle(), network()));
                        journal::write_state("system", lifecycle, network);
                    }
                }
            }
        });
    }

    // What the pages read.

    pub(crate) fn page(&self) -> Page {
        self.page.get()
    }

    pub(crate) fn snapshot<T>(&self, read: impl FnOnce(&Snapshot) -> T) -> T {
        self.snapshot.with(read)
    }

    /// The microphone, where [`Command::SetMonitoring`] is on.
    pub(crate) fn meter(&self) -> Meter {
        self.meter.get()
    }

    pub(crate) fn preferences<T>(&self, read: impl FnOnce(&Preferences) -> T) -> T {
        self.preferences.with(read)
    }

    pub(crate) fn server_name(&self) -> String {
        self.server
            .with(|saved| saved.as_ref().map(|s| s.name.clone()).unwrap_or_default())
    }

    pub(crate) fn role(&self) -> Role {
        self.snapshot(|s| s.account.as_ref().map(|account| account.role))
            .unwrap_or_default()
    }

    /// Whether the user may manage people of this role.
    pub(crate) fn outranks(&self, role: Role) -> bool {
        let mine = self.role();
        mine.manages() && mine > role
    }

    /// Whether the server manages accounts. Tells the user when it does not: an old one
    /// would end the connection.
    fn manages_accounts(&self) -> bool {
        let known = self
            .snapshot
            .with_untracked(|s| s.server_version.is_some() || s.account.is_none());
        if !known {
            self.say(Icon::Warning, "服务器版本太旧，请先更新服务器");
        }
        known
    }

    /// Someone in the list of [`Dialog::People`].
    pub(crate) fn account_of(&self, user: u32) -> Option<Account> {
        self.snapshot(|s| {
            let mut people = s.people.iter().flatten();
            let person = people.find(|person| person.account.user == user);
            person.map(|person| person.account.clone())
        })
    }

    pub(crate) fn room_name(&self, room: u32) -> Option<String> {
        self.snapshot(|s| {
            let mut rooms = s.rooms.iter();
            let room = rooms.find(|entry| entry.id == room);
            room.map(|room| room.settings.name.clone())
        })
    }

    /// The room the user is in or enters.
    pub(crate) fn current_room(&self) -> Option<Room> {
        self.snapshot(|s| s.current().cloned())
    }

    /// Who is in that room, the user first.
    pub(crate) fn members(&self) -> Vec<Member> {
        let mut members = self.current_room().map(|r| r.members).unwrap_or_default();
        let me = self.snapshot(|s| s.me);
        members.sort_by_key(|member| Some(member.sender) != me);
        members
    }

    /// Who plays to the room, by sender.
    pub(crate) fn player(&self) -> Option<u32> {
        self.snapshot(|s| s.player.filter(|_| s.room.is_some()))
    }

    /// Whether the user plays to the room.
    pub(crate) fn plays_to_room(&self) -> bool {
        self.snapshot(|s| s.player.is_some() && s.player == s.me)
    }

    /// Says who plays to the room, and what.
    pub(crate) fn who_plays(&self) -> Option<String> {
        let title = self.snapshot(|s| s.title.clone());
        let title = title.map_or_else(String::new, |title| format!(" {title}"));
        if self.plays_to_room() {
            return Some(format!("你正在播放{title}"));
        }
        let player = self.person(self.player()?)?;
        Some(format!("{} 正在播放{title}", player.account.name))
    }

    /// Whether the user can play to the room from this device.
    pub(crate) fn can_play(&self) -> bool {
        self.can_play.get() && self.snapshot(|s| s.music)
    }

    pub(crate) fn bands(&self) -> Bands {
        self.bands.get()
    }

    /// Someone in any room.
    pub(crate) fn person(&self, sender: u32) -> Option<Member> {
        self.snapshot(|s| find(s, sender).cloned())
    }

    pub(crate) fn picture(&self, id: Option<callio_client::AvatarId>) -> Option<ImageSrc> {
        self.pictures.with(|pictures| pictures.get(&id?).cloned())
    }

    pub(crate) fn hearing(&self, user: u32) -> Hearing {
        self.people
            .with(|people| people.get(&user).copied().unwrap_or_default())
    }

    pub(crate) fn dialog(&self) -> Option<Dialog> {
        self.dialog.get()
    }

    pub(crate) fn dialog_open(&self) -> bool {
        self.dialog_open.get()
    }

    /// What someone played or sent just now, and the number of that event.
    pub(crate) fn on_avatar(&self, sender: u32) -> Option<(u64, OnAvatar)> {
        self.on_avatars.with(|all| all.get(&sender).copied())
    }

    /// Whether anyone played it just now.
    pub(crate) fn plays(&self, effect: Effect) -> bool {
        self.on_avatars.with(|all| {
            let mut all = all.values();
            all.any(|(_, shown)| *shown == OnAvatar::Effect(effect))
        })
    }

    pub(crate) fn scenes(&self) -> Vec<Scene> {
        self.scenes.get()
    }

    pub(crate) fn in_hand(&self) -> Option<Emoji> {
        self.in_hand.get()
    }

    pub(crate) fn toast(&self) -> Option<Toast> {
        self.toast.get()
    }

    pub(crate) fn toast_leaving(&self) -> bool {
        self.toast_leaving.get()
    }

    /// The link that [`Dialog::Invite`] waits for.
    pub(crate) fn invite_after(&self, room: Option<u32>, after: u64) -> Option<String> {
        self.snapshot(|s| {
            let invite = s.invite.as_ref();
            let invite = invite.filter(|i| i.number > after && i.value.room == room);
            invite.map(|invite| invite.value.link.to_string())
        })
    }

    /// The password that [`Dialog::NewPassword`] waits for.
    pub(crate) fn password_after(&self, user: u32, after: u64) -> Option<String> {
        self.snapshot(|s| {
            let reset = s.new_password.as_ref();
            let reset = reset.filter(|r| r.number > after && r.value.user == user);
            reset.map(|reset| reset.value.password.0.clone())
        })
    }

    /// Whether an earlier request still waits for its answer. Tells the user when it does.
    fn still_waits(&self, asked: Stored<Option<u64>>) -> bool {
        let waits = asked.with(|asked| asked.is_some());
        if waits {
            self.say(Icon::Warning, "上一次还没有完成，请稍后再试");
        }
        waits
    }

    // Moving around.

    pub(crate) fn show(&self, page: Page) {
        // Nothing that the user went away from may bring them back.
        self.setup.abandon();
        self.setup.clear_problem();
        self.page.set(page);
        self.put_down();
    }

    /// The Android back button. `false` leaves the app.
    pub(crate) fn go_back(&self) -> bool {
        if self.in_hand.get_untracked().is_some() {
            self.put_down();
            return true;
        }
        let page = match self.page.get_untracked() {
            Page::FindServer => Page::Welcome,
            Page::SignIn | Page::Incompatible => Page::FindServer,
            Page::ChoosePicture => Page::CheckSound,
            Page::Room | Page::CheckSound => Page::Rooms,
            Page::Welcome | Page::Rooms => return false,
        };
        self.show(page);
        true
    }

    pub(crate) fn open(&self, dialog: Dialog) {
        if self.dialog_open.get_untracked()
            && let Some(current) = self.dialog.get_untracked()
        {
            self.behind.with(|behind| behind.push(current));
        }
        batch(|| {
            self.dialog.set(Some(dialog));
            self.dialog_open.set(true);
        });
    }

    /// Closes the dialog, or goes back to the one that opened it.
    pub(crate) fn close(&self) {
        self.opening.set(None);
        match self.behind.with(Vec::pop) {
            Some(dialog) => self.dialog.set(Some(dialog)),
            None => self.dialog_open.set(false),
        }
    }

    fn close_all(&self) {
        self.opening.set(None);
        self.behind.with(Vec::clear);
        self.dialog_open.set(false);
    }

    pub(crate) fn say(&self, icon: Icon, message: impl Into<SharedString>) {
        if matches!(icon, Icon::Alert | Icon::Warning) {
            feel(Feel::Refused);
        }
        let session = *self;
        let number = self.toasts.with(|count| {
            *count += 1;
            *count
        });
        batch(|| {
            self.toast_leaving.set(false);
            self.toast.set(Some(Toast {
                number,
                icon,
                message: message.into(),
            }));
        });
        let shown = move || {
            session
                .toast
                .with_untracked(|toast| toast.as_ref().is_some_and(|t| t.number == number))
        };
        self.owner.get().run(|| {
            set_timeout(TOAST_TIME, move || {
                if shown() {
                    session.toast_leaving.set(true);
                }
            });
            let gone = TOAST_TIME + Duration::from_secs_f32(motion::FAST / 1_000.0);
            set_timeout(gone, move || {
                if shown() {
                    session.toast.set(None);
                }
            });
        });
    }

    /// Runs a task that goes on when the page that started it is gone.
    fn run(&self, task: impl Future<Output = ()> + 'static) {
        self.owner.get().run(|| drop(spawn(task)));
    }

    // Signing in and out.

    pub(crate) fn find_server(&self) {
        let session = *self;
        if !session.setup.busy.get_untracked() {
            session.run(async move {
                match session.setup.find().await {
                    Ok(()) => session.show(Page::SignIn),
                    Err(Some(INCOMPATIBLE)) => session.wait_for_update(None),
                    Err(_) => {}
                }
            });
        }
    }

    /// Keeps the user from the rooms of a server of another version until one of the two
    /// is updated. The account stays, so that nobody has to sign in again.
    fn wait_for_update(&self, account: Option<Saved>) {
        self.waiting.replace(account);
        self.show(Page::Incompatible);
        self.look_for_update();
    }

    /// Asks the server of [`Page::Incompatible`] again.
    pub(crate) fn retry(&self) {
        let session = *self;
        if session.setup.busy.get_untracked() {
            return;
        }
        let Some(saved) = session.waiting.get() else {
            return session.find_server();
        };
        let attempt = session.setup.begin();
        session.run(async move {
            let answer = ask(&saved.server).await;
            if !session.setup.finish(attempt) {
                return;
            }
            match answer {
                Ok(_) => {
                    if session.start(saved) {
                        session.show(Page::Rooms);
                    }
                }
                Err(INCOMPATIBLE) => {
                    session.say(Icon::Warning, "版本还是不兼容");
                    session.look_for_update();
                }
                Err(error) => session.say(Icon::Warning, explain(error)),
            }
        });
    }

    pub(crate) fn sign_in(&self) {
        let session = *self;
        if session.setup.busy.get_untracked() {
            return;
        }
        session.run(async move {
            let Some((attempt, saved, account)) = session.setup.enter().await else {
                return;
            };
            // Without the microphone the user can still listen.
            platform::request_permissions().await;
            if !session.setup.finish(attempt) {
                return;
            }
            let last = Saved::last_server();
            session.setup.keep(&saved);
            if last != Some(saved.server.fingerprint) {
                // Other people have these numbers on another server.
                session.people.set(People::default());
                save_people(&People::default());
            }
            if session.start(saved) {
                session.show(if account.avatar.is_none() {
                    Page::ChoosePicture
                } else {
                    Page::CheckSound
                });
            }
        });
    }

    fn start(&self, saved: Saved) -> bool {
        let (audio, voice) = self.preferences.with_untracked(|p| (p.audio(), p.voice()));
        let config = ClientConfig {
            server: saved.server.clone(),
            token: saved.token,
            audio,
            voice,
            volumes: self.people.with_untracked(|people| {
                let people = people.iter();
                people.map(|(id, h)| (*id, h.effective())).collect()
            }),
        };
        let client = match Client::start(config, self.audio.with(|audio| Arc::clone(audio))) {
            Ok(client) => client,
            Err(error) => {
                self.setup.report(Field::Form, format!("无法启动：{error}"));
                return false;
            }
        };
        let reports = Reports {
            snapshot: client.subscribe(),
            avatars: client.avatars(),
            meter: client.meter(),
            bands: client.bands(),
        };
        batch(|| {
            self.snapshot.set(Snapshot::default());
            self.server.set(Some(saved));
            self.client.replace(Some(client));
            self.reports.set(Some(reports));
        });
        true
    }

    fn stop(&self) {
        batch(|| {
            self.close_all();
            self.reports.set(None);
            self.pictures.set(HashMap::new());
            self.snapshot.set(Snapshot::default());
        });
        self.inviting.replace(None);
        self.resetting.replace(None);
        self.service.replace(None);
        // Ends without waiting for the network.
        self.client.replace(None);
    }

    pub(crate) fn sign_out(&self) {
        let session = *self;
        // This device forgets the token whatever the server answers.
        Saved::forget();
        let signing_out = session.client.replace(None).map(Client::sign_out);
        session.stop();
        session.setup.registering.set(false);
        session.show(Page::Welcome);
        let Some(signing_out) = signing_out else {
            return;
        };
        session.run(async move {
            if signing_out.await == SignOut::Unconfirmed {
                session.say(
                    Icon::Warning,
                    "这台设备已退出，但服务器没有确认。重新登录并修改密码，可以让旧登录失效",
                );
            }
        });
    }

    // The call.

    pub(crate) fn enter(&self, room: u32) {
        let (current, online, name) = self.snapshot.with_untracked(|s| {
            let entry = s.rooms.iter().find(|entry| entry.id == room);
            (
                s.room,
                s.connection == ConnectionState::Online,
                entry.map(|entry| {
                    let full = entry.members.len() >= usize::from(entry.settings.capacity);
                    (entry.settings.name.clone(), full)
                }),
            )
        });
        let Some((name, full)) = name else { return };
        if current == Some(room) {
            return self.show(Page::Room);
        }
        if !online {
            return self.say(Icon::Warning, "正在重连，请稍后再试");
        }
        if full {
            return self.say(Icon::Warning, format!("“{name}”已满"));
        }
        let session = *self;
        session.run(async move {
            // Without the microphone the user can still listen.
            platform::request_permissions().await;
            session.command(Command::Join(room));
            session.service.with(|service| {
                service.get_or_insert_with(|| CallService::start(&name));
            });
            session.show(Page::Room);
        });
    }

    pub(crate) fn leave(&self) {
        self.command(Command::Leave);
        feel(Feel::Strong);
        // It ends with the service.
        self.shares.set(false);
        self.service.replace(None);
        if self.page.get_untracked() == Page::Room {
            self.show(Page::Rooms);
        }
    }

    pub(crate) fn toggle_muted(&self) {
        let (muted, deafened) = self.snapshot.with_untracked(|s| (s.muted, s.deafened));
        self.command(Command::SetMuted(!muted));
        feel(Feel::Strong);
        if muted && deafened {
            // Nobody talks without hearing the answer.
            self.command(Command::SetDeafened(false));
        }
    }

    pub(crate) fn toggle_deafened(&self) {
        let (muted, deafened) = self.snapshot.with_untracked(|s| (s.muted, s.deafened));
        if deafened {
            self.command(Command::SetMuted(self.was_muted.get()));
        } else {
            self.was_muted.replace(muted);
            self.command(Command::SetMuted(true));
        }
        self.command(Command::SetDeafened(!deafened));
        feel(Feel::Strong);
    }

    pub(crate) fn hear(&self, user: u32, change: impl FnOnce(&mut Hearing)) {
        let mut hearing = untracked(|| self.hearing(user));
        change(&mut hearing);
        self.people.update(|people| {
            if hearing == Hearing::default() {
                people.remove(&user);
            } else {
                people.insert(user, hearing);
            }
        });
        self.people.with_untracked(save_people);
        let volume = hearing.effective();
        self.command(Command::SetVolume { user, volume });
    }

    /// What can be played to the room, what is heard first.
    pub(crate) async fn playables(&self) -> Playables {
        let audio = self.audio.with(|audio| Arc::clone(audio));
        let sources = background(async move {
            let sources = audio.sources()?;
            // The icons take their time.
            let programs = sources.programs.into_iter().map(|program| {
                let icon = program.icon.and_then(picture::program_icon);
                (program.id, program.name, icon, program.sounds)
            });
            Ok::<_, AudioError>((programs.collect::<Vec<_>>(), sources.outputs))
        });
        let (programs, outputs) = match sources.await {
            Ok(Ok(sources)) => sources,
            Ok(Err(error)) => {
                tracing::warn!("nothing can be listed to play: {error}");
                Default::default()
            }
            Err(_) => Default::default(),
        };
        let programs = programs.into_iter();
        let names = short_names(outputs.iter().map(|output| output.device.name.as_str()));
        let outputs = outputs.into_iter().zip(names);
        Playables {
            programs: programs
                .map(|(id, name, icon, sounds)| Playable {
                    source: Source::Program(id),
                    name,
                    icon: icon.map(ImageSrc::from),
                    sounds,
                })
                .collect(),
            outputs: outputs
                .map(|(output, name)| Playable {
                    source: Source::Output(output.device.id),
                    name,
                    icon: None,
                    sounds: output.sounds,
                })
                .collect(),
        }
    }

    /// What the user plays to the room.
    pub(crate) fn source(&self) -> Option<Source> {
        self.source.get().filter(|_| self.plays_to_room())
    }

    /// Plays something to the room, or something else than before.
    pub(crate) fn play(&self, playable: Playable) {
        let Playable { source, name, .. } = playable;
        self.source.set(Some(source.clone()));
        // The names of the user's devices say nothing to the others.
        let title = matches!(source, Source::Program(_)).then_some(name);
        self.command(Command::Play { source, title });
    }

    /// Opens what there is to do about listening together. A phone has only one thing to
    /// play, and the system asks before it does.
    pub(crate) fn listen(&self) {
        if !plays_all_at_once() || untracked(|| self.player()).is_some() {
            return self.open(Dialog::Listen);
        }
        let session = *self;
        // What is left of the last time must not end what begins now.
        session.unshare();
        let room = move || untracked(|| session.snapshot(|s| s.room));
        let asked_in = room();
        session.run(async move {
            if !platform::share_sound().await {
                return;
            }
            session.shares.set(true);
            if room() != asked_in {
                // The user agreed to play to another room, or was taken out of it.
                return session.unshare();
            }
            let source = Source::Everything;
            session.source.set(Some(source.clone()));
            session.command(Command::Play {
                source,
                title: None,
            });
        });
    }

    /// Gives the system's permission back once nothing is played with it.
    fn unshare_when_unused(self) {
        let unused = move || {
            let online = self.snapshot(|s| s.connection == ConnectionState::Online);
            self.shares.get() && online && !self.plays_to_room()
        };
        let unused = computed(unused);
        effect(move || {
            if unused.get() {
                // The server takes a moment to agree, also after a lost connection.
                set_timeout(UNUSED, move || {
                    if unused.get_untracked() {
                        self.unshare();
                    }
                });
            }
        });
    }

    fn unshare(&self) {
        if self.shares.get_untracked() {
            self.shares.set(false);
            platform::unshare_sound();
        }
    }

    /// Stops what the user or, for a manager, someone else plays.
    pub(crate) fn stop_playing(&self) {
        if let Some(player) = untracked(|| self.player()) {
            self.ends_playing.replace(true);
            self.command(Command::StopPlaying(player));
            if untracked(|| self.plays_to_room()) {
                self.unshare();
            }
            feel(Feel::Strong);
        }
        self.close();
    }

    pub(crate) fn play_effect(&self, effect: Effect) {
        self.command(Command::PlayEffect(effect));
    }

    pub(crate) fn send_emoji(&self, emoji: Emoji) {
        self.command(Command::SendEmoji(emoji));
        self.close();
    }

    /// Lets the next presses on people throw it.
    pub(crate) fn take(&self, emoji: Emoji) {
        self.close();
        if self.can_throw() {
            let alone = untracked(|| self.current_room()).is_none_or(|r| r.members.len() < 2);
            if alone {
                self.say(Icon::Members, "房间里还没有别人");
            } else {
                self.in_hand.set(Some(emoji));
            }
        }
    }

    pub(crate) fn put_down(&self) {
        self.in_hand.set(None);
    }

    /// Throws it at someone else in the room.
    pub(crate) fn throw(&self, to: u32, emoji: Emoji) {
        if self.can_throw() {
            self.command(Command::Throw { to, emoji });
        }
    }

    /// Whether the server passes on what is thrown. Tells the user when it does not.
    fn can_throw(&self) -> bool {
        let (throws, online) = self
            .snapshot
            .with_untracked(|s| (s.throws, s.connection == ConnectionState::Online));
        if !throws {
            let problem = if online {
                "服务器版本太旧，请先更新服务器"
            } else {
                "没有连接到服务器，请稍后再试"
            };
            self.say(Icon::Warning, problem);
        }
        throws
    }

    /// Remembers where the avatar of `sender` is, while the caller's owner lives.
    pub(crate) fn set_avatar(&self, sender: u32, place: ElementRef) {
        let avatars = self.avatars;
        avatars.with(|all| all.insert(sender, place));
        cleanup(move || {
            avatars.with(|all| {
                // The next page may have come before this one went.
                if all.get(&sender) == Some(&place) {
                    all.remove(&sender);
                }
            });
        });
    }

    pub(crate) fn set_stage(&self, place: ElementRef) {
        self.stage.replace(Some(place));
    }

    /// Shows what someone sent, and whom it hits when it does.
    fn perform(&self, number: u64, sent: Sent) {
        let Sent {
            from, to, emoji, ..
        } = sent;
        let Some(to) = to else {
            self.play_scene(number, Act::Rise(emoji), from, from);
            return self.put_on_avatar(from, number, OnAvatar::Emoji(emoji));
        };
        let act = if sent.high_five {
            Act::HighFive
        } else {
            Act::Throw(emoji)
        };
        self.play_scene(number, act, from, to);
        let session = *self;
        self.owner.get().run(|| {
            set_timeout(Emoji::FLIGHT, move || {
                let me = session.snapshot.with_untracked(|s| s.me);
                if sent.high_five {
                    session.put_on_avatar(from, number, OnAvatar::HighFive);
                }
                let hit = if sent.high_five {
                    OnAvatar::HighFive
                } else {
                    OnAvatar::Hit(emoji)
                };
                session.put_on_avatar(to, number, hit);
                if me == Some(to) || (sent.high_five && me == Some(from)) {
                    feel(Feel::Strong);
                }
            });
        });
    }

    /// Plays `act` between two avatars, where both show.
    fn play_scene(&self, number: u64, act: Act, from: u32, to: u32) {
        if reduce_motion() || self.page.get_untracked() != Page::Room {
            return;
        }
        let places = self.avatars.with(|all| {
            let place = |sender| all.get(&sender).copied();
            Some((place(from)?, place(to)?))
        });
        let (Some((from, to)), Some(stage)) = (places, self.stage.get()) else {
            return;
        };
        let (session, scenes) = (*self, self.scenes);
        self.run(async move {
            let Some(corner) = stage.measure().await else {
                return;
            };
            let middle = async |avatar: ElementRef| {
                let avatar = avatar.measure().await?;
                Some((
                    avatar.page.x.0 - corner.page.x.0 + avatar.frame.size.width.0 / 2.0,
                    avatar.page.y.0 - corner.page.y.0 + avatar.frame.size.height.0 / 2.0,
                ))
            };
            let (Some(from), Some(to)) = (middle(from).await, middle(to).await) else {
                return;
            };
            let scene = Scene {
                number,
                act,
                from,
                to,
            };
            scenes.update(|all| all.push(scene));
            let time = Duration::from_secs_f32(scene.time() / 1_000.0);
            session.owner.get().run(|| {
                set_timeout(time + Duration::from_millis(100), move || {
                    scenes.update(|all| all.retain(|scene| scene.number != number));
                });
            });
        });
    }

    /// Shows something on the avatar of `sender` for a while. `number` is its event's.
    fn put_on_avatar(&self, sender: u32, number: u64, shown: OnAvatar) {
        let on_avatars = self.on_avatars;
        on_avatars.update(|all| {
            all.insert(sender, (number, shown));
        });
        let time = match shown {
            OnAvatar::Effect(_) => EFFECT_TIME,
            _ => Duration::from_secs_f32(ON_AVATAR_MS / 1_000.0),
        };
        self.owner.get().run(|| {
            set_timeout(time, move || {
                let last = on_avatars.with_untracked(|all| all.get(&sender).map(|(n, _)| *n));
                if last == Some(number) {
                    on_avatars.update(|all| {
                        all.remove(&sender);
                    });
                }
            });
        });
    }

    pub(crate) fn play_chime(&self) {
        self.command(Command::PlayChime);
    }

    /// Changes the preferences, and the running client with them.
    pub(crate) fn prefer(&self, change: impl FnOnce(&mut Preferences)) {
        let before = self.preferences.get_untracked();
        self.preferences.update(change);
        let after = self.preferences.get_untracked();
        if before == after {
            return;
        }
        after.save();
        enable_haptics(after.haptics);
        if before.audio() != after.audio() {
            self.command(Command::SelectAudio(after.audio()));
        }
        if before.voice() != after.voice() {
            self.command(Command::SetVoice(after.voice()));
        }
    }

    // Rooms and people.

    pub(crate) fn save_room(&self, room: Option<u32>, settings: RoomSettings) {
        self.command(match room {
            Some(room) => Command::EditRoom(room, settings),
            None => Command::CreateRoom(settings),
        });
        self.close();
    }

    pub(crate) fn delete_room(&self, room: u32) {
        self.command(Command::DeleteRoom(room));
        self.close_all();
    }

    pub(crate) fn set_role(&self, user: u32, role: Role) {
        self.command(Command::SetRole(user, role));
    }

    /// Like [`set_role`](Self::set_role), for someone who may be in no room.
    pub(crate) fn set_role_in_list(&self, user: u32, role: Role) {
        self.set_role(user, role);
        self.command(Command::ListPeople);
    }

    pub(crate) fn kick(&self, sender: u32) {
        if !self.manages_accounts() {
            return;
        }
        self.command(Command::Kick(sender));
        self.close_all();
    }

    pub(crate) fn show_people(&self) {
        if !self.manages_accounts() {
            return;
        }
        self.command(Command::ListPeople);
        self.command(Command::ListInvites);
        self.lists_invites.set(false);
        self.open(Dialog::People);
    }

    pub(crate) fn remove_account(&self, user: u32) {
        self.command(Command::RemoveAccount(user));
        // Back to the list: there is nothing more to do about the account.
        self.close();
        self.close();
    }

    /// Resets someone's password and shows the new one.
    pub(crate) fn reset_password(&self, user: u32) {
        if self.still_waits(self.resetting) {
            return;
        }
        let after = self
            .snapshot
            .with_untracked(|s| s.new_password.as_ref().map_or(0, |reset| reset.number));
        batch(|| {
            self.close();
            self.open(Dialog::NewPassword { user, after });
        });
        self.resetting.replace(Some(after));
        self.command(Command::ResetPassword(user));
    }

    pub(crate) fn copy_password(&self, password: String) {
        self.copy(password, "已复制新密码");
    }

    pub(crate) fn change_password(&self, old: Secret, new: Secret) {
        if self.manages_accounts() {
            self.command(Command::ChangePassword { old, new });
        }
    }

    pub(crate) fn revoke_invite(&self, id: u32) {
        self.command(Command::RevokeInvite(id));
    }

    /// Asks for an invite and shows it.
    pub(crate) fn invite(&self, room: Option<u32>) {
        if self.still_waits(self.inviting) {
            return;
        }
        let after = self
            .snapshot
            .with_untracked(|s| s.invite.as_ref().map_or(0, |invite| invite.number));
        let listed =
            self.dialog_open.get_untracked() && self.dialog.get_untracked() == Some(Dialog::People);
        self.open(Dialog::Invite { room, after });
        self.inviting.replace(Some(after));
        self.command(Command::CreateInvite(room));
        if listed {
            self.command(Command::ListInvites);
        }
    }

    pub(crate) fn copy_invite(&self, link: String) {
        self.copy(link, "已复制邀请链接");
    }

    /// Copies what the dialog shows and closes it. It stays when that fails, because nobody
    /// can look the text up later.
    fn copy(&self, text: String, done: &'static str) {
        let session = *self;
        let shown = session.dialog.get_untracked();
        session.run(async move {
            if set_clipboard_text(text).await == ClipboardWrite::Failed {
                return session.say(Icon::Alert, "没有复制成功。请重试，或者选中文字来复制");
            }
            // The user may look at something else by now.
            if session.dialog_open.get_untracked() && session.dialog.get_untracked() == shown {
                session.close();
            }
            session.say(Icon::Copy, done);
        });
    }

    /// Opens a private room with an invite, or tells why that cannot work.
    pub(crate) fn use_invite(&self, typed: &str) -> Result<(), &'static str> {
        let typed = typed.trim();
        let code = match typed.parse::<Invite>() {
            Ok(invite) => {
                let here = self.server.with_untracked(|saved| {
                    let saved = saved.as_ref();
                    saved.is_some_and(|s| s.server.fingerprint == invite.fingerprint)
                });
                if !here {
                    return Err("这个邀请属于另一台服务器");
                }
                invite.code
            }
            Err(_) => typed.to_owned(),
        };
        if code.is_empty() {
            return Err("请粘贴邀请链接");
        }
        if self.opening.get_untracked().is_some() {
            return Ok(());
        }
        let last = self.snapshot.with_untracked(|s| {
            let last = s.invite_used.as_ref();
            last.map_or(0, |last| last.number)
        });
        self.opening.set(Some(last));
        self.command(Command::UseInvite(code));
        Ok(())
    }

    /// Lets the user pick a picture and uses it.
    pub(crate) fn pick_avatar(&self) {
        let session = *self;
        session.run(async move {
            let mut request = PickRequest::default();
            request.max_dimension = Some(DevicePixels(1_024));
            // Nothing picked means that the user changed their mind.
            let Some(file) = pick_images(request).await.into_iter().next() else {
                return;
            };
            let avatar = background(async move { picture::avatar(file.data.bytes()) }).await;
            match avatar {
                Ok(Ok(avatar)) => session.command(Command::SetAvatar(Some(avatar))),
                Ok(Err(error)) => {
                    tracing::warn!("the picture does not decode: {error}");
                    session.say(Icon::Alert, refusal(ErrorCode::InvalidImage));
                }
                Err(error) => tracing::error!("preparing the picture failed: {error}"),
            }
        });
    }

    /// Hands the log to the user, who decides where it goes.
    pub(crate) fn export_log(&self) {
        let session = *self;
        session.run(async move {
            #[cfg(target_os = "android")]
            let place = nsh_core::cache_dir()
                .map(|cache| cache.join("callio-log.txt"))
                .ok_or_else(|| "there is no cache".to_owned());
            #[cfg(not(target_os = "android"))]
            let place = match file_dialog().file_name("callio.log").save_file().await {
                // The user changed their mind.
                Ok(None) => return,
                Ok(Some(place)) => Ok(place),
                Err(error) => Err(error),
            };
            let written = match place {
                Ok(place) => background(async move {
                    let done = journal::export(&place).map(|()| place);
                    done.map_err(|error| error.to_string())
                })
                .await
                .unwrap_or_else(|error| Err(error.to_string())),
                Err(error) => Err(error),
            };
            match written {
                #[cfg(target_os = "android")]
                Ok(place) if !platform::share(&place) => {
                    session.say(Icon::Alert, "日志没有导出");
                }
                #[cfg(target_os = "android")]
                Ok(_) => {}
                #[cfg(not(target_os = "android"))]
                Ok(_) => session.say(Icon::Log, "日志已保存"),
                Err(error) => {
                    tracing::warn!("the log cannot be exported: {error}");
                    session.say(Icon::Alert, "日志没有导出");
                }
            }
        });
    }

    // Updates.

    /// The newer version of the app, if there is one.
    pub(crate) fn update(&self) -> Option<Available> {
        self.update.get()
    }

    /// Whether a newer version would be known.
    pub(crate) fn search(&self) -> Search {
        self.search.get()
    }

    /// How much of the update has arrived, from 0 to 1, while it comes in.
    pub(crate) fn downloaded(&self) -> Option<f32> {
        self.downloaded.get()
    }

    /// Asks GitHub for a newer version. A failure is only for the log: nobody asked.
    pub(crate) fn look_for_update(&self) {
        let session = *self;
        let just_now = |at: &mut Option<Instant>| at.is_some_and(|at| at.elapsed() < UPDATE_PAUSE);
        if session.looked.with(just_now) || !updates::is_packaged() {
            return;
        }
        session.looked.replace(Some(Instant::now()));
        session.search.set(Search::Runs);
        session.run(async move {
            let found = match updates::check().await {
                Ok(found) => found,
                Err(error) => {
                    // The next time that somebody wants to know, it looks again at once.
                    session.looked.replace(None);
                    session.search.set(Search::Failed);
                    return tracing::info!("no answer about updates: {error}");
                }
            };
            session.search.set(Search::Done);
            // Not under a download, which is of the version before.
            if session.downloaded.get_untracked().is_some()
                || session.update.with_untracked(|known| *known == found)
            {
                return;
            }
            session.package.replace(None);
            let version = found.as_ref().map(|found| found.version.clone());
            session.update.set(found);
            // A call is not the time for it. The settings show it too.
            if let Some(version) = version
                && session.snapshot.with_untracked(|s| s.room.is_none())
                // That page tells it in full.
                && session.page.get_untracked() != Page::Incompatible
            {
                session.say(Icon::Update, format!("有新版本 {version}"));
            }
        });
    }

    /// Downloads the newer version and installs it, which ends the app. When the user no
    /// longer waits for it, it is only kept for the next time.
    pub(crate) fn install_update(&self) {
        let session = *self;
        let Some(offer) = session.update.get_untracked() else {
            return;
        };
        if !updates::installs() {
            drop(open_url(RELEASES));
            return;
        }
        if session.downloaded.get_untracked().is_some() {
            return;
        }
        session.downloaded.set(Some(0.0));
        session.run(async move {
            let progress = move |share| session.downloaded.set(Some(share));
            let left = session.package.replace(None);
            let done = match updates::package(left, offer.clone(), progress).await {
                Ok(package) => {
                    session.package.replace(Some(package.clone()));
                    let waits = session.dialog_open.get_untracked()
                        && session.dialog.get_untracked() == Some(Dialog::Update);
                    if !waits {
                        session.downloaded.set(None);
                        return session.say(Icon::Update, "新版本已下载，可以在设置里安装");
                    }
                    session.end_call().await;
                    updates::install(&package, &offer).await
                }
                Err(error) => Err(error),
            };
            session.downloaded.set(None);
            if let Err(error) = done {
                tracing::warn!("the update failed: {error}");
                session.say(Icon::Alert, "更新没有完成，请稍后再试");
            }
        });
    }

    /// Leaves the room, if the user is in one, and waits until nothing is sent any more.
    async fn end_call(&self) {
        if self.snapshot.with_untracked(|s| s.room.is_none()) {
            return;
        }
        self.leave();
        let snapshot = self
            .reports
            .with_untracked(|reports| reports.as_ref().map(|r| r.snapshot.clone()));
        if let Some(mut snapshot) = snapshot {
            // It fails when the client ended, and the call with it.
            let _ = snapshot.wait_for(|s| s.room.is_none()).await;
        }
    }

    pub(crate) fn remove_avatar(&self) {
        self.command(Command::SetAvatar(None));
    }

    fn command(&self, command: Command) {
        self.client.with(|client| {
            if let Some(client) = client {
                client.command(command);
            }
        });
    }

    /// Takes over a new snapshot and follows what it means for the page.
    fn apply(&self, next: Snapshot) {
        if let ConnectionState::Failed(error) = next.connection {
            return self.fail(error);
        }
        let last = self.snapshot.get_untracked();
        if layout(&last) != layout(&next) && !reduce_motion() {
            let transition = LayoutTransition::new(LayoutCurve::EaseInEaseOut, motion::BASE);
            animate_layout(LayoutAnimation::all(transition));
        }
        let problem = next
            .problem
            .as_ref()
            .filter(|p| last.problem.as_ref().is_none_or(|l| l.number < p.number))
            .map(|problem| problem.value);
        let effect = next
            .effect
            .clone()
            .filter(|e| last.effect.as_ref().is_none_or(|l| l.number < e.number));
        let seen = last.emojis.last().map_or(0, |event| event.number);
        let emojis = next.emojis.iter().filter(|event| event.number > seen);
        let emojis: Vec<_> = emojis.map(|e| (e.number, e.value)).collect();
        let password_changed = next.password_changed.as_ref().is_some_and(|c| {
            last.password_changed
                .as_ref()
                .is_none_or(|l| l.number < c.number)
        });
        let unheard = next.muted
            && next
                .unheard
                .as_ref()
                .is_some_and(|u| last.unheard.as_ref().is_none_or(|l| l.number < u.number));
        let left = next.room.is_none() && (last.room.is_some() || problem.is_some());
        let name = next.current().map(|room| room.settings.name.clone());
        self.service.with(|service| match service {
            Some(_) if left => *service = None,
            Some(service) => {
                if let Some(name) = &name {
                    service.show(name, next.muted, next.held);
                }
            }
            None => {}
        });
        let obsolete = match self.dialog.get_untracked() {
            Some(Dialog::Effects | Dialog::Emojis) => next.room.is_none(),
            Some(Dialog::Listen) => {
                next.room.is_none() || (last.player.is_some() && next.player.is_none())
            }
            Some(Dialog::Person(sender) | Dialog::Kick(sender)) => find(&next, sender).is_none(),
            _ => false,
        };
        let dropped = last.connection == ConnectionState::Online
            && next.connection != ConnectionState::Online;
        let ends = problem.is_some() || dropped;
        for (asked, answer) in [
            (self.inviting, next.invite.as_ref().map(|i| i.number)),
            (self.resetting, next.new_password.as_ref().map(|r| r.number)),
        ] {
            if ends || asked.with(|asked| *asked < answer) {
                asked.replace(None);
            }
        }
        let used = next.invite_used.as_ref().filter(|used| {
            let after = self.opening.get_untracked();
            after.is_some_and(|after| used.number > after)
        });
        // The name of the room that it opened, once the room shows.
        let opened = used.and_then(|used| match used.value {
            None => Some(None),
            Some(id) => {
                let room = next.rooms.iter().find(|room| room.id == id);
                room.map(|room| Some(room.settings.name.clone()))
            }
        });
        let played = |s: &Snapshot| s.player.is_some() && s.player == s.me;
        if problem == Some(Problem::NoSource) || (played(&next) && !played(&last)) {
            self.ends_playing.replace(problem.is_some());
        }
        if played(&next) && !played(&last) {
            feel(Feel::Done);
        }
        let stopped = played(&last)
            && !played(&next)
            && next.connection == ConnectionState::Online
            && next.room == last.room
            && !self.ends_playing.get();
        if next.joined && !last.joined {
            feel(Feel::Done);
        }
        self.snapshot.set(next);
        if ends {
            self.opening.set(None);
        }
        match opened {
            Some(Some(name)) => {
                self.close_all();
                feel(Feel::Done);
                self.say(Icon::Lock, format!("可以进入“{name}”了"));
            }
            Some(None) => {
                self.opening.set(None);
                self.say(Icon::Warning, "这个邀请只能用来注册账号");
            }
            None => {}
        }
        if let Some(effect) = effect {
            let shown = OnAvatar::Effect(effect.value.effect);
            self.put_on_avatar(effect.value.sender, effect.number, shown);
        }
        for (number, sent) in emojis {
            self.perform(number, sent);
        }
        if obsolete {
            self.close_all();
        }
        if left && self.page.get_untracked() == Page::Room {
            self.show(Page::Rooms);
            if problem.is_none() {
                self.say(Icon::Leave, "你已不在房间里");
            }
        }
        if unheard {
            feel(Feel::Refused);
            self.say(Icon::MicOff, "你已静音，别人听不到你说话");
        }
        if stopped {
            self.say(Icon::Listen, "管理员停止了播放");
        }
        if password_changed {
            if self.dialog.get_untracked() == Some(Dialog::ChangePassword) {
                self.close();
            }
            self.say(Icon::Password, "密码已修改");
        }
        let dialog = self.dialog.get_untracked();
        let waits = untracked(|| match dialog {
            Some(Dialog::Invite { room, after }) => self.invite_after(room, after).is_none(),
            Some(Dialog::NewPassword { user, after }) => self.password_after(user, after).is_none(),
            _ => false,
        });
        if ends && waits && self.dialog_open.get_untracked() {
            // What it waits for does not come.
            self.close();
        }
        if let Some(problem) = problem {
            self.say(
                Icon::Alert,
                match problem {
                    Problem::Refused(ErrorCode::WrongCredentials)
                        if dialog == Some(Dialog::ChangePassword) =>
                    {
                        "当前密码不对"
                    }
                    Problem::Refused(code) => refusal(code),
                    Problem::NoSource if !plays_all_at_once() => {
                        "播放停止了，那个程序或设备已经不在"
                    }
                    Problem::NoSource => "系统停止了播放",
                    Problem::Offline => "没有连接到服务器，请稍后再试",
                },
            );
        }
    }

    /// Goes back to where the user can repair what the client cannot.
    fn fail(&self, error: SignInError) {
        self.stop();
        if error == INCOMPATIBLE {
            return self.wait_for_update(self.server.get_untracked());
        }
        if error == SignInError::Refused(ErrorCode::SignedOut) {
            Saved::forget();
            self.setup.registering.set(false);
        }
        self.setup.by_hand.set(true);
        self.page.set(Page::FindServer);
        self.setup.report(Field::Form, explain(error));
    }
}

fn find(snapshot: &Snapshot, sender: u32) -> Option<&Member> {
    let mut members = snapshot.rooms.iter().flat_map(|room| &room.members);
    members.find(|member| member.sender == sender)
}

/// Leaves out the adapter, which Windows puts in brackets after the name of an output,
/// unless two outputs would then have the same name.
fn short_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let names: Vec<_> = names.collect();
    let short = |name: &'a str| name.split_once(" (").map_or(name, |(short, _)| short);
    let is_single = |name| names.iter().filter(|other| short(other) == name).count() == 1;
    let names = names.iter().map(|name| match short(name) {
        short if is_single(short) => short.to_owned(),
        _ => (*name).to_owned(),
    });
    names.collect()
}

/// What decides where the cards are.
fn layout(snapshot: &Snapshot) -> Vec<(u32, Vec<u32>)> {
    let rooms = snapshot.rooms.iter();
    rooms
        .map(|room| (room.id, room.members.iter().map(|m| m.sender).collect()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::short_names;

    #[test]
    fn outputs_are_called_what_tells_them_apart() {
        let names = ["耳机 (Realtek)", "扬声器 (Realtek)", "扬声器 (USB)", "HDMI"];
        let short = ["耳机", "扬声器 (Realtek)", "扬声器 (USB)", "HDMI"];
        assert_eq!(short_names(names.into_iter()), short);
    }
}

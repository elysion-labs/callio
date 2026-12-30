//! Clients against a real server, whose requests or answers arrive when a test wants it.

use std::{
    net::{SocketAddr, UdpSocket},
    sync::atomic::{AtomicBool, Ordering::SeqCst},
    time::Duration,
};

use callio_audio_device::fake::FakeBackend;
use callio_server::{Options, Server, Store};
use callio_transport::ServerIdentity;
use tokio::{
    runtime::Runtime,
    time::{sleep, timeout},
};

use super::*;

const WAIT: Duration = Duration::from_secs(10);
/// Longer than the client's threads and the server need for what is on its way.
const A_WHILE: Duration = Duration::from_millis(300);
/// The room every server starts with.
const HALL: u32 = 1;
const FULL: Problem = Problem::Refused(ErrorCode::RoomFull);
const DENIED: Problem = Problem::Refused(ErrorCode::NotAllowed);

/// A server with the rooms "den", for two, and "attic".
struct House {
    addr: SocketAddr,
    identity: ServerIdentity,
    store: Arc<Store>,
    owner: Client,
    den: u32,
    attic: u32,
    /// Stops the server at the end.
    runtime: Option<Runtime>,
}

impl House {
    async fn new() -> Self {
        let identity = ServerIdentity::generate().unwrap();
        let store = Arc::new(Store::in_memory().unwrap());
        let any = "127.0.0.1:0".parse().unwrap();
        let (runtime, addr, code) = serve(any, &identity, &store);
        let code = code.unwrap();
        let owner = client(addr, &identity, "owner", &code).await;
        until(&owner, "the owner is online", |s| s.me.is_some()).await;
        for (name, capacity) in [("den", 2), ("attic", 5)] {
            owner.command(Command::CreateRoom(RoomSettings {
                name: name.to_owned(),
                capacity,
                private: false,
            }));
        }
        let seen = until(&owner, "the rooms", |s| s.rooms.len() == 3).await;
        let id = |name| {
            let room = seen.rooms.iter().find(|room| room.settings.name == name);
            room.unwrap().id
        };
        Self {
            addr,
            identity,
            store,
            den: id("den"),
            attic: id("attic"),
            owner,
            runtime: Some(runtime),
        }
    }

    /// The server vanishes, like a crashed process.
    fn crash(&mut self) {
        self.runtime.take().unwrap().shutdown_background();
    }

    fn resume(&mut self) {
        self.runtime = Some(serve(self.addr, &self.identity, &self.store).0);
    }

    /// The owner and another one take its places.
    async fn fill_the_den(&self) -> Client {
        let carol = client(self.addr, &self.identity, "carol", "").await;
        for client in [&self.owner, &carol] {
            client.command(Command::Join(self.den));
            until(client, "the den fills", |s| s.joined).await;
        }
        carol
    }

    /// Bob, who plays something in the hall.
    async fn bob(&self, addr: SocketAddr) -> Client {
        let bob = client(addr, &self.identity, "bob", "").await;
        bob.command(Command::Join(HALL));
        until(&bob, "bob is in the hall", |s| s.joined && s.music).await;
        bob.command(play("old"));
        until(&bob, "bob plays", |s| plays(s, HALL, "old")).await;
        bob
    }
}

impl Drop for House {
    fn drop(&mut self) {
        if self.runtime.is_some() {
            self.crash();
        }
    }
}

/// Starts a server. Also returns its address and the code that claims it.
fn serve(
    addr: SocketAddr,
    identity: &ServerIdentity,
    store: &Arc<Store>,
) -> (Runtime, SocketAddr, Option<String>) {
    let runtime = Runtime::new().unwrap();
    let entered = runtime.enter();
    let options = Options {
        open: true,
        ..Options::default()
    };
    let server = Server::bind(addr, identity, Arc::clone(store), options).unwrap();
    let addr = server.local_addr().unwrap();
    let code = server.setup_code().map(String::from);
    runtime.spawn(server.run());
    drop(entered);
    (runtime, addr, code)
}

async fn client(addr: SocketAddr, identity: &ServerIdentity, name: &str, code: &str) -> Client {
    let server = ServerAddress {
        host: addr.to_string(),
        fingerprint: identity.fingerprint(),
    };
    let auth = Auth::Register {
        name: name.to_owned(),
        password: "correct horse".to_owned(),
        code: code.to_owned(),
    };
    let answer = sign_in(server.clone(), auth).unwrap().await.unwrap();
    let config = ClientConfig {
        server,
        token: answer.unwrap().1,
        audio: AudioSelection::default(),
        voice: VoiceSettings::default(),
        volumes: HashMap::new(),
    };
    Client::start(config, Arc::new(FakeBackend::new(0.0))).unwrap()
}

async fn until(client: &Client, what: &str, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let mut snapshots = client.subscribe();
    let result = timeout(WAIT, snapshots.wait_for(|s| wanted(s))).await;
    match result {
        Ok(snapshot) => snapshot.unwrap().clone(),
        Err(_) => panic!("not in time: {what}; {:#?}", client.subscribe().borrow()),
    }
}

fn play(title: &str) -> Command {
    Command::Play {
        source: Source::Program(1),
        title: Some(title.to_owned()),
    }
}

/// Whether this client plays that in that room, as the server tells.
fn plays(s: &Snapshot, room: u32, title: &str) -> bool {
    let inside = s.rooms.iter().find(|r| {
        let mut members = r.members.iter();
        members.any(|member| Some(member.sender) == s.me)
    });
    s.joined
        && s.room == Some(room)
        && inside.is_some_and(|inside| inside.id == room)
        && s.player.is_some()
        && s.player == s.me
        && s.title.as_deref() == Some(title)
}

/// Bob plays "new" in `room`, and it stays so.
async fn plays_only_in(bob: &Client, room: u32) {
    until(bob, "the new one plays", |s| plays(s, room, "new")).await;
    sleep(A_WHILE).await;
    let now = bob.subscribe().borrow().clone();
    assert!(plays(&now, room, "new"), "{now:#?}");
}

/// Who is in that room, by name.
fn names(s: &Snapshot, room: u32) -> Vec<&str> {
    let room = s.rooms.iter().find(|r| r.id == room);
    let members = room.into_iter().flat_map(|room| &room.members);
    members.map(|m| m.account.name.as_str()).collect()
}

/// The next problem that shows after `ask`, or the last one of several that come together:
/// [`problems`] tells how many. Requests and answers keep their order, so all
/// that was asked for before has been dealt with then.
async fn next_problem(client: &Client, ask: impl FnOnce()) -> Problem {
    let number = |s: &Snapshot| s.problem.as_ref().map_or(0, |problem| problem.number);
    let before = number(&client.subscribe().borrow());
    ask();
    let after = until(client, "a problem", |s| number(s) > before).await;
    after.problem.unwrap().value
}

/// Holds what a client asks for back from its connection.
struct Gate {
    held: mpsc::UnboundedReceiver<Request>,
    on: mpsc::UnboundedSender<Request>,
}

impl Gate {
    fn close(client: &mut Client) -> Self {
        let (requests, held) = mpsc::unbounded_channel();
        let on = std::mem::replace(&mut client.requests, requests);
        Self { held, on }
    }

    /// Lets one request through, and waits until the connection took it.
    async fn pass_one(&mut self) {
        assert!(self.on.send(self.held.try_recv().unwrap()).is_ok());
        sleep(A_WHILE).await;
    }

    /// Lets one request through, and waits until the server answered it. Tells the next
    /// problem, which is this one unless the request was refused and that shows.
    async fn pass_one_and_ask(&mut self, client: &Client) -> Problem {
        assert!(self.on.send(self.held.try_recv().unwrap()).is_ok());
        next_problem(client, || self.ask_in_vain()).await
    }

    /// Something else that the server refuses.
    fn ask_in_vain(&self) {
        let request = Request::Send(ClientMessage::DeleteRoom { room: HALL });
        assert!(self.on.send(request).is_ok());
    }

    /// Lets one request through to a client that is not connected, and waits until it was
    /// taken: only then the next one, which needs the server, is turned down.
    async fn pass_one_offline(&mut self, client: &Client) {
        assert!(self.on.send(self.held.try_recv().unwrap()).is_ok());
        let ask = || {
            let request = Request::Send(ClientMessage::ListInvites);
            assert!(self.on.send(request).is_ok());
        };
        assert_eq!(next_problem(client, ask).await, Problem::Offline);
    }

    fn pass_all(&mut self) {
        while let Ok(request) = self.held.try_recv() {
            assert!(self.on.send(request).is_ok());
        }
    }
}

/// A way to the server that can hold the answers back.
struct Way {
    addr: SocketAddr,
    holds: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
}

impl Way {
    fn to(server: SocketAddr) -> Self {
        let bind = || {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket.set_read_timeout(Some(A_WHILE)).unwrap();
            Arc::new(socket)
        };
        let near = bind();
        let way = Self {
            addr: near.local_addr().unwrap(),
            holds: Arc::default(),
            ended: Arc::default(),
        };
        // Signing in and the client itself come from different addresses.
        let (holds, ended) = (Arc::clone(&way.holds), Arc::clone(&way.ended));
        thread::spawn(move || {
            let mut far = HashMap::new();
            let mut packet = [0; 65_536];
            while !ended.load(SeqCst) {
                let Ok((length, from)) = near.recv_from(&mut packet) else {
                    continue;
                };
                let far = far.entry(from).or_insert_with(|| {
                    let far = bind();
                    let (back, near) = (Arc::clone(&far), Arc::clone(&near));
                    let (holds, ended) = (Arc::clone(&holds), Arc::clone(&ended));
                    thread::spawn(move || {
                        let mut packet = [0; 65_536];
                        while !ended.load(SeqCst) {
                            let Ok(length) = back.recv(&mut packet) else {
                                continue;
                            };
                            while holds.load(SeqCst) && !ended.load(SeqCst) {
                                thread::sleep(Duration::from_millis(5));
                            }
                            let _ = near.send_to(&packet[..length], from);
                        }
                    });
                    far
                });
                let _ = far.send_to(&packet[..length], server);
            }
        });
        way
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        self.ended.store(true, SeqCst);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_does_not_undo_the_next_room() {
    let house = House::new().await;
    let mut bob = house.bob(house.addr).await;
    house.owner.command(Command::Join(HALL));
    until(&house.owner, "the owner hears the old one", |s| {
        s.title.as_deref() == Some("old")
    })
    .await;
    let mut gate = Gate::close(&mut bob);
    // Another room, and out and back into the same one.
    for room in [house.attic, house.attic, HALL] {
        bob.command(Command::Leave);
        bob.command(Command::Join(room));
        gate.pass_one().await;
        let now = bob.subscribe().borrow().clone();
        assert_eq!((now.room, now.joined), (Some(room), false));
        bob.command(play("new"));
        gate.pass_all();
        plays_only_in(&bob, room).await;
        // Nobody hears it in the hall before it is meant for the hall.
        let heard = house.owner.subscribe().borrow().title.clone();
        assert_eq!(heard.as_deref(), (room == HALL).then_some("new"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_on_the_way_does_not_undo_the_next_one() {
    let house = House::new().await;
    let mut bob = house.bob(house.addr).await;
    let mut gate = Gate::close(&mut bob);
    bob.command(Command::Join(house.den));
    bob.command(Command::Join(house.attic));
    gate.pass_one().await;
    let now = bob.subscribe().borrow().clone();
    assert_eq!((now.room, now.joined), (Some(house.attic), false));
    bob.command(play("new"));
    gate.pass_all();
    plays_only_in(&bob, house.attic).await;
}

/// How many problems showed so far.
fn problems(client: &Client) -> u64 {
    let snapshots = client.subscribe();
    let problem = snapshots.borrow().problem.clone();
    problem.map_or(0, |problem| problem.number)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_room_does_not_undo_the_next_one() {
    let house = House::new().await;
    let _carol = house.fill_the_den().await;
    let mut bob = house.bob(house.addr).await;
    let mut gate = Gate::close(&mut bob);
    bob.command(Command::Join(house.den));
    bob.command(Command::Join(house.attic));
    // The user gave the den up before it refused, so that does not show.
    assert_eq!(gate.pass_one_and_ask(&bob).await, DENIED);
    assert_eq!(problems(&bob), 1);
    let now = bob.subscribe().borrow().clone();
    assert_eq!((now.room, now.joined), (Some(house.attic), false));
    bob.command(play("new"));
    gate.pass_all();
    plays_only_in(&bob, house.attic).await;
    assert_eq!(problems(&bob), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_after_leaving_does_not_show() {
    let house = House::new().await;
    let _carol = house.fill_the_den().await;
    let mut bob = house.bob(house.addr).await;
    let mut gate = Gate::close(&mut bob);
    bob.command(Command::Join(house.den));
    bob.command(Command::Leave);
    assert_eq!(gate.pass_one_and_ask(&bob).await, DENIED);
    assert_eq!(gate.pass_one_and_ask(&bob).await, DENIED);
    until(&house.owner, "bob is out", |s| names(s, HALL).is_empty()).await;
    assert_eq!(bob.subscribe().borrow().room, None);
    assert_eq!(problems(&bob), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_shows_while_the_user_still_waits_for_that_room() {
    let house = House::new().await;
    let _carol = house.fill_the_den().await;
    let mut bob = house.bob(house.addr).await;
    let mut gate = Gate::close(&mut bob);
    bob.command(Command::Join(house.den));
    assert_eq!(next_problem(&bob, || gate.pass_all()).await, FULL);
    // It goes on where bob was.
    until(&bob, "bob is back", |s| plays(s, HALL, "old")).await;
    assert_eq!(next_problem(&bob, || gate.ask_in_vain()).await, DENIED);
    assert_eq!(problems(&bob), 2);

    // Asked for twice, the second time not known to the connection yet. That is refused
    // too, and shows then.
    bob.command(Command::Join(house.den));
    bob.command(Command::Join(house.den));
    assert_eq!(gate.pass_one_and_ask(&bob).await, DENIED);
    assert_eq!(next_problem(&bob, || gate.pass_all()).await, FULL);
    until(&bob, "bob is back again", |s| plays(s, HALL, "old")).await;
    assert_eq!(problems(&bob), 4);

    // Out and in again: only the last try counts, and leaves bob outside.
    for command in [
        Command::Join(house.den),
        Command::Leave,
        Command::Join(house.den),
    ] {
        bob.command(command);
    }
    assert_eq!(gate.pass_one_and_ask(&bob).await, DENIED);
    assert_eq!(next_problem(&bob, || gate.pass_all()).await, FULL);
    let after = bob.subscribe().borrow().clone();
    assert_eq!((after.room, after.joined), (None, false));
    assert_eq!(problems(&bob), 6);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_chosen_for_a_full_room_does_not_play_where_bob_stays() {
    let house = House::new().await;
    let _carol = house.fill_the_den().await;
    let mut bob = house.bob(house.addr).await;
    let mut gate = Gate::close(&mut bob);
    // It arrives right behind the move, or only after the den refused. Held back until
    // both were asked for: a refusal in between would make it a wish for the hall.
    for refused_first in [false, true] {
        bob.command(Command::Join(house.den));
        bob.command(play("other"));
        if refused_first {
            let one = gate.held.try_recv().unwrap();
            let pass = || assert!(gate.on.send(one).is_ok());
            assert_eq!(next_problem(&bob, pass).await, FULL);
        }
        gate.pass_all();
        until(&bob, "bob stays in the hall", |s| {
            s.joined && s.room == Some(HALL)
        })
        .await;
        sleep(A_WHILE).await;
        let now = bob.subscribe().borrow().clone();
        assert_ne!(now.title.as_deref(), Some("other"), "it was for the den");
        // It can begin again.
        bob.command(play("new"));
        gate.pass_all();
        plays_only_in(&bob, HALL).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_that_ends_does_not_undo_the_next_one() {
    let house = House::new().await;
    let mut bob = house.bob(house.addr).await;
    bob.command(Command::Join(house.den));
    until(&bob, "bob is in the den", |s| s.joined).await;
    let mut gate = Gate::close(&mut bob);
    bob.command(Command::Join(house.attic));
    house.owner.command(Command::DeleteRoom(house.den));
    until(&bob, "the den is gone", |s| s.rooms.len() == 2).await;
    assert_eq!(bob.subscribe().borrow().room, Some(house.attic));
    bob.command(play("new"));
    gate.pass_all();
    plays_only_in(&bob, house.attic).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_refusal_does_not_answer_for_the_next_try() {
    let house = House::new().await;
    let _carol = house.fill_the_den().await;
    let way = Way::to(house.addr);
    let bob = house.bob(way.addr).await;

    way.holds.store(true, SeqCst);
    // The server and the connection keep the order: who sees bob muted knows that the den
    // refused, and who sees bob unmuted again that the connection knows the next try.
    let bobs = |s: &Snapshot, muted: bool| {
        let mut members = s.rooms.iter().flat_map(|room| &room.members);
        members.any(|m| m.account.name == "bob" && m.presence.muted == muted)
    };
    bob.command(Command::Join(house.den));
    bob.command(Command::SetMuted(true));
    until(&house.owner, "the den refused", |s| bobs(s, true)).await;
    house.owner.command(Command::Leave);
    until(&house.owner, "the den has a place", |s| {
        names(s, house.den) == ["carol"]
    })
    .await;
    bob.command(Command::Leave);
    bob.command(Command::Join(house.den));
    bob.command(play("new"));
    bob.command(Command::SetMuted(false));
    until(&house.owner, "the next try is known", |s| bobs(s, false)).await;
    assert_eq!(problems(&bob), 0);
    // It comes after the old refusal.
    let ask = || {
        bob.command(Command::DeleteRoom(HALL));
        way.holds.store(false, SeqCst);
    };
    assert_eq!(next_problem(&bob, ask).await, DENIED);
    plays_only_in(&bob, house.den).await;
    assert_eq!(problems(&bob), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_while_the_server_is_away_ends_in_the_next_room() {
    let mut house = House::new().await;
    let mut bob = house.bob(house.addr).await;
    house.owner.command(Command::Join(HALL));
    until(&house.owner, "the owner hears the old one", |s| {
        s.title.as_deref() == Some("old")
    })
    .await;
    house.crash();
    let away = until(&bob, "bob lost the server", |s| {
        matches!(s.connection, ConnectionState::Reconnecting { .. })
    })
    .await;
    assert_eq!((away.room, away.joined), (Some(HALL), false));

    let mut gate = Gate::close(&mut bob);
    bob.command(Command::Leave);
    bob.command(Command::Join(house.attic));
    for _ in ["Leave", "Join"] {
        gate.pass_one_offline(&bob).await;
        let now = bob.subscribe().borrow().clone();
        assert_eq!((now.room, now.joined), (Some(house.attic), false));
        assert_eq!((now.player, now.title), (None, None));
        assert!(matches!(
            now.connection,
            ConnectionState::Reconnecting { .. }
        ));
    }
    house.resume();

    let attic = house.attic;
    until(&bob, "bob is in the attic", |s| {
        s.joined && s.music && s.room == Some(attic) && names(s, attic) == ["bob"]
    })
    .await;
    until(&house.owner, "the owner sees that", |s| {
        s.joined && names(s, HALL) == ["owner"] && names(s, attic) == ["bob"]
    })
    .await;
    // What bob might wrongly play begins at the latest between these two.
    for _ in 0..2 {
        assert_eq!(next_problem(&bob, || gate.ask_in_vain()).await, DENIED);
    }
    let now = bob.subscribe().borrow().clone();
    assert_eq!(names(&now, HALL), ["owner"]);
    assert_eq!((now.room, now.joined), (Some(attic), true));
    assert_eq!((now.player, now.title), (None, None));
    assert_eq!(house.owner.subscribe().borrow().title, None);

    // And it can begin there.
    bob.command(play("new"));
    gate.pass_all();
    plays_only_in(&bob, attic).await;
}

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

/// A server with the rooms "den", for two, and "attic".
struct House {
    addr: SocketAddr,
    identity: ServerIdentity,
    owner: Client,
    den: u32,
    attic: u32,
    /// Stops the server at the end.
    runtime: Option<Runtime>,
}

impl House {
    async fn new() -> Self {
        let identity = ServerIdentity::generate().unwrap();
        let runtime = Runtime::new().unwrap();
        let (addr, code) = {
            let _entered = runtime.enter();
            let store = Arc::new(Store::in_memory().unwrap());
            let options = Options {
                open: true,
                ..Options::default()
            };
            let any = "127.0.0.1:0".parse().unwrap();
            let server = Server::bind(any, &identity, store, options).unwrap();
            let told = (server.local_addr().unwrap(), server.setup_code().unwrap());
            let told = (told.0, String::from(told.1));
            runtime.spawn(server.run());
            told
        };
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
            den: id("den"),
            attic: id("attic"),
            owner,
            runtime: Some(runtime),
        }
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
        self.runtime.take().unwrap().shutdown_background();
    }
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

#[tokio::test(flavor = "multi_thread")]
async fn a_full_room_does_not_undo_the_next_one() {
    let house = House::new().await;
    let _carol = house.fill_the_den().await;
    let mut bob = house.bob(house.addr).await;
    let mut gate = Gate::close(&mut bob);
    bob.command(Command::Join(house.den));
    bob.command(Command::Join(house.attic));
    gate.pass_one().await;
    let now = until(&bob, "the den refuses", |s| s.problem.is_some()).await;
    let problem = now.problem.unwrap().value;
    assert_eq!(problem, Problem::Refused(ErrorCode::RoomFull));
    let now = bob.subscribe().borrow().clone();
    assert_eq!((now.room, now.joined), (Some(house.attic), false));
    bob.command(play("new"));
    gate.pass_all();
    plays_only_in(&bob, house.attic).await;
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
    bob.command(Command::Join(house.den));
    // The server refuses that.
    sleep(A_WHILE).await;
    house.owner.command(Command::Leave);
    until(&house.owner, "the den has a place", |s| {
        let mut rooms = s.rooms.iter();
        rooms.any(|room| room.id == house.den && room.members.len() == 1)
    })
    .await;
    bob.command(Command::Leave);
    bob.command(Command::Join(house.den));
    bob.command(play("new"));
    sleep(A_WHILE).await;
    assert_eq!(bob.subscribe().borrow().problem, None);
    way.holds.store(false, SeqCst);
    until(&bob, "the refusal", |s| s.problem.is_some()).await;
    plays_only_in(&bob, house.den).await;
}

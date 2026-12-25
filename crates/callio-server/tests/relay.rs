//! Real clients against a real server on the loopback interface.

use std::{net::SocketAddr, time::Duration};

use bytes::Bytes;
use callio_proto::{
    ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage, VoiceFlags, VoiceHeader, VoicePacket,
};
use callio_server::{MAX_ROOM_MEMBERS, Server};
use callio_transport::{
    ConnectError, ControlReceiver, ControlSender, Fingerprint, ServerIdentity, client_endpoint,
    connect,
};
use quinn::{Connection, Endpoint};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(200);

fn start() -> (SocketAddr, Fingerprint) {
    let identity = ServerIdentity::generate().unwrap();
    let server = Server::bind("127.0.0.1:0".parse().unwrap(), &identity).unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());
    (addr, identity.fingerprint())
}

struct Client {
    _endpoint: Endpoint,
    connection: Connection,
    control_out: ControlSender,
    control_in: ControlReceiver,
    sender: u32,
}

impl Client {
    async fn hello(server: (SocketAddr, Fingerprint), version: u16, name: &str) -> Self {
        let endpoint = client_endpoint(server.0).unwrap();
        let connection = connect(&endpoint, server.0, server.1).await.unwrap();
        let (send, recv) = connection.open_bi().await.unwrap();
        let mut client = Self {
            _endpoint: endpoint,
            connection,
            control_out: ControlSender::new(send),
            control_in: ControlReceiver::new(recv),
            sender: 0,
        };
        let name = name.to_owned();
        client.send(ClientMessage::Hello { version, name }).await;
        client
    }

    async fn join(server: (SocketAddr, Fingerprint), name: &str, room: u32) -> Self {
        let mut client = Self::hello(server, PROTOCOL_VERSION, name).await;
        let ServerMessage::Welcome { sender, .. } = client.recv().await else {
            panic!("expected a welcome");
        };
        client.sender = sender;
        client.send(ClientMessage::Join { room }).await;
        client
            .until(|m| matches!(m, ServerMessage::Joined { .. }))
            .await;
        client
    }

    async fn send(&mut self, message: ClientMessage) {
        self.control_out.send(&message).await.unwrap();
    }

    async fn recv(&mut self) -> ServerMessage {
        let message = timeout(WAIT, self.control_in.recv()).await;
        message.expect("no message in time").unwrap().unwrap()
    }

    async fn until(&mut self, wanted: impl Fn(&ServerMessage) -> bool) -> ServerMessage {
        loop {
            let message = self.recv().await;
            if wanted(&message) {
                return message;
            }
        }
    }

    fn speak(&self, room: u32, sender: u32, payload: &[u8]) {
        let header = VoiceHeader {
            room,
            sender,
            epoch: 0,
            seq: 0,
            timestamp: 0,
            flags: VoiceFlags::SPEAKING,
        };
        let datagram = VoicePacket { header, payload }.encode().unwrap();
        self.connection.send_datagram(datagram.into()).unwrap();
    }

    async fn hears(&self, payload: &[u8]) {
        let datagram = timeout(WAIT, self.connection.read_datagram()).await;
        let datagram = datagram.expect("no voice in time").unwrap();
        assert_eq!(VoicePacket::decode(&datagram).unwrap().payload, payload);
    }

    async fn hears_nothing(&self) {
        let heard = timeout(QUIET, self.connection.read_datagram()).await;
        assert!(heard.is_err(), "heard {heard:?}");
    }
}

#[tokio::test]
async fn voice_reaches_only_the_rest_of_the_room() {
    let server = start();
    let alice = Client::join(server, "alice", 1).await;
    let bob = Client::join(server, "bob", 1).await;
    let carol = Client::join(server, "carol", 2).await;

    alice.speak(1, alice.sender, b"hi");
    bob.hears(b"hi").await;
    tokio::join!(alice.hears_nothing(), carol.hears_nothing());
}

#[tokio::test]
async fn forged_and_malformed_voice_is_dropped() {
    let server = start();
    let alice = Client::join(server, "alice", 1).await;
    let bob = Client::join(server, "bob", 1).await;
    let mallory = Client::join(server, "mallory", 2).await;

    mallory.speak(1, alice.sender, b"forged sender");
    mallory.speak(1, mallory.sender, b"wrong room");
    let garbage = Bytes::from_static(b"garbage");
    mallory.connection.send_datagram(garbage).unwrap();
    bob.hears_nothing().await;

    alice.speak(1, alice.sender, b"still works");
    bob.hears(b"still works").await;
}

#[tokio::test]
async fn members_see_joins_leaves_and_disconnects() {
    let server = start();
    let mut alice = Client::join(server, "alice", 1).await;
    let mut bob = Client::join(server, "bob", 1).await;
    let left = |sender| move |m: &ServerMessage| *m == ServerMessage::MemberLeft { sender };

    alice
        .until(|m| matches!(m, ServerMessage::MemberJoined(member) if member.name == "bob"))
        .await;
    bob.send(ClientMessage::Leave).await;
    alice.until(left(bob.sender)).await;

    let carol = Client::join(server, "carol", 1).await;
    carol.connection.close(0_u32.into(), b"");
    alice.until(left(carol.sender)).await;
}

#[tokio::test]
async fn stats_cover_every_member() {
    let server = start();
    let mut alice = Client::join(server, "alice", 1).await;
    let bob = Client::join(server, "bob", 1).await;
    let wanted = [alice.sender, bob.sender];
    alice
        .until(|message| match message {
            ServerMessage::Stats(stats) => stats.iter().map(|s| s.sender).eq(wanted),
            _ => false,
        })
        .await;
}

#[tokio::test]
async fn a_different_fingerprint_is_refused() {
    let (addr, _) = start();
    let other = ServerIdentity::generate().unwrap().fingerprint();
    let endpoint = client_endpoint(addr).unwrap();
    let result = connect(&endpoint, addr, other).await;
    assert!(matches!(result, Err(ConnectError::FingerprintMismatch)));
}

#[tokio::test]
async fn bad_greetings_get_a_reason() {
    let server = start();
    let long = "x".repeat(33);
    for (version, name, code) in [
        (PROTOCOL_VERSION + 1, "a", ErrorCode::UnsupportedVersion),
        (PROTOCOL_VERSION, "  ", ErrorCode::InvalidName),
        (PROTOCOL_VERSION, "a\nb", ErrorCode::InvalidName),
        (PROTOCOL_VERSION, &long, ErrorCode::InvalidName),
    ] {
        let mut client = Client::hello(server, version, name).await;
        assert_eq!(client.recv().await, ServerMessage::Error { code });
    }
}

#[tokio::test]
async fn a_full_room_refuses_without_leaving_the_current_one() {
    let server = start();
    let mut members = Vec::new();
    for index in 0..MAX_ROOM_MEMBERS {
        members.push(Client::join(server, &format!("m{index}"), 1).await);
    }
    let mut late = Client::join(server, "late", 2).await;
    let friend = Client::join(server, "friend", 2).await;
    late.send(ClientMessage::Join { room: 1 }).await;
    let code = ErrorCode::RoomFull;
    late.until(|m| *m == ServerMessage::Error { code }).await;

    friend.speak(2, friend.sender, b"still here");
    late.hears(b"still here").await;
}

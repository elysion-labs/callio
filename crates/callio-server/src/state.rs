//! Who is connected and in which room.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use bytes::Bytes;
use callio_proto::{ErrorCode, LinkStats, Member, ServerMessage, VoicePacket};
use quinn::Connection;
use tokio::sync::mpsc;

use crate::MAX_ROOM_MEMBERS;

/// Messages waiting for one client. A client that falls this far behind is dropped.
pub(crate) const OUTBOX: usize = 256;

#[derive(Default)]
pub(crate) struct State(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    last_sender: u32,
    peers: HashMap<u32, Peer>,
}

struct Peer {
    name: String,
    room: Option<u32>,
    connection: Connection,
    outbox: mpsc::Sender<ServerMessage>,
    sent: u64,
    lost: u64,
}

impl Peer {
    fn push(&self, message: ServerMessage) {
        if self.outbox.try_send(message).is_err() {
            self.connection.close(1_u32.into(), b"too slow");
        }
    }

    /// Link quality since the last call. Loss covers packets the server sent.
    fn sample(&mut self, sender: u32) -> LinkStats {
        let path = self.connection.stats().path;
        let sent = path.sent_packets.saturating_sub(self.sent);
        let lost = path.lost_packets.saturating_sub(self.lost);
        self.sent = path.sent_packets;
        self.lost = path.lost_packets;
        let loss = (lost * 1000).checked_div(sent).unwrap_or(0).min(1000);
        LinkStats {
            sender,
            rtt_ms: u32::try_from(path.rtt.as_millis()).unwrap_or(u32::MAX),
            loss_permille: u16::try_from(loss).unwrap_or(1000),
        }
    }
}

impl Inner {
    fn members(&self, room: u32) -> impl Iterator<Item = (&u32, &Peer)> {
        self.peers
            .iter()
            .filter(move |(_, peer)| peer.room == Some(room))
    }

    fn leave(&mut self, sender: u32) {
        let Some(room) = self.peers.get_mut(&sender).and_then(|p| p.room.take()) else {
            return;
        };
        for (_, peer) in self.members(room) {
            peer.push(ServerMessage::MemberLeft { sender });
        }
    }
}

impl State {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add(
        &self,
        name: String,
        connection: Connection,
        outbox: mpsc::Sender<ServerMessage>,
    ) -> u32 {
        let mut inner = self.lock();
        loop {
            inner.last_sender = inner.last_sender.wrapping_add(1);
            let sender = inner.last_sender;
            if sender != 0 && !inner.peers.contains_key(&sender) {
                let peer = Peer {
                    name,
                    room: None,
                    connection,
                    outbox,
                    sent: 0,
                    lost: 0,
                };
                inner.peers.insert(sender, peer);
                return sender;
            }
        }
    }

    pub(crate) fn remove(&self, sender: u32) {
        let mut inner = self.lock();
        inner.leave(sender);
        inner.peers.remove(&sender);
    }

    pub(crate) fn join(&self, sender: u32, room: u32) {
        let mut inner = self.lock();
        let current = inner.peers.get(&sender).and_then(|peer| peer.room);
        if current != Some(room) {
            if inner.members(room).count() >= MAX_ROOM_MEMBERS {
                if let Some(peer) = inner.peers.get(&sender) {
                    let code = ErrorCode::RoomFull;
                    peer.push(ServerMessage::Error { code });
                }
                return;
            }
            inner.leave(sender);
            let Some(peer) = inner.peers.get_mut(&sender) else {
                return;
            };
            peer.room = Some(room);
            let joined = Member {
                sender,
                name: peer.name.clone(),
            };
            for (id, peer) in inner.members(room) {
                if *id != sender {
                    peer.push(ServerMessage::MemberJoined(joined.clone()));
                }
            }
        }
        let mut members: Vec<_> = inner
            .members(room)
            .map(|(id, peer)| Member {
                sender: *id,
                name: peer.name.clone(),
            })
            .collect();
        members.sort_by_key(|member| member.sender);
        if let Some(peer) = inner.peers.get(&sender) {
            peer.push(ServerMessage::Joined { room, members });
        }
    }

    pub(crate) fn leave(&self, sender: u32) {
        self.lock().leave(sender);
    }

    /// Forwards a voice datagram to the rest of the sender's room. Invalid packets,
    /// and packets that claim another sender or room, are dropped.
    pub(crate) fn relay(&self, sender: u32, datagram: &Bytes) {
        let Ok(packet) = VoicePacket::decode(datagram) else {
            return;
        };
        let room = packet.header.room;
        let inner = self.lock();
        let in_room = inner.peers.get(&sender).and_then(|p| p.room) == Some(room);
        if packet.header.sender != sender || !in_room {
            return;
        }
        for (id, peer) in inner.members(room) {
            if *id != sender {
                // Voice is best effort: a peer that cannot take the packet misses it.
                let _ = peer.connection.send_datagram(datagram.clone());
            }
        }
    }

    /// Sends link quality to every room. Clients in no room get an empty list, so that
    /// everyone can tell a silent link from a dead one.
    pub(crate) fn broadcast_stats(&self) {
        let mut inner = self.lock();
        let mut rooms: HashMap<u32, Vec<LinkStats>> = HashMap::new();
        for (sender, peer) in &mut inner.peers {
            if let Some(room) = peer.room {
                rooms.entry(room).or_default().push(peer.sample(*sender));
            } else {
                peer.push(ServerMessage::Stats(Vec::new()));
            }
        }
        for (room, mut stats) in rooms {
            stats.sort_by_key(|entry| entry.sender);
            for (_, peer) in inner.members(room) {
                peer.push(ServerMessage::Stats(stats.clone()));
            }
        }
    }
}

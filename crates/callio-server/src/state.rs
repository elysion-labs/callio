//! Who is connected and in which room.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use bytes::Bytes;
use callio_proto::{
    Account, ErrorCode, LinkStats, MAX_ROOM_NAME, MAX_TITLE, MAX_VERSION, Member, Person, Player,
    Presence, Role, Room, RoomSettings, SIGNED_OUT, ServerMessage, Token, VoiceFlags, VoicePacket,
};
use quinn::Connection;
use tokio::sync::mpsc;

use crate::{
    MAX_ROOM_MEMBERS, MAX_ROOMS, accounts,
    store::{Outcome, Store, StoreError},
};

/// Messages waiting for one client. A client that falls this far behind is dropped.
pub(crate) const OUTBOX: usize = 256;
/// How long someone counts as speaking after their last packet.
const SPEAKING: Duration = Duration::from_millis(300);
/// A client that sent nothing during this many rounds of link quality is gone. A living
/// one confirms each round, and gives the connection up itself before this.
const SILENT_ROUNDS: u8 = 3;
/// Sound effects and emoji of one client that come faster than this are dropped.
const EFFECT_GAP: Duration = Duration::from_millis(250);
/// Packets of voice, and as many of music, that one client may send in a second: twice
/// what a microphone makes.
const PACKET_RATE: f32 = 100.0;
/// Those that may come at once after the network held them back.
const PACKET_BURST: f32 = 100.0;

pub(crate) struct State {
    store: Arc<Store>,
    /// Held while the database changes and then the memory, so that both agree. Voice
    /// needs only `inner`, so it never waits for the database.
    changes: Mutex<()>,
    inner: Mutex<Inner>,
}

struct Inner {
    last_sender: u32,
    peers: BTreeMap<u32, Peer>,
    rooms: BTreeMap<u32, Entry>,
}

struct Entry {
    settings: RoomSettings,
    /// Who plays something to the room.
    player: Option<Player>,
    /// Accounts that a private room lets in.
    guests: HashSet<u32>,
}

impl Entry {
    fn admits(&self, account: &Account) -> bool {
        !self.settings.private || account.role.manages() || self.guests.contains(&account.user)
    }
}

/// Limits how many packets come.
struct Allowance {
    /// How many may come now, as of the last one.
    left: f32,
    last: Instant,
}

impl Allowance {
    fn new() -> Self {
        Self {
            left: PACKET_BURST,
            last: Instant::now(),
        }
    }

    /// Counts a packet that came now. Whether it is within the limit.
    fn take(&mut self) -> bool {
        let now = Instant::now();
        let passed = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        self.left = (self.left + passed * PACKET_RATE).min(PACKET_BURST);
        let may = self.left >= 1.0;
        if may {
            self.left -= 1.0;
        }
        may
    }
}

/// A client that knows [`ClientMessage::ListenTogether`](callio_proto::ClientMessage).
struct Listener {
    /// Wants to get what is played.
    hear: bool,
    /// The player it was told last.
    told: Option<Player>,
}

/// A client that tells its version.
struct Versioned {
    version: String,
    /// The others' versions that it was told last.
    told: Vec<(u32, String)>,
}

struct Peer {
    account: Account,
    /// Every device has its own.
    token: Token,
    presence: Presence,
    room: Option<u32>,
    connection: Connection,
    outbox: mpsc::Sender<ServerMessage>,
    sent: u64,
    lost: u64,
    /// Datagrams that came from this client.
    received: u64,
    /// Rounds since the last one.
    silent: u8,
    last_voice: Option<Instant>,
    voice: Allowance,
    music: Allowance,
    listener: Option<Listener>,
    versioned: Option<Versioned>,
    last_effect: Option<Instant>,
    /// The speakers this client was told last.
    told: Vec<u32>,
}

impl Peer {
    fn push(&self, message: ServerMessage) {
        if self.outbox.try_send(message).is_err() {
            self.connection.close(1_u32.into(), b"too slow");
        }
    }

    /// Sends something that a client which falls behind can do without.
    fn offer(&self, message: ServerMessage) {
        if self.outbox.capacity() > OUTBOX / 2 {
            let _ = self.outbox.try_send(message);
        }
    }

    /// Ends the connection of a client that vanished, instead of leaving it in the room
    /// beside its successor until the connection times out.
    fn check(&mut self) {
        let received = self.connection.stats().udp_rx.datagrams;
        if received == self.received {
            self.silent += 1;
        } else {
            self.received = received;
            self.silent = 0;
        }
        if self.silent >= SILENT_ROUNDS {
            self.connection.close(1_u32.into(), b"silent");
        }
    }

    /// Whether this client may play or show something to its room now.
    fn may_play(&mut self) -> bool {
        let may = self.last_effect.is_none_or(|t| t.elapsed() >= EFFECT_GAP);
        if may {
            self.last_effect = Some(Instant::now());
        }
        may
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

    fn manager(&self, sender: u32) -> Outcome<()> {
        let role = self.peers.get(&sender).map(|peer| peer.account.role);
        if role.is_some_and(Role::manages) {
            Ok(())
        } else {
            Err(ErrorCode::NotAllowed)
        }
    }

    /// Takes everyone out of rooms they may no longer be in, then tells every client
    /// about every room it can see.
    fn sync(&mut self) {
        for peer in self.peers.values_mut() {
            let room = peer.room.and_then(|room| self.rooms.get(&room));
            if !room.is_some_and(|room| room.admits(&peer.account)) {
                peer.room = None;
            }
        }
        for peer in self.peers.values() {
            peer.push(ServerMessage::Rooms(self.visible(&peer.account)));
        }
        self.tell_players();
        self.tell_versions();
    }

    /// Tells everyone who wants to know which versions the people around them have, when
    /// that changed.
    fn tell_versions(&mut self) {
        let versions: Vec<_> = self
            .peers
            .iter()
            .filter_map(|(sender, peer)| {
                Some((
                    *sender,
                    peer.room?,
                    peer.versioned.as_ref()?.version.clone(),
                ))
            })
            .collect();
        for peer in self.peers.values_mut() {
            let Some(versioned) = &mut peer.versioned else {
                continue;
            };
            let admits = |room| {
                let room = self.rooms.get(room);
                room.is_some_and(|room| room.admits(&peer.account))
            };
            let seen = versions.iter().filter(|(_, room, _)| admits(room));
            let seen: Vec<_> = seen.map(|(s, _, version)| (*s, version.clone())).collect();
            if versioned.told != seen {
                versioned.told.clone_from(&seen);
                peer.push(ServerMessage::Versions(seen));
            }
        }
    }

    /// Ends what those play who left the room, then tells everyone who plays in theirs,
    /// when that changed.
    fn tell_players(&mut self) {
        for (id, room) in &mut self.rooms {
            let peer = room.player.as_ref();
            let peer = peer.and_then(|player| self.peers.get(&player.sender));
            if peer.is_none_or(|peer| peer.room != Some(*id)) {
                room.player = None;
            }
        }
        for peer in self.peers.values_mut() {
            let room = peer.room.and_then(|room| self.rooms.get(&room));
            let player = room.and_then(|room| room.player.as_ref());
            if let Some(listener) = &mut peer.listener
                && listener.told.as_ref() != player
            {
                listener.told = player.cloned();
                peer.push(ServerMessage::Playing(player.cloned()));
            }
        }
    }

    fn visible(&self, account: &Account) -> Vec<Room> {
        let rooms = self.rooms.iter().filter(|(_, room)| room.admits(account));
        rooms
            .map(|(id, room)| Room {
                id: *id,
                settings: room.settings.clone(),
                members: self
                    .members(*id)
                    .map(|(sender, peer)| Member {
                        sender: *sender,
                        account: peer.account.clone(),
                        presence: peer.presence,
                    })
                    .collect(),
            })
            .collect()
    }

    /// Changes an account in all its connections.
    fn change_account(&mut self, user: u32, change: impl Fn(&mut Account)) {
        for peer in self.peers.values_mut() {
            if peer.account.user == user {
                change(&mut peer.account);
                peer.push(ServerMessage::Account(peer.account.clone()));
            }
        }
        self.sync();
    }
}

impl State {
    pub(crate) fn new(store: Arc<Store>) -> Result<Self, StoreError> {
        let rooms = store.rooms()?.into_iter().map(|room| {
            let entry = Entry {
                settings: room.settings,
                player: None,
                guests: room.guests.into_iter().collect(),
            };
            (room.id, entry)
        });
        let inner = Inner {
            last_sender: 0,
            peers: BTreeMap::new(),
            rooms: rooms.collect(),
        };
        Ok(Self {
            store,
            changes: Mutex::default(),
            inner: Mutex::new(inner),
        })
    }

    /// Lets one change of the database and the memory happen at a time. Comes before
    /// [`lock`](Self::lock).
    fn changing(&self) -> MutexGuard<'_, ()> {
        self.changes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a client with the account that its token has now: the role may have changed
    /// since it signed in, or the token may be gone. [`announce`](Self::announce) then
    /// sends it the rooms.
    ///
    /// Whoever had this token before leaves their room: it is the same device, whose last
    /// connection broke without a word. That connection is not closed, because a program
    /// that still runs would come back, and the two would take turns for ever.
    pub(crate) fn add(
        &self,
        token: &Token,
        connection: Connection,
        outbox: mpsc::Sender<ServerMessage>,
    ) -> Outcome<(u32, Account)> {
        let _changing = self.changing();
        let account = self.store.token_account(token)?;
        let account = account.ok_or(ErrorCode::SignedOut)?;
        let mut inner = self.lock();
        for peer in inner.peers.values_mut() {
            if peer.token == *token {
                peer.room = None;
            }
        }
        loop {
            inner.last_sender = inner.last_sender.wrapping_add(1);
            let sender = inner.last_sender;
            if sender != 0 && !inner.peers.contains_key(&sender) {
                let peer = Peer {
                    account: account.clone(),
                    token: *token,
                    presence: Presence::default(),
                    room: None,
                    connection,
                    outbox,
                    sent: 0,
                    lost: 0,
                    received: 0,
                    silent: 0,
                    last_voice: None,
                    voice: Allowance::new(),
                    music: Allowance::new(),
                    listener: None,
                    versioned: None,
                    last_effect: None,
                    told: Vec::new(),
                };
                inner.peers.insert(sender, peer);
                return Ok((sender, account));
            }
        }
    }

    pub(crate) fn announce(&self) {
        self.lock().sync();
    }

    pub(crate) fn remove(&self, sender: u32) {
        let mut inner = self.lock();
        inner.peers.remove(&sender);
        inner.sync();
    }

    pub(crate) fn refuse(&self, sender: u32, code: ErrorCode) {
        self.send(sender, ServerMessage::Error { code });
    }

    pub(crate) fn send(&self, sender: u32, message: ServerMessage) {
        if let Some(peer) = self.lock().peers.get(&sender) {
            peer.push(message);
        }
    }

    pub(crate) fn join(&self, sender: u32, room: u32) -> Outcome<()> {
        let mut inner = self.lock();
        let Some(peer) = inner.peers.get(&sender) else {
            return Ok(());
        };
        let entry = inner.rooms.get(&room);
        let entry = entry.filter(|entry| entry.admits(&peer.account));
        let capacity = usize::from(entry.ok_or(ErrorCode::NoSuchRoom)?.settings.capacity);
        if peer.room != Some(room) && inner.members(room).count() >= capacity {
            return Err(ErrorCode::RoomFull);
        }
        if let Some(peer) = inner.peers.get_mut(&sender) {
            peer.room = Some(room);
        }
        inner.sync();
        Ok(())
    }

    pub(crate) fn leave(&self, sender: u32) {
        let mut inner = self.lock();
        if let Some(peer) = inner.peers.get_mut(&sender) {
            peer.room = None;
        }
        inner.sync();
    }

    pub(crate) fn set_version(&self, sender: u32, version: String) {
        let version = version.chars().filter(|c| c.is_ascii_graphic());
        let version: String = version.take(MAX_VERSION).collect();
        let mut inner = self.lock();
        if let Some(peer) = inner.peers.get_mut(&sender)
            && !version.is_empty()
        {
            let told = peer.versioned.take().map(|v| v.told).unwrap_or_default();
            peer.versioned = Some(Versioned { version, told });
            inner.tell_versions();
        }
    }

    pub(crate) fn set_presence(&self, sender: u32, presence: Presence) {
        let mut inner = self.lock();
        if let Some(peer) = inner.peers.get_mut(&sender)
            && peer.presence != presence
        {
            peer.presence = presence;
            inner.sync();
        }
    }

    // The database is written before the lock is taken, so that it never delays voice.

    pub(crate) fn create_room(&self, sender: u32, settings: RoomSettings) -> Outcome<()> {
        let settings = valid(settings)?;
        let _changing = self.changing();
        {
            let inner = self.lock();
            inner.manager(sender)?;
            if inner.rooms.len() >= MAX_ROOMS {
                return Err(ErrorCode::TooManyRooms);
            }
        }
        let id = self.store.create_room(&settings)?;
        let mut inner = self.lock();
        let entry = Entry {
            settings,
            player: None,
            guests: HashSet::new(),
        };
        inner.rooms.insert(id, entry);
        inner.sync();
        Ok(())
    }

    pub(crate) fn edit_room(&self, sender: u32, room: u32, settings: RoomSettings) -> Outcome<()> {
        let settings = valid(settings)?;
        let _changing = self.changing();
        let inside: Vec<_> = {
            let inner = self.lock();
            inner.manager(sender)?;
            let entry = inner.rooms.get(&room).ok_or(ErrorCode::NoSuchRoom)?;
            // Making a room private does not throw out those who are in it.
            let closes = settings.private && !entry.settings.private;
            let members = inner.members(room).filter(|_| closes);
            members.map(|(_, peer)| peer.account.user).collect()
        };
        self.store.edit_room(room, &settings, &inside)?;
        let mut inner = self.lock();
        if let Some(entry) = inner.rooms.get_mut(&room) {
            entry.settings = settings;
            entry.guests.extend(inside);
        }
        inner.sync();
        Ok(())
    }

    pub(crate) fn delete_room(&self, sender: u32, room: u32) -> Outcome<()> {
        let _changing = self.changing();
        self.lock().manager(sender)?;
        self.store.delete_room(room)?;
        let mut inner = self.lock();
        inner.rooms.remove(&room);
        inner.sync();
        Ok(())
    }

    pub(crate) fn set_role(&self, sender: u32, user: u32, role: Role) -> Outcome<()> {
        let _changing = self.changing();
        let mine = self.lock().peers.get(&sender).map(|p| p.account.role);
        if mine != Some(Role::Owner) || role == Role::Owner {
            return Err(ErrorCode::NotAllowed);
        }
        self.store.set_role(user, role)?;
        self.lock()
            .change_account(user, |account| account.role = role);
        Ok(())
    }

    /// Whether the sender manages the server and has a higher role than `user`.
    pub(crate) fn outranks(&self, sender: u32, user: u32) -> Outcome<()> {
        let theirs = self.store.person(user)?.map(|account| account.role);
        let inner = self.lock();
        inner.manager(sender)?;
        let mine = inner.peers.get(&sender).map(|peer| peer.account.role);
        if theirs.is_some() && mine > theirs {
            Ok(())
        } else {
            Err(ErrorCode::NotAllowed)
        }
    }

    pub(crate) fn list_people(&self, sender: u32) -> Outcome<()> {
        self.lock().manager(sender)?;
        let people = self.store.people()?;
        let inner = self.lock();
        let online: HashSet<_> = inner.peers.values().map(|peer| peer.account.user).collect();
        let people = people.into_iter().map(|account| Person {
            online: online.contains(&account.user),
            account,
        });
        if let Some(peer) = inner.peers.get(&sender) {
            peer.push(ServerMessage::People(people.collect()));
        }
        Ok(())
    }

    /// Takes someone out of their room.
    pub(crate) fn kick(&self, sender: u32, target: u32) -> Outcome<()> {
        let user = self.lock().peers.get(&target).map(|p| p.account.user);
        // They may have left just now.
        let Some(user) = user else { return Ok(()) };
        self.outranks(sender, user)?;
        self.leave(target);
        Ok(())
    }

    pub(crate) fn remove_account(&self, sender: u32, user: u32) -> Outcome<()> {
        let _changing = self.changing();
        self.outranks(sender, user)?;
        self.store.remove_user(user)?;
        self.disconnect(user, None);
        self.list_people(sender)
    }

    /// Gives an account the password of this hash and signs it out everywhere. The roles
    /// may have changed since the hash was asked for.
    pub(crate) fn reset_password(&self, sender: u32, user: u32, hash: &str) -> Outcome<()> {
        let _changing = self.changing();
        self.outranks(sender, user)?;
        self.store.set_password(user, hash, None)?;
        self.disconnect(user, None);
        Ok(())
    }

    /// Ends the connections of an account, except one. Those whose token is gone do not
    /// come back.
    pub(crate) fn disconnect(&self, user: u32, except: Option<u32>) {
        for (sender, peer) in &self.lock().peers {
            if peer.account.user == user && Some(*sender) != except {
                peer.connection.close(1_u32.into(), SIGNED_OUT);
            }
        }
    }

    pub(crate) fn list_invites(&self, sender: u32) -> Outcome<()> {
        self.lock().manager(sender)?;
        let invites = self.store.invites()?;
        self.send(sender, ServerMessage::Invites(invites));
        Ok(())
    }

    pub(crate) fn revoke_invite(&self, sender: u32, id: u32) -> Outcome<()> {
        self.lock().manager(sender)?;
        self.store.remove_invite(id)?;
        self.list_invites(sender)
    }

    pub(crate) fn create_invite(&self, sender: u32, room: Option<u32>) -> Outcome<()> {
        {
            let inner = self.lock();
            inner.manager(sender)?;
            if room.is_some_and(|room| !inner.rooms.contains_key(&room)) {
                return Err(ErrorCode::NoSuchRoom);
            }
        }
        let code = accounts::code()?;
        self.store.add_invite(&accounts::normal(&code), room)?;
        self.send(sender, ServerMessage::Invite { code, room });
        Ok(())
    }

    /// Returns the private room that the invite opened.
    pub(crate) fn use_invite(&self, user: u32, code: &str) -> Outcome<Option<u32>> {
        let room = self.store.use_invite(user, &accounts::normal(code))?;
        self.admit(user, room);
        Ok(room)
    }

    /// Lets an account into a room after the database did.
    pub(crate) fn admit(&self, user: u32, room: Option<u32>) {
        let mut inner = self.lock();
        if let Some(entry) = room.and_then(|room| inner.rooms.get_mut(&room)) {
            entry.guests.insert(user);
            inner.sync();
        }
    }

    pub(crate) fn set_avatar(&self, user: u32, image: Option<&[u8]>) -> Outcome<()> {
        let _changing = self.changing();
        let avatar = self.store.set_avatar(user, image)?;
        self.lock()
            .change_account(user, |account| account.avatar = avatar);
        Ok(())
    }

    /// Forwards a voice datagram to the rest of the sender's room. Invalid packets,
    /// packets that claim another sender or room, and those over the limit are dropped.
    pub(crate) fn relay(&self, sender: u32, datagram: &Bytes) {
        let Ok(packet) = VoicePacket::decode(datagram) else {
            return;
        };
        let room = packet.header.room;
        let music = packet.header.flags.contains(VoiceFlags::MUSIC);
        let mut inner = self.lock();
        let player = inner.rooms.get(&room).and_then(|room| room.player.as_ref());
        let plays = player.is_some_and(|player| player.sender == sender);
        let Some(peer) = inner.peers.get_mut(&sender) else {
            return;
        };
        if packet.header.sender != sender || peer.room != Some(room) {
            return;
        }
        if music {
            if !plays || !peer.music.take() {
                return;
            }
        } else {
            peer.last_voice = Some(Instant::now());
            if !peer.voice.take() {
                return;
            }
        }
        for (id, peer) in inner.members(room) {
            let hears = !music || peer.listener.as_ref().is_some_and(|l| l.hear);
            if *id != sender && !peer.presence.deafened && hears {
                // Voice is best effort: a peer that cannot take the packet misses it.
                let _ = peer.connection.send_datagram(datagram.clone());
            }
        }
    }

    pub(crate) fn listen_together(&self, sender: u32, hear: bool) {
        let mut inner = self.lock();
        if let Some(peer) = inner.peers.get_mut(&sender) {
            let told = peer
                .listener
                .as_ref()
                .and_then(|listener| listener.told.clone());
            peer.listener = Some(Listener { hear, told });
        }
        inner.tell_players();
    }

    /// Makes the sender the one who plays to their room, or changes what they play.
    pub(crate) fn start_playing(&self, sender: u32, title: Option<String>) -> Outcome<()> {
        let mut inner = self.lock();
        let peer = inner.peers.get_mut(&sender);
        // The others hear every change, which nobody should make them hear all the time.
        let (room, heard) = peer.map_or((None, false), |peer| (peer.room, peer.may_play()));
        let entry = room.and_then(|room| inner.rooms.get_mut(&room));
        let entry = entry.ok_or(ErrorCode::NoSuchRoom)?;
        let turn = match &entry.player {
            Some(player) if player.sender != sender => return Err(ErrorCode::AlreadyPlaying),
            Some(player) => player.turn.wrapping_add(u32::from(heard)),
            None => 0,
        };
        let title = title.and_then(|title| {
            let title = title.chars().filter(|c| !c.is_control());
            let title: String = title.take(MAX_TITLE).collect();
            let title = title.trim();
            (!title.is_empty()).then(|| title.to_owned())
        });
        entry.player = Some(Player {
            sender,
            title,
            turn,
        });
        inner.tell_players();
        Ok(())
    }

    /// Ends what `player` plays. Everyone may end their own, managers that of others.
    pub(crate) fn stop_playing(&self, sender: u32, player: u32) -> Outcome<()> {
        let mut inner = self.lock();
        if sender != player {
            inner.manager(sender)?;
        }
        let mut rooms = inner.rooms.values_mut();
        // They may have stopped just now.
        if let Some(room) = rooms.find(|room| {
            let playing = room.player.as_ref();
            playing.is_some_and(|playing| playing.sender == player)
        }) {
            room.player = None;
        }
        inner.tell_players();
        Ok(())
    }

    /// Tells everyone in the sender's room, the sender too, to play a sound effect.
    pub(crate) fn play_effect(&self, sender: u32, effect: u8) {
        let mut inner = self.lock();
        let Some(peer) = inner.peers.get_mut(&sender) else {
            return;
        };
        let Some(room) = peer.room else { return };
        if !peer.may_play() {
            return;
        }
        for (_, peer) in inner.members(room) {
            peer.offer(ServerMessage::Effect { sender, effect });
        }
    }

    /// Everyone in the sender's room, the sender too, when it may throw something at `to`
    /// now.
    pub(crate) fn throw(&self, sender: u32, to: u32) -> Vec<Connection> {
        let mut inner = self.lock();
        let target = inner.peers.get(&to).and_then(|peer| peer.room);
        let thrower = inner.peers.get_mut(&sender);
        let Some((room, peer)) = target.zip(thrower) else {
            return Vec::new();
        };
        if peer.room != Some(room) || sender == to || !peer.may_play() {
            return Vec::new();
        }
        let members = inner.members(room);
        members.map(|(_, peer)| peer.connection.clone()).collect()
    }

    /// Tells every client who speaks in the rooms it can see, when that changed.
    pub(crate) fn broadcast_speakers(&self) {
        let mut inner = self.lock();
        let speaking: Vec<(u32, u32)> = inner
            .peers
            .iter()
            .filter(|(_, peer)| peer.last_voice.is_some_and(|t| t.elapsed() < SPEAKING))
            .filter_map(|(sender, peer)| Some((*sender, peer.room?)))
            .collect();
        let Inner { peers, rooms, .. } = &mut *inner;
        for peer in peers.values_mut() {
            let admits = |room| {
                rooms
                    .get(room)
                    .is_some_and(|entry| entry.admits(&peer.account))
            };
            let heard = speaking.iter().filter(|(_, room)| admits(room));
            let heard: Vec<_> = heard.map(|(sender, _)| *sender).collect();
            if peer.told != heard {
                peer.told.clone_from(&heard);
                peer.push(ServerMessage::Speaking(heard));
            }
        }
    }

    /// Sends link quality to every room. Clients in no room get an empty list, so that
    /// everyone can tell a silent link from a dead one.
    pub(crate) fn broadcast_stats(&self) {
        let mut inner = self.lock();
        let mut rooms: HashMap<u32, Vec<LinkStats>> = HashMap::new();
        for (sender, peer) in &mut inner.peers {
            peer.check();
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

fn valid(mut settings: RoomSettings) -> Outcome<RoomSettings> {
    settings.name = settings.name.trim().to_owned();
    let name = &settings.name;
    let length = name.chars().count();
    let named = (1..=MAX_ROOM_NAME).contains(&length) && !name.chars().any(char::is_control);
    let sized = (2..=MAX_ROOM_MEMBERS).contains(&usize::from(settings.capacity));
    if named && sized {
        Ok(settings)
    } else {
        Err(ErrorCode::InvalidRoom)
    }
}

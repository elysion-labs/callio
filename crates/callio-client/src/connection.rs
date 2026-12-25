//! Connecting, reconnecting, and the control stream.

use std::{cell::Cell, sync::mpsc as std_mpsc, time::Duration};

use callio_proto::{ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage};
use callio_transport::{ConnectError, ControlReceiver, ControlSender, client_endpoint, connect};
use quinn::{Connection, Endpoint};
use tokio::{
    net::lookup_host,
    sync::mpsc::UnboundedReceiver,
    time::{sleep, timeout},
};
use tracing::debug;

use crate::{
    ClientConfig, ConnectionState, Failure, Link, MemberState, Shared, update,
    voice::{self, VoiceLink},
};

/// Limit for one attempt, including the greeting.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// The server sends something every two seconds. Waiting for QUIC's own timeout of 15
/// seconds would make every interruption that long.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const FIRST_DELAY: Duration = Duration::from_millis(250);
const MAX_DELAY: Duration = Duration::from_secs(10);

type Rooms = UnboundedReceiver<Option<u32>>;

enum End {
    /// The user closed the client.
    Closed,
    /// The connection broke. Trying again may help.
    Lost,
    /// Trying again cannot help.
    Failed(Failure),
}

struct Session {
    endpoint: Endpoint,
    connection: Connection,
    control_out: ControlSender,
    control_in: ControlReceiver,
    me: u32,
}

pub(crate) struct Connector {
    config: ClientConfig,
    shared: Shared,
    voice: std_mpsc::Sender<voice::Command>,
    /// The room to be in, kept across connections.
    wanted: Cell<Option<u32>>,
}

impl Connector {
    pub(crate) fn new(
        config: ClientConfig,
        shared: Shared,
        voice: std_mpsc::Sender<voice::Command>,
    ) -> Self {
        Self {
            config,
            shared,
            voice,
            wanted: Cell::new(None),
        }
    }

    pub(crate) async fn run(self, mut rooms: Rooms) {
        let mut attempt = 0;
        loop {
            let end = match self.while_open(&mut rooms, self.connect(attempt)).await {
                Some(Ok(session)) => {
                    attempt = 0;
                    self.serve(session, &mut rooms).await
                }
                Some(Err(end)) => end,
                None => End::Closed,
            };
            self.tell(voice::Command::Link(None));
            match end {
                End::Closed => return,
                End::Failed(failure) => {
                    self.tell(voice::Command::Active(false));
                    update(&self.shared, |s| {
                        s.connection = ConnectionState::Failed(failure);
                        s.me = None;
                        s.room = None;
                        s.members.clear();
                    });
                    return;
                }
                End::Lost => {}
            }
            attempt += 1;
            update(&self.shared, |s| {
                if s.connection != ConnectionState::Connecting {
                    s.connection = ConnectionState::Reconnecting { attempt };
                }
                for member in s.members.values_mut() {
                    member.link = None;
                    member.speaking = false;
                }
            });
            let delay = sleep(retry_delay(attempt, fastrand::f32()));
            if self.while_open(&mut rooms, delay).await.is_none() {
                return;
            }
        }
    }

    fn tell(&self, command: voice::Command) {
        // The worker outlives the connection, except while the client closes.
        let _ = self.voice.send(command);
    }

    /// Remembers room changes while `work` runs. `None` means that the client closed.
    async fn while_open<T>(&self, rooms: &mut Rooms, work: impl Future<Output = T>) -> Option<T> {
        tokio::pin!(work);
        loop {
            tokio::select! {
                result = &mut work => return Some(result),
                room = rooms.recv() => self.wanted.set(room?),
            }
        }
    }

    async fn connect(&self, attempt: u32) -> Result<Session, End> {
        match timeout(CONNECT_TIMEOUT, self.greet(attempt)).await {
            Ok(result) => result,
            Err(_) => Err(End::Lost),
        }
    }

    async fn greet(&self, attempt: u32) -> Result<Session, End> {
        let lost = |error: &dyn std::fmt::Display| {
            debug!("connection attempt failed: {error}");
            End::Lost
        };
        let addresses: Vec<_> = lookup_host(&self.config.server)
            .await
            .map_err(|e| lost(&e))?
            .collect();
        // A host may have addresses that do not work here, so attempts take turns.
        let address = *addresses
            .get(attempt as usize % addresses.len().max(1))
            .ok_or(End::Lost)?;
        let endpoint = client_endpoint(address).map_err(|e| lost(&e))?;
        let connection = connect(&endpoint, address, self.config.fingerprint)
            .await
            .map_err(|error| match error {
                ConnectError::FingerprintMismatch => End::Failed(Failure::FingerprintMismatch),
                error => lost(&error),
            })?;
        let (send, recv) = connection.open_bi().await.map_err(|e| lost(&e))?;
        let mut control_out = ControlSender::new(send);
        let mut control_in = ControlReceiver::new(recv);
        let hello = ClientMessage::Hello {
            version: PROTOCOL_VERSION,
            name: self.config.name.clone(),
        };
        control_out.send(&hello).await.map_err(|e| lost(&e))?;
        match control_in.recv().await.map_err(|e| lost(&e))? {
            Some(ServerMessage::Welcome { sender, .. }) => Ok(Session {
                endpoint,
                connection,
                control_out,
                control_in,
                me: sender,
            }),
            Some(ServerMessage::Error { code }) => Err(End::Failed(Failure::Refused(code))),
            _ => Err(End::Lost),
        }
    }

    async fn serve(&self, session: Session, rooms: &mut Rooms) -> End {
        let Session {
            endpoint,
            connection,
            mut control_out,
            mut control_in,
            me,
        } = session;
        update(&self.shared, |s| {
            s.connection = ConnectionState::Online;
            s.me = Some(me);
            s.room = None;
            s.members.clear();
        });

        let requests = async {
            if let Some(room) = self.wanted.get()
                && control_out
                    .send(&ClientMessage::Join { room })
                    .await
                    .is_err()
            {
                return End::Lost;
            }
            while let Some(room) = rooms.recv().await {
                self.wanted.set(room);
                let message = match room {
                    Some(room) => ClientMessage::Join { room },
                    None => {
                        self.left();
                        ClientMessage::Leave
                    }
                };
                update(&self.shared, |s| s.refused = None);
                if control_out.send(&message).await.is_err() {
                    return End::Lost;
                }
            }
            End::Closed
        };
        let replies = async {
            loop {
                match timeout(SILENCE_TIMEOUT, control_in.recv()).await {
                    Ok(Ok(Some(message))) => self.handle(message, &connection, me),
                    _ => return End::Lost,
                }
            }
        };
        let voice = async {
            while let Ok(datagram) = connection.read_datagram().await {
                self.tell(voice::Command::Packet(datagram));
            }
            End::Lost
        };
        let end = tokio::select! {
            end = requests => end,
            end = replies => end,
            end = voice => end,
        };
        connection.close(0_u32.into(), b"");
        if matches!(end, End::Closed) {
            let _ = timeout(CLOSE_TIMEOUT, endpoint.wait_idle()).await;
        }
        end
    }

    fn left(&self) {
        self.tell(voice::Command::Active(false));
        self.tell(voice::Command::Link(None));
        update(&self.shared, |s| {
            s.room = None;
            s.members.clear();
        });
    }

    fn handle(&self, message: ServerMessage, connection: &Connection, me: u32) {
        let new = |name| MemberState {
            name,
            link: None,
            speaking: false,
        };
        match message {
            // An answer to a join that the user has since replaced is out of date.
            ServerMessage::Joined { room, members } if self.wanted.get() == Some(room) => {
                self.tell(voice::Command::Active(true));
                self.tell(voice::Command::Link(Some(VoiceLink {
                    connection: connection.clone(),
                    room,
                    me,
                })));
                for member in members.iter().filter(|member| member.sender != me) {
                    self.tell(voice::Command::AddSpeaker(member.sender));
                }
                update(&self.shared, |s| {
                    s.room = Some(room);
                    s.members = members
                        .into_iter()
                        .map(|member| (member.sender, new(member.name)))
                        .collect();
                });
            }
            ServerMessage::MemberJoined(member) => {
                update(&self.shared, |s| {
                    if s.room.is_some() {
                        self.tell(voice::Command::AddSpeaker(member.sender));
                        s.members.insert(member.sender, new(member.name));
                    }
                });
            }
            ServerMessage::MemberLeft { sender } => {
                self.tell(voice::Command::RemoveSpeaker(sender));
                update(&self.shared, |s| drop(s.members.remove(&sender)));
            }
            ServerMessage::Stats(stats) => update(&self.shared, |s| {
                for entry in stats {
                    if let Some(member) = s.members.get_mut(&entry.sender) {
                        member.link = Some(Link {
                            rtt_ms: entry.rtt_ms,
                            loss_permille: entry.loss_permille,
                        });
                    }
                }
            }),
            ServerMessage::Error { code } => update(&self.shared, |s| {
                if code == ErrorCode::RoomFull {
                    // The server kept this client where it was.
                    self.wanted.set(s.room);
                }
                s.refused = Some(code);
            }),
            ServerMessage::Joined { .. } | ServerMessage::Welcome { .. } => {}
        }
    }
}

/// Doubles from 250 ms to 10 s. `random`, from 0 to 1, shortens the delay by up to half
/// so that clients do not all return at once.
fn retry_delay(attempt: u32, random: f32) -> Duration {
    let doubled = FIRST_DELAY.saturating_mul(1 << attempt.saturating_sub(1).min(10));
    doubled.min(MAX_DELAY).mul_f32(1.0 - random / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_doubles_up_to_ten_seconds() {
        let delays: Vec<_> = [1, 2, 3, 6, 7, u32::MAX]
            .map(|attempt| retry_delay(attempt, 0.0).as_millis())
            .into();
        assert_eq!(delays, [250, 500, 1_000, 8_000, 10_000, 10_000]);
        assert_eq!(retry_delay(1, 1.0), Duration::from_millis(125));
    }
}

//! The Callio server: forwards voice between the members of a room without decoding it.

mod session;
mod state;

use std::{io, net::SocketAddr, sync::Arc, time::Duration};

use callio_transport::{ServerIdentity, server_endpoint};
use quinn::Endpoint;
use tokio::{task::JoinSet, time::MissedTickBehavior};

use crate::state::State;

/// Most members one room holds.
pub const MAX_ROOM_MEMBERS: usize = 32;

const STATS_INTERVAL: Duration = Duration::from_secs(2);

/// A bound server.
pub struct Server {
    endpoint: Endpoint,
    state: Arc<State>,
}

impl Server {
    /// Binds the server's UDP socket.
    ///
    /// # Errors
    ///
    /// Fails when the address is in use or the identity is not valid.
    pub fn bind(addr: SocketAddr, identity: &ServerIdentity) -> io::Result<Self> {
        Ok(Self {
            endpoint: server_endpoint(addr, identity)?,
            state: Arc::default(),
        })
    }

    /// The address the server listens on.
    ///
    /// # Errors
    ///
    /// Fails when the system cannot report the socket's address.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.endpoint.local_addr()
    }

    /// Serves connections until the future is dropped, which disconnects every client.
    pub async fn run(self) {
        let mut stats = tokio::time::interval(STATS_INTERVAL);
        stats.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut sessions = JoinSet::new();
        loop {
            tokio::select! {
                incoming = self.endpoint.accept() => {
                    let Some(incoming) = incoming else { return };
                    sessions.spawn(session::serve(incoming, Arc::clone(&self.state)));
                }
                Some(_) = sessions.join_next() => {}
                _ = stats.tick() => self.state.broadcast_stats(),
            }
        }
    }
}

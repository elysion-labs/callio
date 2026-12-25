//! The Callio server: accounts, rooms, and voice forwarded without decoding it.

mod accounts;
mod session;
mod state;
mod store;

use std::{io, net::SocketAddr, sync::Arc, time::Duration};

use callio_transport::{ServerIdentity, server_endpoint};
use quinn::{Connection, Endpoint};
use tokio::{
    task::JoinSet,
    time::{MissedTickBehavior, interval},
};

pub use crate::store::{Store, StoreError};
use crate::{accounts::Accounts, state::State, store::Outcome};

/// Most members one room holds.
pub const MAX_ROOM_MEMBERS: usize = 32;
/// Most rooms. With [`MAX_CLIENTS`] it keeps the list of rooms within one frame.
pub const MAX_ROOMS: usize = 64;
/// Most clients at once.
pub const MAX_CLIENTS: usize = 300;

const STATS_INTERVAL: Duration = Duration::from_secs(2);
const SPEAKERS_INTERVAL: Duration = Duration::from_millis(200);

/// What the owner of the machine decides.
#[derive(Debug, Clone)]
pub struct Options {
    /// The server's name.
    pub name: String,
    /// Let anyone register without an invite.
    pub open: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            name: "Callio".to_owned(),
            open: false,
        }
    }
}

/// What every session uses.
struct Shared {
    store: Arc<Store>,
    accounts: Accounts,
    state: State,
}

/// A bound server.
pub struct Server {
    endpoint: Endpoint,
    shared: Arc<Shared>,
}

impl Server {
    /// Binds the server's UDP socket.
    ///
    /// # Errors
    ///
    /// Fails when the address is in use, the identity is not valid or the store cannot
    /// be read.
    pub fn bind(
        addr: SocketAddr,
        identity: &ServerIdentity,
        store: Arc<Store>,
        options: Options,
    ) -> io::Result<Self> {
        let accounts = Accounts::new(Arc::clone(&store), options.name, options.open)
            .map_err(|_| io::Error::other("could not read the accounts"))?;
        let state = State::new(Arc::clone(&store)).map_err(io::Error::other)?;
        Ok(Self {
            endpoint: server_endpoint(addr, identity)?,
            shared: Arc::new(Shared {
                store,
                accounts,
                state,
            }),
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

    /// The code that creates the owner's account, until there is one.
    #[must_use]
    pub fn setup_code(&self) -> Option<&str> {
        self.shared.accounts.setup_code()
    }

    /// Serves connections until the future is dropped, which disconnects every client.
    pub async fn run(self) {
        let mut stats = interval(STATS_INTERVAL);
        let mut speakers = interval(SPEAKERS_INTERVAL);
        for ticks in [&mut stats, &mut speakers] {
            ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        }
        let mut sessions = JoinSet::new();
        loop {
            tokio::select! {
                incoming = self.endpoint.accept() => {
                    let Some(incoming) = incoming else { return };
                    sessions.spawn(session::serve(incoming, Arc::clone(&self.shared)));
                }
                Some(_) = sessions.join_next() => {}
                _ = stats.tick() => self.shared.state.broadcast_stats(),
                _ = speakers.tick() => self.shared.state.broadcast_speakers(),
            }
        }
    }
}

impl Shared {
    fn use_invite(&self, connection: &Connection, user: u32, code: &str) -> Outcome<()> {
        let address = connection.remote_address().ip();
        self.accounts
            .limited(address, || self.state.use_invite(user, code))
    }
}

//! The first steps on a connection: the greeting and signing in.

use std::{fmt::Display, io, net::SocketAddr, thread, time::Duration};

use callio_proto::{
    Account, Auth, ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerInfo, ServerMessage, Token,
};
use callio_transport::{
    ConnectError, ControlReceiver, ControlSender, Fingerprint, client_endpoint, connect,
};
use quinn::{Connection, Endpoint};
use tokio::{net::lookup_host, sync::oneshot, task::JoinSet, time::timeout};
use tracing::debug;

/// Limit for one attempt to connect, with all addresses of the host.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long an address may take before the next one is tried beside it.
const HEAD_START: Duration = Duration::from_millis(250);
/// Checking a password takes the server a moment, more so when it is busy.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// Why signing in did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInError {
    /// The server does not answer.
    Unreachable,
    /// The server's certificate is not the trusted one.
    FingerprintMismatch,
    /// The server refused.
    Refused(ErrorCode),
}

/// Where a server is and how to recognize it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddress {
    /// Host and port, such as `voice.example.com:7340`.
    pub host: String,
    /// The certificate to trust.
    pub fingerprint: Fingerprint,
}

/// A connection that was greeted but is not signed in.
pub(crate) struct Greeted {
    pub(crate) endpoint: Endpoint,
    pub(crate) connection: Connection,
    pub(crate) control_out: ControlSender,
    pub(crate) control_in: ControlReceiver,
    pub(crate) info: ServerInfo,
}

pub(crate) struct Welcome {
    pub(crate) sender: u32,
    pub(crate) account: Account,
    pub(crate) token: Option<Token>,
}

/// Connects and exchanges versions. Attempts begin with another address of the host each.
pub(crate) async fn greet(server: &ServerAddress, attempt: u32) -> Result<Greeted, SignInError> {
    timeout(CONNECT_TIMEOUT, async {
        let addresses = lookup_host(&server.host).await.map_err(lost)?;
        let mut addresses: Vec<_> = addresses.collect();
        let first = attempt as usize % addresses.len().max(1);
        addresses.rotate_left(first);
        greet_any(addresses, server.fingerprint).await
    })
    .await
    .unwrap_or(Err(SignInError::Unreachable))
}

/// Greets the first of the addresses that answers. A host may have some that do not work
/// here, such as `::1` of a server that only listens on `127.0.0.1`, and those may not even
/// tell. So the next one gets its chance soon, while the others go on.
///
/// Only silence is passed over: a wrong certificate or a refusal is the answer.
async fn greet_any(
    addresses: Vec<SocketAddr>,
    fingerprint: Fingerprint,
) -> Result<Greeted, SignInError> {
    let mut addresses = addresses.into_iter().peekable();
    // Dropping it ends those that are still under way.
    let mut attempts = JoinSet::new();
    loop {
        if let Some(address) = addresses.next() {
            attempts.spawn(greet_at(address, fingerprint));
        }
        let ended = if addresses.peek().is_some() {
            match timeout(HEAD_START, attempts.join_next()).await {
                Ok(ended) => ended,
                Err(_) => continue,
            }
        } else {
            attempts.join_next().await
        };
        match ended {
            Some(Ok(Err(SignInError::Unreachable))) => {}
            Some(Ok(answer)) => return answer,
            Some(Err(error)) => debug!("a connection attempt broke: {error}"),
            None => return Err(SignInError::Unreachable),
        }
    }
}

async fn greet_at(address: SocketAddr, fingerprint: Fingerprint) -> Result<Greeted, SignInError> {
    let endpoint = client_endpoint(address).map_err(lost)?;
    let connection =
        connect(&endpoint, address, fingerprint)
            .await
            .map_err(|error| match error {
                ConnectError::FingerprintMismatch => SignInError::FingerprintMismatch,
                error => lost(error),
            })?;
    let (send, recv) = connection.open_bi().await.map_err(lost)?;
    let mut control_out = ControlSender::new(send);
    let mut control_in = ControlReceiver::new(recv);
    let version = PROTOCOL_VERSION;
    let hello = ClientMessage::Hello { version };
    control_out.send(&hello).await.map_err(lost)?;
    match control_in.recv().await.map_err(lost)? {
        Some(ServerMessage::Greeting(info)) => Ok(Greeted {
            endpoint,
            connection,
            control_out,
            control_in,
            info,
        }),
        Some(ServerMessage::Error { code }) => Err(SignInError::Refused(code)),
        _ => Err(SignInError::Unreachable),
    }
}

impl Greeted {
    pub(crate) async fn sign_in(&mut self, auth: Auth) -> Result<Welcome, SignInError> {
        let answer = timeout(SIGN_IN_TIMEOUT, async {
            let message = ClientMessage::Auth(auth);
            self.control_out.send(&message).await.map_err(lost)?;
            self.control_in.recv().await.map_err(lost)
        });
        match answer.await.unwrap_or(Err(SignInError::Unreachable))? {
            Some(ServerMessage::Welcome {
                sender,
                account,
                token,
            }) => Ok(Welcome {
                sender,
                account,
                token,
            }),
            Some(ServerMessage::Error { code }) => Err(SignInError::Refused(code)),
            _ => Err(SignInError::Unreachable),
        }
    }

    pub(crate) async fn close(self) {
        self.connection.close(0_u32.into(), b"");
        let _ = timeout(CLOSE_TIMEOUT, self.endpoint.wait_idle()).await;
    }
}

fn lost(error: impl Display) -> SignInError {
    debug!("connection attempt failed: {error}");
    SignInError::Unreachable
}

/// Asks a server what it is, before signing in. The answer can be awaited in any
/// runtime.
///
/// # Errors
///
/// Fails when the system cannot start a thread.
pub fn look_up(
    server: ServerAddress,
) -> io::Result<oneshot::Receiver<Result<ServerInfo, SignInError>>> {
    in_background(async move {
        let greeted = greet(&server, 0).await?;
        let info = greeted.info.clone();
        greeted.close().await;
        Ok(info)
    })
}

/// Creates an account or signs in to one. The token starts a [`Client`](crate::Client).
///
/// # Errors
///
/// Fails when the system cannot start a thread.
pub fn sign_in(
    server: ServerAddress,
    auth: Auth,
) -> io::Result<oneshot::Receiver<Result<(Account, Token), SignInError>>> {
    in_background(async move {
        let given = match &auth {
            Auth::Token(token) => Some(*token),
            Auth::Register { .. } | Auth::Password { .. } => None,
        };
        let mut greeted = greet(&server, 0).await?;
        let welcome = greeted.sign_in(auth).await;
        greeted.close().await;
        let welcome = welcome?;
        let token = welcome.token.or(given).ok_or(SignInError::Unreachable)?;
        Ok((welcome.account, token))
    })
}

fn in_background<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> io::Result<oneshot::Receiver<T>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (answer, receiver) = oneshot::channel();
    thread::Builder::new()
        .name("callio-sign-in".to_owned())
        // Nobody waits any more when the user went back.
        .spawn(move || drop(answer.send(runtime.block_on(work))))?;
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use std::{net::UdpSocket, sync::Arc};

    use callio_server::{Options, Server, Store};
    use callio_transport::ServerIdentity;

    use super::*;

    /// A server that runs as long as the test.
    fn serve(identity: &ServerIdentity) -> SocketAddr {
        let store = Arc::new(Store::in_memory().unwrap());
        let address = "127.0.0.1:0".parse().unwrap();
        let server = Server::bind(address, identity, store, Options::default()).unwrap();
        let address = server.local_addr().unwrap();
        tokio::spawn(server.run());
        address
    }

    #[tokio::test]
    async fn an_address_that_does_not_answer_gives_way_to_the_next() {
        let identity = ServerIdentity::generate().unwrap();
        let works = serve(&identity);
        // It takes everything and answers nothing.
        let silent = [(); 2].map(|()| UdpSocket::bind("127.0.0.1:0").unwrap());
        let [first, second] = silent.each_ref().map(|s| s.local_addr().unwrap());
        let found = greet_any(vec![first, second, works], identity.fingerprint());
        let found = timeout(CONNECT_TIMEOUT, found).await;
        assert!(found.expect("in time").is_ok());
        let none = greet_any(Vec::new(), identity.fingerprint()).await;
        assert_eq!(none.err(), Some(SignInError::Unreachable));
    }

    /// Where the name also stands for `::1`, that comes first and nothing listens there.
    #[tokio::test]
    async fn a_name_is_enough_whatever_it_stands_for() {
        let identity = ServerIdentity::generate().unwrap();
        let host = format!("localhost:{}", serve(&identity).port());
        let fingerprint = identity.fingerprint();
        let found = look_up(ServerAddress { host, fingerprint });
        assert!(found.unwrap().await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn a_wrong_certificate_is_not_passed_over() {
        let identity = ServerIdentity::generate().unwrap();
        let other = serve(&ServerIdentity::generate().unwrap());
        let works = serve(&identity);
        let found = greet_any(vec![other, works], identity.fingerprint()).await;
        assert_eq!(found.err(), Some(SignInError::FingerprintMismatch));
    }
}

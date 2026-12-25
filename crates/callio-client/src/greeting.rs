//! The first steps on a connection: the greeting and signing in.

use std::{fmt::Display, io, thread, time::Duration};

use callio_proto::{
    Account, Auth, ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerInfo, ServerMessage, Token,
};
use callio_transport::{
    ConnectError, ControlReceiver, ControlSender, Fingerprint, client_endpoint, connect,
};
use quinn::{Connection, Endpoint};
use tokio::{net::lookup_host, sync::oneshot, time::timeout};
use tracing::debug;

/// Limit for one attempt to connect.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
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

/// Connects and exchanges versions. A host may have addresses that do not work here,
/// so attempts take turns.
pub(crate) async fn greet(server: &ServerAddress, attempt: u32) -> Result<Greeted, SignInError> {
    timeout(CONNECT_TIMEOUT, async {
        let addresses: Vec<_> = lookup_host(&server.host).await.map_err(lost)?.collect();
        let address = *addresses
            .get(attempt as usize % addresses.len().max(1))
            .ok_or(SignInError::Unreachable)?;
        let endpoint = client_endpoint(address).map_err(lost)?;
        let connection = connect(&endpoint, address, server.fingerprint)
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
    })
    .await
    .unwrap_or(Err(SignInError::Unreachable))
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

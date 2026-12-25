//! QUIC endpoints and control-stream framing shared by the client and server.

mod control;
mod endpoint;
mod identity;

pub use control::{ControlError, ControlReceiver, ControlSender};
pub use endpoint::{ConnectError, client_endpoint, connect, server_endpoint};
pub use identity::{Fingerprint, IdentityError, ParseFingerprintError, ServerIdentity};

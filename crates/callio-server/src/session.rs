//! One client connection, from handshake to disconnect.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail};
use callio_proto::{ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage};
use callio_transport::{ControlReceiver, ControlSender};
use quinn::{Connection, Incoming};
use tokio::{sync::mpsc, time::timeout};
use tracing::{debug, info};

use crate::state::{OUTBOX, State};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const REFUSAL_GRACE: Duration = Duration::from_secs(1);
const MAX_NAME_CHARS: usize = 32;

/// Removes the client when its session ends in any way, including a panic.
struct Registration<'a> {
    state: &'a State,
    sender: u32,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.state.remove(self.sender);
    }
}

pub(crate) async fn serve(incoming: Incoming, state: Arc<State>) {
    if let Err(error) = run(incoming, &state).await {
        debug!("session ended: {error:#}");
    }
}

async fn run(incoming: Incoming, state: &State) -> anyhow::Result<()> {
    let connection = incoming.await.context("handshake")?;
    let (mut control_out, mut control_in, name) = timeout(HELLO_TIMEOUT, greet(&connection))
        .await
        .context("no hello in time")??;

    let (outbox, mut messages) = mpsc::channel(OUTBOX);
    let sender = state.add(name, connection.clone(), outbox);
    let _registration = Registration { state, sender };
    info!(sender, "client connected");
    let welcome = ServerMessage::Welcome {
        version: PROTOCOL_VERSION,
        sender,
    };
    control_out.send(&welcome).await?;

    let requests = async {
        while let Some(message) = control_in.recv().await? {
            match message {
                ClientMessage::Join { room } => state.join(sender, room),
                ClientMessage::Leave => state.leave(sender),
                ClientMessage::Hello { .. } => bail!("a second hello"),
            }
        }
        Ok(())
    };
    let voice = async {
        loop {
            state.relay(sender, &connection.read_datagram().await?);
        }
    };
    let replies = async {
        while let Some(message) = messages.recv().await {
            control_out.send(&message).await?;
        }
        Ok(())
    };
    let result = tokio::select! {
        result = requests => result,
        result = voice => result,
        result = replies => result,
    };
    info!(sender, "client disconnected");
    result
}

async fn greet(
    connection: &Connection,
) -> anyhow::Result<(ControlSender, ControlReceiver, String)> {
    let (send, recv) = connection.accept_bi().await?;
    let mut control_out = ControlSender::new(send);
    let mut control_in = ControlReceiver::new(recv);
    let code = match control_in.recv().await? {
        Some(ClientMessage::Hello { version, .. }) if version != PROTOCOL_VERSION => {
            ErrorCode::UnsupportedVersion
        }
        Some(ClientMessage::Hello { name, .. }) => {
            let name = name.trim();
            let printable = !name.chars().any(char::is_control);
            if !name.is_empty() && name.chars().count() <= MAX_NAME_CHARS && printable {
                return Ok((control_out, control_in, name.to_owned()));
            }
            ErrorCode::InvalidName
        }
        _ => ErrorCode::UnexpectedMessage,
    };
    control_out.send(&ServerMessage::Error { code }).await?;
    // Closing at once could discard the reason before it is delivered.
    let _ = timeout(REFUSAL_GRACE, connection.closed()).await;
    bail!("refused: {code:?}")
}

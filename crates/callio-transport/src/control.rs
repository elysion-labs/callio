//! Length-prefixed control messages on a QUIC stream.

use callio_proto::{FrameError, MAX_FRAME, decode_frame, encode_frame};
use quinn::{ReadExactError, RecvStream, SendStream, WriteError};
use serde::{Serialize, de::DeserializeOwned};
use thiserror::Error;

/// The control stream failed or carried an invalid message.
#[derive(Debug, Error)]
pub enum ControlError {
    /// The message is invalid.
    #[error(transparent)]
    Frame(#[from] FrameError),
    /// Reading failed, or the stream ended inside a message.
    #[error("could not read the control stream")]
    Read(#[from] ReadExactError),
    /// Writing failed.
    #[error("could not write the control stream")]
    Write(#[from] WriteError),
}

/// The sending half of the control stream.
pub struct ControlSender(SendStream);

impl ControlSender {
    /// Wraps a QUIC stream.
    #[must_use]
    pub fn new(stream: SendStream) -> Self {
        Self(stream)
    }

    /// Sends one message. Not cancel safe: a dropped call may leave a partial message.
    ///
    /// # Errors
    ///
    /// Fails when the message is too large or the connection is lost.
    pub async fn send<T: Serialize>(&mut self, message: &T) -> Result<(), ControlError> {
        let body = encode_frame(message)?;
        let len = u32::try_from(body.len()).map_err(|_| FrameError::TooLarge(body.len()))?;
        let mut framed = Vec::with_capacity(4 + body.len());
        framed.extend_from_slice(&len.to_be_bytes());
        framed.extend_from_slice(&body);
        self.0.write_all(&framed).await?;
        Ok(())
    }

    /// Tells the peer that nothing more follows.
    pub fn finish(&mut self) {
        // It fails only when the stream is closed already.
        let _ = self.0.finish();
    }
}

/// The receiving half of the control stream.
pub struct ControlReceiver(RecvStream);

impl ControlReceiver {
    /// Wraps a QUIC stream.
    #[must_use]
    pub fn new(stream: RecvStream) -> Self {
        Self(stream)
    }

    /// Receives one message, or `None` when the peer finished the stream.
    /// Not cancel safe: a dropped call may lose part of a message.
    ///
    /// # Errors
    ///
    /// Fails when a message is invalid or the connection is lost.
    pub async fn recv<T: DeserializeOwned>(&mut self) -> Result<Option<T>, ControlError> {
        let mut prefix = [0; 4];
        match self.0.read_exact(&mut prefix).await {
            Ok(()) => {}
            Err(ReadExactError::FinishedEarly(0)) => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let len = u32::from_be_bytes(prefix) as usize;
        if len > MAX_FRAME {
            return Err(FrameError::TooLarge(len).into());
        }
        let mut body = vec![0; len];
        self.0.read_exact(&mut body).await?;
        Ok(Some(decode_frame(&body)?))
    }
}

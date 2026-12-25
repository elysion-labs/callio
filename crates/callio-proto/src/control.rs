//! Control messages, sent on one long-lived bidirectional stream.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

/// Largest encoded control message in bytes.
pub const MAX_FRAME: usize = 65_536;

/// A message from a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMessage {
    /// The first message of a connection.
    Hello {
        /// The client's [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION).
        version: u16,
        /// Display name.
        name: String,
    },
    /// Enters a room, leaving the current one.
    Join {
        /// Room to enter.
        room: u32,
    },
    /// Leaves the current room.
    Leave,
}

/// A message from the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMessage {
    /// Accepts a [`ClientMessage::Hello`].
    Welcome {
        /// The server's protocol version.
        version: u16,
        /// Identifier for this client's voice packets.
        sender: u32,
    },
    /// Confirms a join.
    Joined {
        /// Room that was entered.
        room: u32,
        /// Everyone in the room, including this client.
        members: Vec<Member>,
    },
    /// Someone entered the room.
    MemberJoined(Member),
    /// Someone left the room.
    MemberLeft {
        /// Who left.
        sender: u32,
    },
    /// Link quality of the room's members, or nothing outside a room. Sent every two
    /// seconds, so its absence means that the link is dead.
    Stats(Vec<LinkStats>),
    /// The request was refused.
    Error {
        /// Why it was refused.
        code: ErrorCode,
    },
}

/// Why the server refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    /// The protocol versions are not compatible.
    UnsupportedVersion,
    /// The name is empty or too long.
    InvalidName,
    /// The message is not allowed now.
    UnexpectedMessage,
    /// The room is at its limit.
    RoomFull,
}

/// A participant in a room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// Identifier in voice packets.
    pub sender: u32,
    /// Display name.
    pub name: String,
}

/// Quality of the link between one member and the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkStats {
    /// Whose link this is.
    pub sender: u32,
    /// Round-trip time in milliseconds.
    pub rtt_ms: u32,
    /// Lost packets per thousand.
    pub loss_permille: u16,
}

/// A control message that cannot be encoded or decoded.
#[derive(Debug, Error)]
pub enum FrameError {
    /// The message is over [`MAX_FRAME`].
    #[error("control message of {0} bytes is too large")]
    TooLarge(usize),
    /// Bytes are left after the message.
    #[error("control message has {0} trailing bytes")]
    TrailingBytes(usize),
    /// The bytes are not a valid message.
    #[error("invalid control message")]
    Codec(#[from] postcard::Error),
}

/// Encodes a control message, without a length prefix.
///
/// # Errors
///
/// Fails when the encoded message is over [`MAX_FRAME`].
pub fn encode_frame<T: Serialize>(message: &T) -> Result<Vec<u8>, FrameError> {
    let bytes = postcard::to_stdvec(message)?;
    if bytes.len() > MAX_FRAME {
        return Err(FrameError::TooLarge(bytes.len()));
    }
    Ok(bytes)
}

/// Decodes one whole control message.
///
/// # Errors
///
/// Fails when the bytes are over [`MAX_FRAME`] or are not exactly one message.
pub fn decode_frame<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, FrameError> {
    if bytes.len() > MAX_FRAME {
        return Err(FrameError::TooLarge(bytes.len()));
    }
    let (message, rest) = postcard::take_from_bytes(bytes)?;
    if !rest.is_empty() {
        return Err(FrameError::TrailingBytes(rest.len()));
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined() -> ServerMessage {
        ServerMessage::Joined {
            room: 7,
            members: vec![Member {
                sender: 1,
                name: "小明".into(),
            }],
        }
    }

    #[test]
    fn round_trips() {
        let bytes = encode_frame(&joined()).unwrap();
        assert_eq!(decode_frame::<ServerMessage>(&bytes).unwrap(), joined());
    }

    #[test]
    fn rejects_truncated_and_trailing_bytes() {
        let mut bytes = encode_frame(&joined()).unwrap();
        for len in 0..bytes.len() {
            assert!(decode_frame::<ServerMessage>(&bytes[..len]).is_err());
        }
        bytes.push(0);
        assert!(matches!(
            decode_frame::<ServerMessage>(&bytes),
            Err(FrameError::TrailingBytes(1))
        ));
    }

    #[test]
    fn rejects_oversized_messages() {
        let hello = ClientMessage::Hello {
            version: 1,
            name: "x".repeat(MAX_FRAME),
        };
        assert!(matches!(encode_frame(&hello), Err(FrameError::TooLarge(_))));
        assert!(matches!(
            decode_frame::<ClientMessage>(&vec![0; MAX_FRAME + 1]),
            Err(FrameError::TooLarge(_))
        ));
    }

    #[test]
    fn a_huge_claimed_length_does_not_allocate() {
        // Joined, room 0, then a member count near u32::MAX with no members.
        let bytes = [1, 0, 0xff, 0xff, 0xff, 0xff, 0x0f];
        assert!(decode_frame::<ServerMessage>(&bytes).is_err());
    }
}

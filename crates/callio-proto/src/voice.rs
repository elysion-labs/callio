//! Voice datagrams: a fixed 22-byte big-endian header followed by the payload.

use thiserror::Error;

/// Length of the encoded header in bytes.
pub const VOICE_HEADER_LEN: usize = 22;

/// Largest payload, chosen so that a packet fits in one QUIC datagram.
pub const MAX_VOICE_PAYLOAD: usize = 1000;

const VOICE_VERSION: u8 = 1;

bitflags::bitflags! {
    /// Properties of a voice frame that the server may read.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct VoiceFlags: u8 {
        /// The sender's voice detector is active.
        const SPEAKING = 1;
        /// The Opus frame holds two channels.
        const STEREO = 1 << 1;
        /// What the sender plays to the room, not their voice. Only the player whom
        /// [`ServerMessage::Playing`](crate::ServerMessage::Playing) names sends it.
        const MUSIC = 1 << 2;
    }
}

/// Routing and ordering data, readable by the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceHeader {
    /// Room the frame belongs to.
    pub room: u32,
    /// Connection identifier the server assigned to the sender.
    pub sender: u32,
    /// Always zero. Clients drop frames with another value.
    pub epoch: u32,
    /// Increases by one for each packet sent.
    pub seq: u32,
    /// Capture position in samples at 48 kHz.
    pub timestamp: u32,
    /// Frame properties.
    pub flags: VoiceFlags,
}

/// One voice datagram, borrowing its payload from the received buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoicePacket<'a> {
    /// Routing and ordering data.
    pub header: VoiceHeader,
    /// Opus data.
    pub payload: &'a [u8],
}

/// A packet that cannot be sent.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum VoiceEncodeError {
    /// The payload is over [`MAX_VOICE_PAYLOAD`].
    #[error("voice payload of {0} bytes is too large")]
    PayloadTooLarge(usize),
}

/// A datagram that is not a valid voice packet.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum VoiceDecodeError {
    /// The datagram has no payload or an incomplete header.
    #[error("voice packet is truncated")]
    Truncated,
    /// The version byte is not known.
    #[error("unsupported voice packet version {0}")]
    UnsupportedVersion(u8),
    /// Bits outside [`VoiceFlags`] are set.
    #[error("unknown voice flags {0:#04x}")]
    UnknownFlags(u8),
    /// The payload is over [`MAX_VOICE_PAYLOAD`].
    #[error("voice payload of {0} bytes is too large")]
    PayloadTooLarge(usize),
}

impl<'a> VoicePacket<'a> {
    /// Encodes the packet as one datagram.
    ///
    /// # Errors
    ///
    /// Fails when the payload is over [`MAX_VOICE_PAYLOAD`].
    pub fn encode(&self) -> Result<Vec<u8>, VoiceEncodeError> {
        if self.payload.len() > MAX_VOICE_PAYLOAD {
            return Err(VoiceEncodeError::PayloadTooLarge(self.payload.len()));
        }
        let header = &self.header;
        let mut out = Vec::with_capacity(VOICE_HEADER_LEN + self.payload.len());
        out.push(VOICE_VERSION);
        out.push(header.flags.bits());
        for field in [
            header.room,
            header.sender,
            header.epoch,
            header.seq,
            header.timestamp,
        ] {
            out.extend_from_slice(&field.to_be_bytes());
        }
        out.extend_from_slice(self.payload);
        Ok(out)
    }

    /// Decodes a datagram received from the network.
    ///
    /// # Errors
    ///
    /// Fails when the datagram is truncated, too large, or of an unknown format.
    pub fn decode(datagram: &'a [u8]) -> Result<Self, VoiceDecodeError> {
        let (head, payload) = datagram
            .split_first_chunk::<VOICE_HEADER_LEN>()
            .ok_or(VoiceDecodeError::Truncated)?;
        if head[0] != VOICE_VERSION {
            return Err(VoiceDecodeError::UnsupportedVersion(head[0]));
        }
        let flags =
            VoiceFlags::from_bits(head[1]).ok_or(VoiceDecodeError::UnknownFlags(head[1]))?;
        if payload.is_empty() {
            return Err(VoiceDecodeError::Truncated);
        }
        if payload.len() > MAX_VOICE_PAYLOAD {
            return Err(VoiceDecodeError::PayloadTooLarge(payload.len()));
        }
        let field =
            |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        Ok(Self {
            header: VoiceHeader {
                room: field(2),
                sender: field(6),
                epoch: field(10),
                seq: field(14),
                timestamp: field(18),
                flags,
            },
            payload,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(payload: &[u8]) -> VoicePacket<'_> {
        VoicePacket {
            header: VoiceHeader {
                room: 1,
                sender: 0x0102_0304,
                epoch: 0,
                seq: u32::MAX,
                timestamp: 960,
                flags: VoiceFlags::SPEAKING | VoiceFlags::STEREO,
            },
            payload,
        }
    }

    #[test]
    fn round_trips() {
        let bytes = packet(b"opus").encode().unwrap();
        assert_eq!(bytes.len(), VOICE_HEADER_LEN + 4);
        assert_eq!(VoicePacket::decode(&bytes), Ok(packet(b"opus")));
    }

    #[test]
    fn rejects_every_truncation_of_the_header() {
        let bytes = packet(b"x").encode().unwrap();
        for len in 0..=VOICE_HEADER_LEN {
            assert_eq!(
                VoicePacket::decode(&bytes[..len]),
                Err(VoiceDecodeError::Truncated)
            );
        }
    }

    #[test]
    fn rejects_unknown_version_and_flags() {
        let mut bytes = packet(b"x").encode().unwrap();
        bytes[0] = 9;
        assert_eq!(
            VoicePacket::decode(&bytes),
            Err(VoiceDecodeError::UnsupportedVersion(9))
        );
        bytes[0] = VOICE_VERSION;
        bytes[1] = 0x80;
        assert_eq!(
            VoicePacket::decode(&bytes),
            Err(VoiceDecodeError::UnknownFlags(0x80))
        );
    }

    #[test]
    fn enforces_the_payload_limit_both_ways() {
        assert!(packet(&[0; MAX_VOICE_PAYLOAD]).encode().is_ok());
        let large = [0; MAX_VOICE_PAYLOAD + 1];
        assert_eq!(
            packet(&large).encode(),
            Err(VoiceEncodeError::PayloadTooLarge(large.len()))
        );
        let mut bytes = packet(b"x").encode().unwrap();
        bytes.resize(VOICE_HEADER_LEN + large.len(), 0);
        assert_eq!(
            VoicePacket::decode(&bytes),
            Err(VoiceDecodeError::PayloadTooLarge(large.len()))
        );
    }
}

//! Wire types shared by the Callio client and server. This crate does no IO.

mod control;
mod voice;

pub use control::{
    ClientMessage, ErrorCode, FrameError, LinkStats, MAX_FRAME, Member, ServerMessage,
    decode_frame, encode_frame,
};
pub use voice::{
    MAX_VOICE_PAYLOAD, VOICE_HEADER_LEN, VoiceDecodeError, VoiceEncodeError, VoiceFlags,
    VoiceHeader, VoicePacket,
};

/// Version of the protocol, exchanged in the first control message.
pub const PROTOCOL_VERSION: u16 = 1;

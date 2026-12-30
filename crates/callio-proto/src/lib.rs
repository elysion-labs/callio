//! Wire types shared by the Callio client and server. This crate does no IO.

mod control;
mod voice;

pub use control::{
    Account, Auth, AvatarId, ClientMessage, ErrorCode, FileReply, FileRequest, FrameError,
    LinkStats, MAX_AVATAR, MAX_AVATAR_SIDE, MAX_FRAME, MAX_NAME, MAX_PEOPLE, MAX_ROOM_NAME,
    MAX_TITLE, MAX_VERSION, MIN_PASSWORD, Member, NOT_SIGNED_OUT, Notice, OpenInvite, Person,
    Player, Presence, Role, Room, RoomSettings, SIGNED_OUT, Secret, ServerInfo, ServerMessage,
    Token, decode_frame, encode_frame,
};
pub use voice::{
    MAX_VOICE_PAYLOAD, VOICE_HEADER_LEN, VoiceDecodeError, VoiceEncodeError, VoiceFlags,
    VoiceHeader, VoicePacket,
};

/// Version of the protocol, exchanged in the first control message.
pub const PROTOCOL_VERSION: u16 = 3;

//! Control messages, sent on one long-lived bidirectional stream.

use std::fmt;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

/// Largest encoded control message in bytes.
pub const MAX_FRAME: usize = 65_536;

/// Longest name of a new account in characters.
pub const MAX_NAME: usize = 8;
/// Longest room name in characters.
pub const MAX_ROOM_NAME: usize = 24;
/// Most characters of the name of what someone plays.
pub const MAX_TITLE: usize = 32;
/// Most characters of a client program's version.
pub const MAX_VERSION: usize = 24;
/// Shortest password in characters.
pub const MIN_PASSWORD: usize = 8;
/// Largest avatar in bytes. It fits in one frame.
pub const MAX_AVATAR: usize = 48 * 1024;
/// Most accounts in one list, so that it fits in one frame.
pub const MAX_PEOPLE: usize = 1_000;
/// Longest side of an avatar in pixels.
pub const MAX_AVATAR_SIDE: u32 = 512;

/// Why the server closes a connection whose token does not work any more. A server from
/// before 0.1.5 gives no reason after [`ClientMessage::SignOut`], whether it worked or not.
pub const SIGNED_OUT: &[u8] = b"signed out";
/// Why it closes the connection when [`ClientMessage::SignOut`] failed: the token still
/// works.
pub const NOT_SIGNED_OUT: &[u8] = b"not signed out";

/// Identifies an avatar by its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AvatarId(pub [u8; 16]);

/// Proves that a client was signed in. Whoever has it is signed in.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token(pub [u8; 32]);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

/// A password, which does not show in logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// What an account may do.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Role {
    /// Talks in the rooms they can see.
    #[default]
    Member,
    /// Also manages rooms and invites.
    Admin,
    /// Also appoints admins.
    Owner,
}

impl Role {
    /// Whether the role manages rooms and invites.
    #[must_use]
    pub fn manages(self) -> bool {
        self >= Self::Admin
    }
}

/// How a client signs in.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Auth {
    /// Creates an account.
    Register {
        /// The new account's name.
        name: String,
        /// Its password.
        password: String,
        /// An invite, or the server's setup code for the first account.
        code: String,
    },
    /// Signs in to an account.
    Password {
        /// The account's name.
        name: String,
        /// Its password.
        password: String,
        /// An invite to use at the same time. May be empty.
        code: String,
    },
    /// Signs in again.
    Token(Token),
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Register { .. } => "Register(..)",
            Self::Password { .. } => "Password(..)",
            Self::Token(_) => "Token(..)",
        })
    }
}

/// A message from a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMessage {
    /// The first message of a connection.
    Hello {
        /// The client's [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION).
        version: u16,
    },
    /// The second message.
    Auth(Auth),
    /// Enters a room, leaving the current one.
    Join {
        /// Room to enter.
        room: u32,
    },
    /// Leaves the current room.
    Leave,
    /// Tells the others whether this client talks and listens.
    SetPresence(Presence),
    /// Creates a room.
    CreateRoom(RoomSettings),
    /// Changes a room.
    EditRoom {
        /// Which room.
        room: u32,
        /// All its settings.
        settings: RoomSettings,
    },
    /// Deletes a room. Everyone in it leaves.
    DeleteRoom {
        /// Which room.
        room: u32,
    },
    /// Appoints or dismisses an admin.
    SetRole {
        /// Whose role.
        user: u32,
        /// The new role.
        role: Role,
    },
    /// Asks for an invite, answered by [`ServerMessage::Invite`].
    CreateInvite {
        /// A private room that the invite opens.
        room: Option<u32>,
    },
    /// Uses an invite to a private room.
    UseInvite {
        /// The invite's code.
        code: String,
    },
    /// Makes this connection's token useless and disconnects, with [`SIGNED_OUT`] or
    /// [`NOT_SIGNED_OUT`] as the reason.
    SignOut,
    /// Plays a sound effect or shows an emoji to everyone in the room. The server passes
    /// the number on without knowing it, so that clients can have new ones.
    PlayEffect {
        /// Which one.
        effect: u8,
    },
    /// Asks for every account, answered by [`ServerMessage::People`].
    ListPeople,
    /// Takes someone out of their room. They may come back.
    Kick {
        /// Who.
        sender: u32,
    },
    /// Deletes an account, answered by [`ServerMessage::People`].
    RemoveAccount {
        /// Whose.
        user: u32,
    },
    /// Gives an account a new password and signs it out everywhere. Answered by
    /// [`ServerMessage::NewPassword`].
    ResetPassword {
        /// Whose.
        user: u32,
    },
    /// Changes this account's password and signs out its other devices. Answered by
    /// [`ServerMessage::PasswordChanged`].
    ChangePassword {
        /// The current password.
        old: Secret,
        /// The new one.
        new: Secret,
    },
    /// Asks for the invites that still work, answered by [`ServerMessage::Invites`].
    ListInvites,
    /// Makes an invite useless, answered by [`ServerMessage::Invites`].
    RevokeInvite {
        /// [`OpenInvite::id`].
        id: u32,
    },
    /// Throws an emoji at someone in the same room. Only for servers that sent
    /// [`Notice::PassesThrows`]. They tell everyone in the room by [`Notice::Thrown`].
    Throw {
        /// At whom, by sender.
        to: u32,
        /// Which one, as in [`PlayEffect`](Self::PlayEffect).
        emoji: u8,
    },
    // Only for servers that sent [`Notice::PassesMusic`].
    /// Asks to be told who plays something to the room, by [`ServerMessage::Playing`].
    ListenTogether {
        /// Whether to send what is played, too.
        hear: bool,
    },
    /// Begins to play something to everyone in the room. One at a time may. Everyone is
    /// told by [`ServerMessage::Playing`].
    ///
    /// Whoever plays already sends it again when something else plays.
    StartPlaying {
        /// What plays, if it has a name for the others. The server cuts it to
        /// [`MAX_TITLE`].
        title: Option<String>,
    },
    /// Ends what this client plays, or, for managers, what someone else plays.
    StopPlaying {
        /// Who plays, so that the next one is not stopped by mistake.
        sender: u32,
    },
    /// Tells the client program's version, such as `0.1.0`, and asks for those of the
    /// others, by [`ServerMessage::Versions`]. Only for servers that sent
    /// [`Notice::PassesVersions`], which cut it to [`MAX_VERSION`].
    ClientVersion(String),
}

/// A message from the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMessage {
    /// Answers a [`ClientMessage::Hello`].
    Greeting(ServerInfo),
    /// Accepts a [`ClientMessage::Auth`].
    Welcome {
        /// Identifier for this client's voice packets.
        sender: u32,
        /// The account signed in to.
        account: Account,
        /// Signs in again later. Only for a new sign-in.
        token: Option<Token>,
    },
    /// The account changed.
    Account(Account),
    /// Every room this client can see, with everyone in it. Sent after any change.
    Rooms(Vec<Room>),
    /// Who speaks now in the rooms this client can see.
    Speaking(Vec<u32>),
    /// Link quality of the room's members, or nothing outside a room. Sent every two
    /// seconds, so its absence means that the link is dead.
    Stats(Vec<LinkStats>),
    /// A new invite.
    Invite {
        /// Its code.
        code: String,
        /// The private room it opens.
        room: Option<u32>,
    },
    /// The request was refused.
    Error {
        /// Why it was refused.
        code: ErrorCode,
    },
    /// Someone in this client's room, maybe itself, plays a sound effect or shows
    /// an emoji.
    Effect {
        /// Who plays it.
        sender: u32,
        /// Which one.
        effect: u8,
    },
    // An old client does not know what follows. It is sent only to those who asked.
    /// Every account, those with special roles first.
    People(Vec<Person>),
    /// An account has a new password.
    NewPassword {
        /// Whose.
        user: u32,
        /// The password, which nobody can look up later.
        password: Secret,
    },
    /// This account's password was changed.
    PasswordChanged,
    /// The invites that still work, the newest first.
    Invites(Vec<OpenInvite>),
    /// Who plays something to this client's room. Only for those who sent
    /// [`ClientMessage::ListenTogether`].
    Playing(Option<Player>),
    /// The client programs' versions of the people in the rooms this client can see, by
    /// sender. Those that do not tell are missing. Sent after any change, only to those
    /// who sent [`ClientMessage::ClientVersion`].
    Versions(Vec<(u32, String)>),
}

/// What the server tells a client that signed in, each on a stream of its own that only
/// it opens. Clients leave out what they do not know, and old ones never look.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Notice {
    /// The server program's version, such as `0.1.0`.
    Version(String),
    /// This server knows [`ClientMessage::Throw`].
    PassesThrows,
    /// Someone in this client's room, maybe itself, threw an emoji at someone.
    Thrown {
        /// Who threw it.
        from: u32,
        /// At whom.
        to: u32,
        /// Which one.
        emoji: u8,
    },
    /// Answers a [`ClientMessage::UseInvite`] that was not refused.
    InviteUsed {
        /// The private room that is open now, or `None` when the invite only makes
        /// accounts, which leaves it unused.
        room: Option<u32>,
    },
    /// This server knows [`ClientMessage::ListenTogether`] and what follows it.
    PassesMusic,
    /// This server knows [`ClientMessage::ClientVersion`].
    PassesVersions,
}

/// A request on a stream of its own, answered by one [`FileReply`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileRequest {
    /// Uses a JPEG as the account's avatar.
    PutAvatar(#[serde(with = "serde_bytes")] Vec<u8>),
    /// Removes the account's avatar.
    RemoveAvatar,
    /// Asks for an avatar.
    GetAvatar(AvatarId),
}

/// The answer to a [`FileRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileReply {
    /// The avatar was stored or removed.
    Done,
    /// The JPEG asked for.
    Avatar(#[serde(with = "serde_bytes")] Vec<u8>),
    /// The request was refused.
    Refused(ErrorCode),
}

/// Why the server refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    /// The protocol versions are not compatible.
    UnsupportedVersion,
    /// The message is not allowed now.
    UnexpectedMessage,
    /// The account name is empty, too long or has control characters.
    InvalidName,
    /// Another account has the name.
    NameTaken,
    /// The password is too short or too long.
    InvalidPassword,
    /// The name or the password is wrong.
    WrongCredentials,
    /// The invite or setup code is wrong, used up or expired.
    InvalidCode,
    /// The token is not valid any more.
    SignedOut,
    /// Too many wrong attempts. Try again in a minute.
    TooManyAttempts,
    /// The server is at its limit of clients.
    ServerFull,
    /// The account's role does not allow it.
    NotAllowed,
    /// The room does not exist or is not visible to this account.
    NoSuchRoom,
    /// The room is at its limit.
    RoomFull,
    /// The room's name or limit is not valid.
    InvalidRoom,
    /// Another room has the name.
    RoomNameTaken,
    /// The server is at its limit of rooms.
    TooManyRooms,
    /// The image is not a JPEG within the limits, or does not exist.
    InvalidImage,
    /// The server could not store it.
    Internal,
    /// Someone else plays something to the room.
    AlreadyPlaying,
}

/// What a server tells before signing in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// The server's protocol version.
    pub version: u16,
    /// The server's name.
    pub name: String,
    /// Whether it has an owner. If not, the setup code creates one.
    pub claimed: bool,
    /// Whether registering takes no invite.
    pub open: bool,
}

/// An account as others see it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Identifier.
    pub user: u32,
    /// Display name.
    pub name: String,
    /// What it may do.
    pub role: Role,
    /// Its picture.
    pub avatar: Option<AvatarId>,
}

/// An account as those who manage it see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// Who it is.
    pub account: Account,
    /// Whether it is connected.
    pub online: bool,
}

/// An invite that still works. The server does not know its code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenInvite {
    /// Identifier.
    pub id: u32,
    /// The private room it opens.
    pub room: Option<u32>,
    /// How many more accounts it lets in.
    pub uses: u32,
    /// Seconds until it expires.
    pub seconds: u64,
}

/// What the others see of a client's microphone and sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presence {
    /// The microphone is off.
    pub muted: bool,
    /// The sound is off.
    pub deafened: bool,
}

/// Someone who plays something to their room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Player {
    /// Their number on the server.
    pub sender: u32,
    /// What plays, if it has a name.
    pub title: Option<String>,
    /// Another number each time that they change what plays.
    pub turn: u32,
}

/// A participant in a room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// Identifier in voice packets.
    pub sender: u32,
    /// Who it is.
    pub account: Account,
    /// Whether they talk and listen.
    pub presence: Presence,
}

/// What a manager chooses about a room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomSettings {
    /// Display name.
    pub name: String,
    /// Most members at once.
    pub capacity: u8,
    /// Only invited accounts and managers see it.
    pub private: bool,
}

/// A room and everyone in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    /// Identifier.
    pub id: u32,
    /// Its settings.
    pub settings: RoomSettings,
    /// Everyone in the room by sender.
    pub members: Vec<Member>,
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

    fn rooms() -> ServerMessage {
        ServerMessage::Rooms(vec![Room {
            id: 7,
            settings: RoomSettings {
                name: "闲聊".into(),
                capacity: 16,
                private: true,
            },
            members: vec![Member {
                sender: 1,
                account: Account {
                    user: 3,
                    name: "小明".into(),
                    role: Role::Owner,
                    avatar: Some(AvatarId([9; 16])),
                },
                presence: Presence::default(),
            }],
        }])
    }

    #[test]
    fn round_trips() {
        let bytes = encode_frame(&rooms()).unwrap();
        assert_eq!(decode_frame::<ServerMessage>(&bytes).unwrap(), rooms());
    }

    #[test]
    fn rejects_truncated_and_trailing_bytes() {
        let mut bytes = encode_frame(&rooms()).unwrap();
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
        let hello = ClientMessage::UseInvite {
            code: "x".repeat(MAX_FRAME),
        };
        assert!(matches!(encode_frame(&hello), Err(FrameError::TooLarge(_))));
        assert!(matches!(
            decode_frame::<ClientMessage>(&vec![0; MAX_FRAME + 1]),
            Err(FrameError::TooLarge(_))
        ));
    }

    #[test]
    fn a_huge_claimed_length_does_not_allocate() {
        // Rooms, then a count near u32::MAX with no rooms.
        let bytes = [3, 0xff, 0xff, 0xff, 0xff, 0x0f];
        assert!(decode_frame::<ServerMessage>(&bytes).is_err());
    }

    #[test]
    fn the_largest_avatar_fits_in_a_frame() {
        assert!(encode_frame(&FileRequest::PutAvatar(vec![0; MAX_AVATAR])).is_ok());
    }

    #[test]
    fn secrets_do_not_show_in_debug_output() {
        let auth = Auth::Password {
            name: "a".into(),
            password: "hunter22".into(),
            code: String::new(),
        };
        let shown = format!("{:?} {:?}", ClientMessage::Auth(auth), Token([7; 32]));
        assert_eq!(shown, "Auth(Password(..)) Token(..)");
        let change = ClientMessage::ChangePassword {
            old: Secret("hunter22".into()),
            new: Secret("hunter23".into()),
        };
        assert!(!format!("{change:?}").contains("hunter"));
    }

    #[test]
    fn a_full_list_of_people_fits_in_a_frame() {
        let person = Person {
            account: Account {
                user: u32::MAX,
                name: "😀".repeat(MAX_NAME),
                role: Role::Member,
                avatar: Some(AvatarId([9; 16])),
            },
            online: true,
        };
        assert!(encode_frame(&ServerMessage::People(vec![person; MAX_PEOPLE])).is_ok());
    }
}

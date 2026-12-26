//! What outlives the process: accounts, rooms, invites and avatars.

use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use callio_proto::{
    Account, AvatarId, ErrorCode, MAX_PEOPLE, OpenInvite, Role, RoomSettings, Token,
};
use rusqlite::{Connection, ErrorCode as SqlError, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use tracing::error;

const SCHEMA: &str = "
CREATE TABLE users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password TEXT NOT NULL,
    role INTEGER NOT NULL,
    avatar BLOB
) STRICT;
CREATE TABLE tokens (
    hash BLOB PRIMARY KEY,
    user INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    created INTEGER NOT NULL
) STRICT;
CREATE TABLE rooms (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    capacity INTEGER NOT NULL,
    private INTEGER NOT NULL
) STRICT;
CREATE TABLE guests (
    room INTEGER NOT NULL REFERENCES rooms ON DELETE CASCADE,
    user INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    PRIMARY KEY (room, user)
) STRICT;
CREATE TABLE invites (
    hash BLOB PRIMARY KEY,
    room INTEGER REFERENCES rooms ON DELETE CASCADE,
    expires INTEGER NOT NULL,
    uses INTEGER NOT NULL
) STRICT;
CREATE TABLE avatars (
    id BLOB PRIMARY KEY,
    image BLOB NOT NULL
) STRICT;
INSERT INTO rooms (name, capacity, private) VALUES ('大厅', 32, 0);
PRAGMA user_version = 1;
";

/// What changed since. Invites got numbers that are never used again, so that an old list
/// cannot revoke a new invite.
const NUMBERED_INVITES: &str = "
CREATE TABLE numbered_invites (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    hash BLOB NOT NULL UNIQUE,
    room INTEGER REFERENCES rooms ON DELETE CASCADE,
    expires INTEGER NOT NULL,
    uses INTEGER NOT NULL
) STRICT;
INSERT INTO numbered_invites (id, hash, room, expires, uses)
    SELECT rowid, hash, room, expires, uses FROM invites;
DROP TABLE invites;
ALTER TABLE numbered_invites RENAME TO invites;
PRAGMA user_version = 2;
";

/// Each brings the database from the version of its index to the next.
const STEPS: [&str; 2] = [SCHEMA, NUMBERED_INVITES];

/// How long an invite works.
const INVITE_SECONDS: u64 = 7 * 24 * 60 * 60;
/// How many accounts an invite lets in.
const INVITE_USES: u32 = 10;

/// The outcome of a request, or the reason to give the client.
pub(crate) type Outcome<T> = Result<T, ErrorCode>;

/// The database could not be opened.
#[derive(Debug, thiserror::Error)]
#[error("could not open the database")]
pub struct StoreError(#[from] rusqlite::Error);

/// The server's database.
pub struct Store(Mutex<Connection>);

/// A room as it is stored.
pub(crate) struct StoredRoom {
    pub(crate) id: u32,
    pub(crate) settings: RoomSettings,
    pub(crate) guests: Vec<u32>,
}

impl Store {
    /// Opens the database at `path`, creating it if needed.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be opened or is not Callio's.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Self::prepare(connection)
    }

    /// Creates a database that is gone with the process.
    ///
    /// # Errors
    ///
    /// Fails when SQLite cannot start.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut connection: Connection) -> Result<Self, StoreError> {
        connection.pragma_update(None, "foreign_keys", true)?;
        let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        for step in STEPS.iter().skip(version as usize) {
            let transaction = connection.transaction()?;
            transaction.execute_batch(step)?;
            transaction.commit()?;
        }
        Ok(Self(Mutex::new(connection)))
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `work` in a transaction, which is undone when it fails.
    fn change<T>(&self, work: impl FnOnce(&Transaction<'_>) -> Outcome<T>) -> Outcome<T> {
        let mut connection = self.lock();
        let transaction = connection.transaction().map_err(internal)?;
        let result = work(&transaction)?;
        transaction.commit().map_err(internal)?;
        Ok(result)
    }

    /// Whether an account exists.
    pub(crate) fn claimed(&self) -> Outcome<bool> {
        self.lock()
            .query_row("SELECT EXISTS (SELECT 1 FROM users)", [], |row| row.get(0))
            .map_err(internal)
    }

    /// Creates the owner. Only the first account can be one.
    pub(crate) fn create_owner(&self, name: &str, password: &str) -> Outcome<Account> {
        self.change(|db| {
            let taken: bool = db
                .query_row("SELECT EXISTS (SELECT 1 FROM users)", [], |row| row.get(0))
                .map_err(internal)?;
            if taken {
                return Err(ErrorCode::InvalidCode);
            }
            insert_user(db, name, password, Role::Owner)
        })
    }

    /// Creates a member. `code` is used up with it, unless the server is open and it
    /// is empty. Also returns the private room that the invite opened.
    pub(crate) fn create_member(
        &self,
        name: &str,
        password: &str,
        code: &str,
        open: bool,
    ) -> Outcome<(Account, Option<u32>)> {
        self.change(|db| {
            let account = insert_user(db, name, password, Role::Member)?;
            let opened = if open && code.is_empty() {
                None
            } else {
                use_invite(db, account.user, code, true)?
            };
            Ok((account, opened))
        })
    }

    /// The account of this name and its password hash.
    pub(crate) fn credentials(&self, name: &str) -> Outcome<Option<(Account, String)>> {
        self.lock()
            .query_row(
                "SELECT id, name, role, avatar, password FROM users WHERE name = ?",
                [name],
                |row| Ok((account(row)?, row.get(4)?)),
            )
            .optional()
            .map_err(internal)
    }

    /// Stores a token, if `password` is still the account's password hash: it may have
    /// changed while the password was checked. Also uses the invite `code`, unless it is
    /// empty, and returns the private room that it opened.
    pub(crate) fn sign_in(
        &self,
        user: u32,
        password: &str,
        token: &Token,
        code: &str,
    ) -> Outcome<Option<u32>> {
        self.change(|db| {
            let added = db
                .execute(
                    "INSERT INTO tokens (hash, user, created)
                     SELECT ?, id, ? FROM users WHERE id = ? AND password = ?",
                    params![hash(&token.0), now(), user, password],
                )
                .map_err(internal)?;
            if added == 0 {
                return Err(ErrorCode::WrongCredentials);
            }
            if code.is_empty() {
                Ok(None)
            } else {
                use_invite(db, user, code, false)
            }
        })
    }

    pub(crate) fn remove_token(&self, token: &Token) -> Outcome<()> {
        self.lock()
            .execute("DELETE FROM tokens WHERE hash = ?", [hash(&token.0)])
            .map_err(internal)?;
        Ok(())
    }

    pub(crate) fn token_account(&self, token: &Token) -> Outcome<Option<Account>> {
        self.lock()
            .query_row(
                "SELECT id, name, role, avatar FROM users
                 JOIN tokens ON tokens.user = users.id WHERE hash = ?",
                [hash(&token.0)],
                account,
            )
            .optional()
            .map_err(internal)
    }

    /// Makes a member an admin or back. The owner stays the owner.
    pub(crate) fn set_role(&self, user: u32, role: Role) -> Outcome<()> {
        let changed = self
            .lock()
            .execute(
                "UPDATE users SET role = ?1 WHERE id = ?2 AND role != ?3",
                params![role_number(role), user, role_number(Role::Owner)],
            )
            .map_err(internal)?;
        if changed == 1 {
            Ok(())
        } else {
            Err(ErrorCode::NotAllowed)
        }
    }

    /// Every account, those with special roles first.
    pub(crate) fn people(&self) -> Outcome<Vec<Account>> {
        let db = self.lock();
        let mut people = db
            .prepare(
                "SELECT id, name, role, avatar FROM users
                 ORDER BY role DESC, name COLLATE NOCASE LIMIT ?",
            )
            .map_err(internal)?;
        people
            .query_map([MAX_PEOPLE], account)
            .and_then(Iterator::collect)
            .map_err(internal)
    }

    pub(crate) fn person(&self, user: u32) -> Outcome<Option<Account>> {
        self.lock()
            .query_row(
                "SELECT id, name, role, avatar FROM users WHERE id = ?",
                [user],
                account,
            )
            .optional()
            .map_err(internal)
    }

    /// Deletes an account with its tokens. The owner stays.
    pub(crate) fn remove_user(&self, user: u32) -> Outcome<()> {
        self.change(|db| {
            db.execute(
                "DELETE FROM users WHERE id = ? AND role != ?",
                params![user, role_number(Role::Owner)],
            )
            .map_err(internal)?;
            drop_unused_avatars(db)
        })
    }

    /// Replaces a password hash and makes the account's tokens useless. Someone who knows
    /// the password keeps their token, and the hash they knew must still be the one.
    pub(crate) fn set_password(
        &self,
        user: u32,
        password: &str,
        known: Option<(&str, &Token)>,
    ) -> Outcome<()> {
        self.change(|db| {
            let changed = db
                .execute(
                    "UPDATE users SET password = ?1
                     WHERE id = ?2 AND password = ifnull(?3, password)",
                    params![password, user, known.map(|(hash, _)| hash)],
                )
                .map_err(internal)?;
            if changed == 0 {
                return Err(match known {
                    Some(_) => ErrorCode::WrongCredentials,
                    None => ErrorCode::NotAllowed,
                });
            }
            db.execute(
                "DELETE FROM tokens WHERE user = ? AND hash IS NOT ?",
                params![user, known.map(|(_, token)| hash(&token.0))],
            )
            .map_err(internal)?;
            Ok(())
        })
    }

    pub(crate) fn rooms(&self) -> Result<Vec<StoredRoom>, StoreError> {
        let db = self.lock();
        let mut rooms = db
            .prepare("SELECT id, name, capacity, private FROM rooms ORDER BY id")?
            .query_map([], |row| {
                Ok(StoredRoom {
                    id: row.get(0)?,
                    settings: RoomSettings {
                        name: row.get(1)?,
                        capacity: row.get(2)?,
                        private: row.get(3)?,
                    },
                    guests: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut guests = db.prepare("SELECT user FROM guests WHERE room = ?")?;
        for room in &mut rooms {
            room.guests = guests
                .query_map([room.id], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
        }
        Ok(rooms)
    }

    pub(crate) fn create_room(&self, settings: &RoomSettings) -> Outcome<u32> {
        let db = self.lock();
        db.execute(
            "INSERT INTO rooms (name, capacity, private) VALUES (?, ?, ?)",
            params![settings.name, settings.capacity, settings.private],
        )
        .map_err(|error| taken(error, ErrorCode::RoomNameTaken))?;
        u32::try_from(db.last_insert_rowid()).map_err(|_| ErrorCode::Internal)
    }

    /// Changes a room and lets `guests` in, besides those it has.
    pub(crate) fn edit_room(
        &self,
        room: u32,
        settings: &RoomSettings,
        guests: &[u32],
    ) -> Outcome<()> {
        self.change(|db| {
            db.execute(
                "UPDATE rooms SET name = ?, capacity = ?, private = ? WHERE id = ?",
                params![settings.name, settings.capacity, settings.private, room],
            )
            .map_err(|error| taken(error, ErrorCode::RoomNameTaken))?;
            guests
                .iter()
                .try_for_each(|user| add_guest(db, room, *user).map(drop))
        })
    }

    pub(crate) fn delete_room(&self, room: u32) -> Outcome<()> {
        self.lock()
            .execute("DELETE FROM rooms WHERE id = ?", [room])
            .map_err(internal)?;
        Ok(())
    }

    /// Creates an invite with this code.
    pub(crate) fn add_invite(&self, code: &str, room: Option<u32>) -> Outcome<()> {
        let db = self.lock();
        db.execute("DELETE FROM invites WHERE expires < ?", [now()])
            .map_err(internal)?;
        db.execute(
            "INSERT INTO invites (hash, room, expires, uses) VALUES (?, ?, ?, ?)",
            params![
                hash(code.as_bytes()),
                room,
                now() + INVITE_SECONDS,
                INVITE_USES
            ],
        )
        .map_err(internal)?;
        Ok(())
    }

    /// The invites that still work, the newest first.
    pub(crate) fn invites(&self) -> Outcome<Vec<OpenInvite>> {
        let now = now();
        let db = self.lock();
        let mut invites = db
            .prepare(
                "SELECT id, room, uses, expires FROM invites
                 WHERE uses > 0 AND expires >= ? ORDER BY expires DESC, id DESC LIMIT ?",
            )
            .map_err(internal)?;
        invites
            .query_map(params![now, MAX_PEOPLE], |row| {
                Ok(OpenInvite {
                    id: row.get(0)?,
                    room: row.get(1)?,
                    uses: row.get(2)?,
                    seconds: row.get::<_, u64>(3)?.saturating_sub(now),
                })
            })
            .and_then(Iterator::collect)
            .map_err(internal)
    }

    pub(crate) fn remove_invite(&self, id: u32) -> Outcome<()> {
        self.lock()
            .execute("DELETE FROM invites WHERE id = ?", [id])
            .map_err(internal)?;
        Ok(())
    }

    /// Uses an invite for someone who has an account. Returns the private room it opens.
    pub(crate) fn use_invite(&self, user: u32, code: &str) -> Outcome<Option<u32>> {
        self.change(|db| use_invite(db, user, code, false))
    }

    /// Replaces an account's avatar and drops images that nobody uses.
    pub(crate) fn set_avatar(&self, user: u32, image: Option<&[u8]>) -> Outcome<Option<AvatarId>> {
        self.change(|db| {
            let id = image.map(avatar_id);
            if let (Some(id), Some(image)) = (&id, image) {
                db.execute(
                    "INSERT OR IGNORE INTO avatars (id, image) VALUES (?, ?)",
                    params![id.0, image],
                )
                .map_err(internal)?;
            }
            db.execute(
                "UPDATE users SET avatar = ? WHERE id = ?",
                params![id.map(|id| id.0), user],
            )
            .map_err(internal)?;
            drop_unused_avatars(db)?;
            Ok(id)
        })
    }

    pub(crate) fn avatar(&self, id: AvatarId) -> Outcome<Option<Vec<u8>>> {
        self.lock()
            .query_row("SELECT image FROM avatars WHERE id = ?", [id.0], |row| {
                row.get(0)
            })
            .optional()
            .map_err(internal)
    }
}

fn insert_user(db: &Transaction<'_>, name: &str, password: &str, role: Role) -> Outcome<Account> {
    db.execute(
        "INSERT INTO users (name, password, role) VALUES (?, ?, ?)",
        params![name, password, role_number(role)],
    )
    .map_err(|error| taken(error, ErrorCode::NameTaken))?;
    Ok(Account {
        user: u32::try_from(db.last_insert_rowid()).map_err(|_| ErrorCode::Internal)?,
        name: name.to_owned(),
        role,
        avatar: None,
    })
}

fn drop_unused_avatars(db: &Transaction<'_>) -> Outcome<()> {
    db.execute(
        "DELETE FROM avatars WHERE id NOT IN
         (SELECT avatar FROM users WHERE avatar IS NOT NULL)",
        [],
    )
    .map_err(internal)?;
    Ok(())
}

/// Uses up an invite only when it gives something: an account to someone `new`, or a room
/// to someone it did not let in yet.
fn use_invite(db: &Transaction<'_>, user: u32, code: &str, new: bool) -> Outcome<Option<u32>> {
    let (id, room) = db
        .query_row(
            "SELECT id, room FROM invites WHERE hash = ? AND uses > 0 AND expires >= ?",
            params![hash(code.as_bytes()), now()],
            |row| Ok((row.get::<_, u32>(0)?, row.get::<_, Option<u32>>(1)?)),
        )
        .optional()
        .map_err(internal)?
        .ok_or(ErrorCode::InvalidCode)?;
    let came = match room {
        Some(room) => add_guest(db, room, user)?,
        None => false,
    };
    if new || came {
        db.execute("UPDATE invites SET uses = uses - 1 WHERE id = ?", [id])
            .map_err(internal)?;
    }
    Ok(room)
}

/// Returns whether the account was not a guest before.
fn add_guest(db: &Transaction<'_>, room: u32, user: u32) -> Outcome<bool> {
    let added = db
        .execute(
            "INSERT OR IGNORE INTO guests (room, user) VALUES (?, ?)",
            [room, user],
        )
        .map_err(internal)?;
    Ok(added == 1)
}

fn account(row: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        user: row.get(0)?,
        name: row.get(1)?,
        role: match row.get(2)? {
            2 => Role::Owner,
            1 => Role::Admin,
            _ => Role::Member,
        },
        avatar: row.get::<_, Option<[u8; 16]>>(3)?.map(AvatarId),
    })
}

fn role_number(role: Role) -> u8 {
    match role {
        Role::Member => 0,
        Role::Admin => 1,
        Role::Owner => 2,
    }
}

fn avatar_id(image: &[u8]) -> AvatarId {
    let hash = hash(image);
    AvatarId(std::array::from_fn(|index| hash[index]))
}

/// Codes and tokens are random, so a fast hash is enough to keep them secret.
fn hash(secret: &[u8]) -> [u8; 32] {
    Sha256::digest(secret).into()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn taken(error: rusqlite::Error, code: ErrorCode) -> ErrorCode {
    if error.sqlite_error_code() == Some(SqlError::ConstraintViolation) {
        code
    } else {
        internal(error)
    }
}

#[expect(clippy::needless_pass_by_value, reason = "for map_err")]
fn internal(error: rusqlite::Error) -> ErrorCode {
    error!("the database failed: {error}");
    ErrorCode::Internal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invite_works_ten_times() {
        let store = Store::in_memory().unwrap();
        store.add_invite("code", None).unwrap();
        for index in 0..INVITE_USES {
            let name = format!("m{index}");
            store.create_member(&name, "hash", "code", false).unwrap();
        }
        let late = store.create_member("late", "hash", "code", false);
        assert_eq!(late, Err(ErrorCode::InvalidCode));
        assert_eq!(store.credentials("late").unwrap(), None, "nothing is left");
    }

    #[test]
    fn a_private_invite_makes_a_guest_and_dies_with_its_room() {
        let store = Store::in_memory().unwrap();
        let settings = RoomSettings {
            name: "secret".into(),
            capacity: 4,
            private: true,
        };
        let room = store.create_room(&settings).unwrap();
        store.add_invite("code", Some(room)).unwrap();
        let user = store
            .create_member("a", "hash", "code", false)
            .unwrap()
            .0
            .user;
        assert_eq!(store.rooms().unwrap()[1].guests, [user]);
        store.delete_room(room).unwrap();
        assert_eq!(store.use_invite(user, "code"), Err(ErrorCode::InvalidCode));
    }

    #[test]
    fn unused_avatars_are_dropped() {
        let store = Store::in_memory().unwrap();
        let a = store.create_owner("a", "hash").unwrap().user;
        let b = store.create_member("b", "hash", "", true).unwrap().0.user;
        let id = store.set_avatar(a, Some(b"one")).unwrap().unwrap();
        store.set_avatar(b, Some(b"one")).unwrap();
        store.set_avatar(a, Some(b"two")).unwrap();
        assert!(store.avatar(id).unwrap().is_some(), "b still uses it");
        store.set_avatar(b, None).unwrap();
        assert_eq!(store.avatar(id).unwrap(), None);
    }

    #[test]
    fn a_new_password_keeps_one_token_at_most() {
        let store = Store::in_memory().unwrap();
        let user = store.create_owner("a", "hash").unwrap().user;
        let other = store.create_member("b", "hash", "", true).unwrap().0.user;
        let tokens = [1, 2, 3].map(|byte| Token([byte; 32]));
        for (user, token) in [user, user, other].into_iter().zip(&tokens) {
            store.sign_in(user, "hash", token, "").unwrap();
        }
        let valid = || {
            tokens
                .each_ref()
                .map(|t| store.token_account(t).unwrap().is_some())
        };
        let known = Some(("hash", &tokens[0]));
        store.set_password(user, "new", known).unwrap();
        assert_eq!(valid(), [true, false, true]);
        store.set_password(user, "newer", None).unwrap();
        assert_eq!(valid(), [false, false, true]);
        assert_eq!(store.credentials("a").unwrap().unwrap().1, "newer");
    }

    #[test]
    fn a_password_that_changed_meanwhile_opens_nothing() {
        let store = Store::in_memory().unwrap();
        let user = store.create_owner("a", "old").unwrap().user;
        store.add_invite("code", None).unwrap();
        // It was right when it was checked.
        store.set_password(user, "new", None).unwrap();
        let token = Token([1; 32]);
        let late = store.sign_in(user, "old", &token, "code");
        assert_eq!(late, Err(ErrorCode::WrongCredentials));
        assert_eq!(store.token_account(&token).unwrap(), None);
        let late = store.set_password(user, "newer", Some(("old", &token)));
        assert_eq!(late, Err(ErrorCode::WrongCredentials));
        assert_eq!(store.credentials("a").unwrap().unwrap().1, "new");
        let gone = store.set_password(99, "any", None);
        assert_eq!(gone, Err(ErrorCode::NotAllowed));
    }

    #[test]
    fn an_invite_is_used_up_only_by_what_it_gives() {
        let store = Store::in_memory().unwrap();
        let user = store.create_owner("a", "hash").unwrap().user;
        let settings = RoomSettings {
            name: "secret".into(),
            capacity: 4,
            private: true,
        };
        let room = store.create_room(&settings).unwrap();
        store.add_invite("account", None).unwrap();
        store.add_invite("room", Some(room)).unwrap();
        for _ in 0..2 {
            assert_eq!(store.use_invite(user, "account"), Ok(None));
            assert_eq!(store.use_invite(user, "room"), Ok(Some(room)));
        }
        let uses = store.invites().unwrap();
        let uses: Vec<_> = uses.iter().map(|i| (i.room, i.uses)).collect();
        assert_eq!(uses, [(Some(room), INVITE_USES - 1), (None, INVITE_USES)]);
    }

    #[test]
    fn numbers_of_invites_do_not_return() {
        let store = Store::in_memory().unwrap();
        let only = || store.invites().unwrap()[0].id;
        store.add_invite("old", None).unwrap();
        let old = only();
        store.remove_invite(old).unwrap();
        store.add_invite("new", None).unwrap();
        assert_ne!(only(), old);
        store.remove_invite(old).unwrap();
        assert_eq!(store.invites().unwrap().len(), 1);
    }

    #[test]
    fn a_database_of_the_first_version_keeps_its_invites() {
        let old = Connection::open_in_memory().unwrap();
        old.execute_batch(SCHEMA).unwrap();
        old.execute(
            "INSERT INTO invites (hash, room, expires, uses) VALUES (?, 1, ?, 3)",
            params![hash(b"code"), now() + 60],
        )
        .unwrap();
        let store = Store::prepare(old).unwrap();
        let invites = store.invites().unwrap();
        assert_eq!((invites[0].room, invites[0].uses), (Some(1), 3));
        let user = store.create_owner("a", "hash").unwrap().user;
        assert_eq!(store.use_invite(user, "code"), Ok(Some(1)));
        // The room still takes its invites along.
        store.delete_room(1).unwrap();
        assert_eq!(store.invites().unwrap(), []);
    }

    #[test]
    fn a_removed_account_leaves_nothing_but_the_owner_stays() {
        let store = Store::in_memory().unwrap();
        let owner = store.create_owner("a", "hash").unwrap().user;
        let user = store.create_member("b", "hash", "", true).unwrap().0.user;
        let image = store.set_avatar(user, Some(b"one")).unwrap().unwrap();
        store.sign_in(user, "hash", &Token([1; 32]), "").unwrap();
        store.remove_user(user).unwrap();
        store.remove_user(owner).unwrap();
        let left = store.people().unwrap();
        assert_eq!(left.iter().map(|a| a.user).collect::<Vec<_>>(), [owner]);
        assert_eq!(store.avatar(image).unwrap(), None);
        assert_eq!(store.token_account(&Token([1; 32])).unwrap(), None);
    }

    #[test]
    fn data_survives_a_restart() {
        let path = std::env::temp_dir().join(format!("callio-{}.db", std::process::id()));
        let token = Token([5; 32]);
        {
            let store = Store::open(&path).unwrap();
            let user = store.create_owner("小明", "hash").unwrap().user;
            store.sign_in(user, "hash", &token, "").unwrap();
        }
        let account = Store::open(&path).unwrap().token_account(&token).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(account.unwrap().name, "小明");
    }
}

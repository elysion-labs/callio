//! Signing in: passwords, codes and the limit on wrong attempts.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use callio_proto::{
    Account, Auth, ErrorCode, MAX_NAME, MIN_PASSWORD, PROTOCOL_VERSION, Secret, ServerInfo, Token,
};
use tokio::{sync::Semaphore, task::spawn_blocking};
use tracing::error;

use crate::store::{Outcome, Store};

/// Longest password in bytes.
const MAX_PASSWORD: usize = 256;
/// Password hashes at once. Each takes about 20 MB.
const HASHES: usize = 2;
/// Hashes that may wait for their turn, about two seconds in all. More would only make
/// everyone wait longer than their app does.
const WAITING: usize = 32;
/// Wrong attempts from one address in [`WINDOW`]. Those that are not decided yet count.
const ATTEMPTS: u32 = 10;
const WINDOW: Duration = Duration::from_secs(60);
/// Digits and letters that are not mistaken for each other.
const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// Who registers, and as what.
pub(crate) struct Accounts {
    store: Arc<Store>,
    name: String,
    open: bool,
    setup_code: Option<String>,
    hashes: Arc<Semaphore>,
    waiting: Semaphore,
    attempts: Mutex<HashMap<IpAddr, Attempts>>,
}

/// What came from one address lately.
struct Attempts {
    since: Instant,
    wrong: u32,
    undecided: u32,
}

/// An attempt that is not decided yet.
struct Attempt<'a> {
    accounts: &'a Accounts,
    address: IpAddr,
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if let Some(attempts) = self.accounts.attempts().get_mut(&self.address) {
            attempts.undecided -= 1;
        }
    }
}

/// A successful sign-in.
pub(crate) struct SignedIn {
    pub(crate) user: u32,
    pub(crate) token: Token,
    pub(crate) new: bool,
    /// The private room that the invite opened.
    pub(crate) opened: Option<u32>,
}

impl Accounts {
    pub(crate) fn new(store: Arc<Store>, name: String, open: bool) -> Outcome<Self> {
        let setup_code = if store.claimed()? {
            None
        } else {
            Some(code()?)
        };
        Ok(Self {
            store,
            name,
            open,
            setup_code,
            hashes: Arc::new(Semaphore::new(HASHES)),
            waiting: Semaphore::new(HASHES + WAITING),
            attempts: Mutex::default(),
        })
    }

    /// Creates the first account, which is the owner. `None` once there is one.
    pub(crate) fn setup_code(&self) -> Option<&str> {
        self.setup_code.as_deref()
    }

    pub(crate) fn info(&self) -> Outcome<ServerInfo> {
        Ok(ServerInfo {
            version: PROTOCOL_VERSION,
            name: self.name.clone(),
            claimed: self.store.claimed()?,
            open: self.open,
        })
    }

    pub(crate) async fn sign_in(&self, address: IpAddr, auth: Auth) -> Outcome<SignedIn> {
        let address = subscriber(address);
        let _attempt = match auth {
            // It takes no time, and many come at once from one home after a restart.
            Auth::Token(_) => {
                self.check_limit(address)?;
                None
            }
            _ => Some(self.attempt(address)?),
        };
        let result = self.check(auth).await;
        if let Err(ErrorCode::WrongCredentials | ErrorCode::InvalidCode | ErrorCode::SignedOut) =
            result
        {
            self.failed(address);
        }
        result
    }

    async fn check(&self, auth: Auth) -> Outcome<SignedIn> {
        let token = Token(random()?);
        let (user, opened) = match auth {
            Auth::Token(token) => {
                let account = self.store.token_account(&token)?;
                return Ok(SignedIn {
                    user: account.ok_or(ErrorCode::SignedOut)?.user,
                    token,
                    new: false,
                    opened: None,
                });
            }
            Auth::Register {
                name,
                password,
                code,
            } => {
                let name = valid_name(&name)?;
                check_password(&password)?;
                let code = normal(&code);
                let hash = self.hashed(move || hash_password(&password)).await??;
                let (account, opened) = if self.store.claimed()? {
                    self.store.create_member(&name, &hash, &code, self.open)?
                } else if self.setup_code.as_deref().map(normal) == Some(code) {
                    (self.store.create_owner(&name, &hash)?, None)
                } else {
                    return Err(ErrorCode::InvalidCode);
                };
                self.store.sign_in(account.user, &hash, &token, "")?;
                (account.user, opened)
            }
            Auth::Password {
                name,
                password,
                code,
            } => {
                if password.len() > MAX_PASSWORD {
                    return Err(ErrorCode::WrongCredentials);
                }
                let found = self.store.credentials(name.trim())?;
                let (account, hash) = found.ok_or(ErrorCode::WrongCredentials)?;
                let known = hash.clone();
                if !self.hashed(move || verify(&password, &known)).await? {
                    return Err(ErrorCode::WrongCredentials);
                }
                let user = account.user;
                let opened = self.store.sign_in(user, &hash, &token, &normal(&code))?;
                (user, opened)
            }
        };
        Ok(SignedIn {
            user,
            token,
            new: true,
            opened,
        })
    }

    /// Changes a password for someone who knows the old one. `token` stays valid.
    pub(crate) async fn change_password(
        &self,
        address: IpAddr,
        account: &Account,
        token: &Token,
        (Secret(old), Secret(new)): (Secret, Secret),
    ) -> Outcome<()> {
        let address = subscriber(address);
        let _attempt = self.attempt(address)?;
        check_password(&new)?;
        let found = self.store.credentials(&account.name)?;
        let (_, hash) = found.ok_or(ErrorCode::SignedOut)?;
        let known = hash.clone();
        let right = old.len() <= MAX_PASSWORD && self.hashed(move || verify(&old, &known)).await?;
        if !right {
            self.failed(address);
            return Err(ErrorCode::WrongCredentials);
        }
        let new = self.hashed(move || hash_password(&new)).await??;
        self.store
            .set_password(account.user, &new, Some((&hash, token)))
    }

    /// Makes a random password, and its hash for the database.
    pub(crate) async fn random_password(&self) -> Outcome<(Secret, String)> {
        let password = code()?;
        let typed = password.clone();
        let hash = self.hashed(move || hash_password(&typed)).await??;
        Ok((Secret(password), hash))
    }

    /// Hashes away from the threads that forward voice.
    async fn hashed<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Outcome<T> {
        let _place = self
            .waiting
            .try_acquire()
            .map_err(|_| ErrorCode::TooManyAttempts)?;
        let turn = Arc::clone(&self.hashes).acquire_owned().await;
        // The work goes on when the client is gone, so it keeps its turn until the end.
        let work = move || {
            let _turn = turn;
            work()
        };
        spawn_blocking(work).await.map_err(|error| {
            error!("hashing a password failed: {error}");
            ErrorCode::Internal
        })
    }

    /// Runs an attempt to use a code, within the limit on wrong ones.
    pub(crate) fn limited<T>(
        &self,
        address: IpAddr,
        attempt: impl FnOnce() -> Outcome<T>,
    ) -> Outcome<T> {
        let address = subscriber(address);
        self.check_limit(address)?;
        let result = attempt();
        if result.is_err() {
            self.failed(address);
        }
        result
    }

    fn attempts(&self) -> MutexGuard<'_, HashMap<IpAddr, Attempts>> {
        self.attempts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check_limit(&self, address: IpAddr) -> Outcome<()> {
        let mut attempts = self.attempts();
        attempts.retain(|_, a| a.undecided > 0 || a.since.elapsed() < WINDOW);
        let Some(attempts) = attempts.get_mut(&address) else {
            return Ok(());
        };
        if attempts.since.elapsed() >= WINDOW {
            attempts.since = Instant::now();
            attempts.wrong = 0;
        }
        if attempts.wrong + attempts.undecided < ATTEMPTS {
            Ok(())
        } else {
            Err(ErrorCode::TooManyAttempts)
        }
    }

    /// Starts an attempt that takes a while, within the limit.
    fn attempt(&self, address: IpAddr) -> Outcome<Attempt<'_>> {
        self.check_limit(address)?;
        count(&mut self.attempts(), address).undecided += 1;
        Ok(Attempt {
            accounts: self,
            address,
        })
    }

    fn failed(&self, address: IpAddr) {
        count(&mut self.attempts(), address).wrong += 1;
    }
}

fn count(attempts: &mut HashMap<IpAddr, Attempts>, address: IpAddr) -> &mut Attempts {
    attempts.entry(address).or_insert_with(|| Attempts {
        since: Instant::now(),
        wrong: 0,
        undecided: 0,
    })
}

/// The address that stands for a whole subscriber: with IPv6 they have 2^64 of them.
fn subscriber(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => {
            let network = u128::from(address) >> 64 << 64;
            IpAddr::V6(Ipv6Addr::from(network))
        }
        address @ IpAddr::V4(_) => address,
    }
}

fn valid_name(name: &str) -> Outcome<String> {
    let name = name.trim();
    let valid =
        !name.is_empty() && name.chars().count() <= MAX_NAME && !name.chars().any(char::is_control);
    valid.then(|| name.to_owned()).ok_or(ErrorCode::InvalidName)
}

fn check_password(password: &str) -> Outcome<()> {
    if password.chars().count() < MIN_PASSWORD || password.len() > MAX_PASSWORD {
        return Err(ErrorCode::InvalidPassword);
    }
    Ok(())
}

/// Gives the account of this name a random password, while the server may run. `None`
/// if there is no such account.
pub(crate) fn reset_by_name(store: &Store, name: &str) -> Outcome<Option<String>> {
    let Some((account, _)) = store.credentials(name.trim())? else {
        return Ok(None);
    };
    let password = code()?;
    store.set_password(account.user, &hash_password(&password)?, None)?;
    Ok(Some(password))
}

fn hash_password(password: &str) -> Outcome<String> {
    let salt = SaltString::encode_b64(&random::<16>()?).map_err(|_| ErrorCode::Internal)?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| ErrorCode::Internal)
}

fn verify(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

/// A random code of 60 bits, such as `7KQ2-XM9P-4TRD`.
pub(crate) fn code() -> Outcome<String> {
    let mut text = String::new();
    for (index, byte) in random::<12>()?.into_iter().enumerate() {
        if index % 4 == 0 && index > 0 {
            text.push('-');
        }
        text.push(char::from(ALPHABET[usize::from(byte) % ALPHABET.len()]));
    }
    Ok(text)
}

/// The code as it is compared, however it was typed.
pub(crate) fn normal(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn random<const N: usize>() -> Outcome<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|error| {
        error!("the system has no random numbers: {error}");
        ErrorCode::Internal
    })?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_read_however_they_are_typed() {
        let code = code().unwrap();
        assert_eq!(code.len(), 14);
        assert_eq!(
            normal(&code.to_lowercase().replace('-', " ")),
            normal(&code)
        );
    }

    #[tokio::test]
    async fn undecided_attempts_count_too() {
        let store = Arc::new(Store::in_memory().unwrap());
        store.create_owner("a", "not a hash").unwrap();
        let accounts = Accounts::new(store, String::new(), false).unwrap();
        let home = IpAddr::from([192, 0, 2, 1]);
        let wrong = || Auth::Password {
            name: "a".to_owned(),
            password: "wrong horse".to_owned(),
            code: String::new(),
        };
        // Nothing is decided while no hash gets its turn.
        let turns = accounts.hashes.acquire_many(HASHES as u32).await.unwrap();
        let mut waiting: Vec<_> = (0..ATTEMPTS)
            .map(|_| Box::pin(accounts.sign_in(home, wrong())))
            .collect();
        for attempt in &mut waiting {
            let waits = tokio::time::timeout(Duration::from_millis(1), attempt).await;
            assert!(waits.is_err());
        }
        let refused = accounts.sign_in(home, wrong()).await.err();
        assert_eq!(refused, Some(ErrorCode::TooManyAttempts));
        assert!(accounts.check_limit(IpAddr::from([192, 0, 2, 2])).is_ok());
        // Those who go away leave nothing behind.
        drop(waiting);
        drop(turns);
        let decided = accounts.sign_in(home, wrong()).await.err();
        assert_eq!(decided, Some(ErrorCode::WrongCredentials));
    }

    #[test]
    fn an_ipv6_network_is_one_subscriber() {
        let at = |text: &str| subscriber(text.parse().unwrap());
        assert_eq!(at("2001:db8::1"), at("2001:db8::ffff:2"));
        assert_ne!(at("2001:db8::1"), at("2001:db8:0:1::1"));
        assert_eq!(at("::ffff:192.0.2.1"), at("192.0.2.1"));
    }

    #[test]
    fn passwords_verify_only_themselves() {
        let hash = hash_password("correct horse").unwrap();
        assert!(verify("correct horse", &hash));
        assert!(!verify("wrong horse", &hash));
    }
}

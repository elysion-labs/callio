//! Signing in: passwords, codes and the limit on wrong attempts.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex, PoisonError},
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
/// Wrong attempts from one address in [`WINDOW`].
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
    hashes: Semaphore,
    failures: Mutex<HashMap<IpAddr, (Instant, u32)>>,
}

/// A successful sign-in.
pub(crate) struct SignedIn {
    pub(crate) account: Account,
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
            hashes: Semaphore::new(HASHES),
            failures: Mutex::default(),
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
        if self.blocked(address) {
            return Err(ErrorCode::TooManyAttempts);
        }
        let result = self.check(auth).await;
        if let Err(ErrorCode::WrongCredentials | ErrorCode::InvalidCode | ErrorCode::SignedOut) =
            result
        {
            self.failed(address);
        }
        result
    }

    async fn check(&self, auth: Auth) -> Outcome<SignedIn> {
        let mut opened = None;
        let account = match auth {
            Auth::Token(token) => {
                let account = self.store.token_account(&token)?;
                return Ok(SignedIn {
                    account: account.ok_or(ErrorCode::SignedOut)?,
                    token,
                    new: false,
                    opened,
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
                if self.store.claimed()? {
                    let created = self.store.create_member(&name, &hash, &code, self.open)?;
                    opened = created.1;
                    created.0
                } else if self.setup_code.as_deref().map(normal) == Some(code) {
                    self.store.create_owner(&name, &hash)?
                } else {
                    return Err(ErrorCode::InvalidCode);
                }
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
                if !self.hashed(move || verify(&password, &hash)).await? {
                    return Err(ErrorCode::WrongCredentials);
                }
                let code = normal(&code);
                if !code.is_empty() {
                    opened = self.store.use_invite(account.user, &code)?;
                }
                account
            }
        };
        let token = Token(random()?);
        self.store.add_token(account.user, &token)?;
        Ok(SignedIn {
            account,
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
        if self.blocked(address) {
            return Err(ErrorCode::TooManyAttempts);
        }
        check_password(&new)?;
        let found = self.store.credentials(&account.name)?;
        let (_, hash) = found.ok_or(ErrorCode::SignedOut)?;
        let known = old.len() <= MAX_PASSWORD && self.hashed(move || verify(&old, &hash)).await?;
        if !known {
            self.failed(address);
            return Err(ErrorCode::WrongCredentials);
        }
        let hash = self.hashed(move || hash_password(&new)).await??;
        self.store.set_password(account.user, &hash, Some(token))
    }

    /// Gives an account a random password and signs it out everywhere.
    pub(crate) async fn reset_password(&self, user: u32) -> Outcome<Secret> {
        let password = code()?;
        let typed = password.clone();
        let hash = self.hashed(move || hash_password(&typed)).await??;
        self.store.set_password(user, &hash, None)?;
        Ok(Secret(password))
    }

    /// Hashes away from the threads that forward voice.
    async fn hashed<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Outcome<T> {
        let _permit = self.hashes.acquire().await;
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
        if self.blocked(address) {
            return Err(ErrorCode::TooManyAttempts);
        }
        let result = attempt();
        if result.is_err() {
            self.failed(address);
        }
        result
    }

    fn blocked(&self, address: IpAddr) -> bool {
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        failures.retain(|_, (since, _)| since.elapsed() < WINDOW);
        failures
            .get(&address)
            .is_some_and(|(_, count)| *count >= ATTEMPTS)
    }

    fn failed(&self, address: IpAddr) {
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        failures.entry(address).or_insert((Instant::now(), 0)).1 += 1;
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

    #[test]
    fn passwords_verify_only_themselves() {
        let hash = hash_password("correct horse").unwrap();
        assert!(verify("correct horse", &hash));
        assert!(!verify("wrong horse", &hash));
    }
}

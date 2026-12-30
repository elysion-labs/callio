//! Finding a server and signing in.

use callio_client::{
    Account, Auth, ErrorCode, Fingerprint, Invite, MAX_NAME, MIN_PASSWORD, ServerAddress,
    ServerInfo, SignInError, Token, look_up, sign_in,
};
use nsh_core::{prelude::*, storage::Storage};

const DEFAULT_PORT: u16 = 7340;

/// Where a problem shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    Link,
    Host,
    Fingerprint,
    Code,
    Name,
    Password,
    /// Under the whole form.
    Form,
}

type Problem = (Field, SharedString);

/// The server and account of the last sign-in.
#[derive(Clone)]
pub(crate) struct Saved {
    pub(crate) server: ServerAddress,
    pub(crate) name: String,
    pub(crate) token: Token,
}

impl Saved {
    pub(crate) fn load() -> Option<Self> {
        Some(Self {
            server: ServerAddress {
                host: Storage::get_item("server")?,
                fingerprint: Self::last_server()?,
            },
            name: Storage::get_item("server-name")?,
            token: Token(from_hex(&Storage::get_item("token")?)?),
        })
    }

    fn save(&self) {
        for (key, value) in [
            ("server", self.server.host.clone()),
            ("fingerprint", self.server.fingerprint.to_string()),
            ("server-name", self.name.clone()),
            ("token", to_hex(&self.token.0)),
        ] {
            // Losing it costs only signing in again.
            let _ = Storage::set_item(key, value.as_str());
        }
    }

    /// The server of the last sign-in, also after signing out.
    pub(crate) fn last_server() -> Option<Fingerprint> {
        Storage::get_item("fingerprint")?.parse().ok()
    }

    /// Forgets the account but not the server.
    pub(crate) fn forget() {
        Storage::remove_item("token");
    }
}

/// What the user fills in before there is an account.
#[derive(Clone, Copy)]
pub(crate) struct Setup {
    /// Type the address and the fingerprint instead of using a link.
    pub(crate) by_hand: Signal<bool>,
    pub(crate) link: Signal<String>,
    pub(crate) host: Signal<String>,
    pub(crate) fingerprint: Signal<String>,
    /// The invite, or the code that makes the first account the owner.
    pub(crate) code: Signal<String>,
    pub(crate) name: Signal<String>,
    pub(crate) password: Signal<String>,
    /// Create an account instead of signing in to one.
    pub(crate) registering: Signal<bool>,
    /// An attempt to find a server or to sign in runs.
    pub(crate) busy: Signal<bool>,
    /// Counts the attempts. What an old one brings is ignored.
    attempts: Stored<u64>,
    problem: Signal<Option<Problem>>,
    found: Signal<Option<(ServerAddress, ServerInfo)>>,
}

impl Setup {
    pub(crate) fn new() -> Self {
        let saved = |key| signal(Storage::get_item(key).unwrap_or_default());
        let host = saved("server");
        Self {
            by_hand: signal(host.with_untracked(|host| !host.is_empty())),
            link: signal(String::new()),
            host,
            fingerprint: saved("fingerprint"),
            code: signal(String::new()),
            name: saved("name"),
            password: signal(String::new()),
            registering: signal(true),
            busy: signal(false),
            attempts: stored(0),
            problem: signal(None),
            found: signal(None),
        }
    }

    pub(crate) fn problem(&self, field: Field) -> Option<SharedString> {
        let problem = self.problem.get()?;
        (problem.0 == field).then_some(problem.1)
    }

    pub(crate) fn report(&self, field: Field, message: impl Into<SharedString>) {
        self.problem.set(Some((field, message.into())));
    }

    pub(crate) fn clear_problem(&self) {
        self.problem.set(None);
    }

    /// The server that was found, for the page that signs in.
    pub(crate) fn server<T>(&self, read: impl FnOnce(&ServerInfo) -> T) -> Option<T> {
        self.found
            .with(|found| found.as_ref().map(|(_, info)| read(info)))
    }

    /// Whether the account to create owns the server.
    pub(crate) fn owning(&self) -> bool {
        self.server(|info| !info.claimed).unwrap_or(false)
    }

    /// Whether the server wants a code that the link did not bring.
    pub(crate) fn needs_code(&self) -> bool {
        self.owning() || (self.registering.get() && self.server(|info| !info.open) == Some(true))
    }

    /// Begins an attempt, which counts until the next one or [`abandon`](Self::abandon).
    pub(crate) fn begin(&self) -> u64 {
        self.busy.set(true);
        self.attempts.with(|attempts| {
            *attempts += 1;
            *attempts
        })
    }

    /// Ends an attempt. `false` means that nobody waits for it any more, so that nothing
    /// may come of it.
    #[must_use]
    pub(crate) fn finish(&self, attempt: u64) -> bool {
        let counts = self.attempts.get() == attempt;
        if counts {
            self.abandon();
        }
        counts
    }

    /// Makes the attempt that runs an old one, because the user went elsewhere.
    pub(crate) fn abandon(&self) {
        self.attempts.with(|attempts| *attempts += 1);
        self.busy.set(false);
    }

    /// Reads the address and asks the server what it is. Fails without an error where
    /// something is missing in the form, or when the attempt is an old one by then.
    pub(crate) async fn find(self) -> Result<(), Option<SignInError>> {
        self.clear_problem();
        let (server, code) = self.address().ok_or(None)?;
        self.turn_to(&server, code);
        let attempt = self.begin();
        let answer = ask(&server).await;
        if !self.finish(attempt) {
            return Err(None);
        }
        match answer {
            Ok(info) => {
                // Without an invite, only people who have an account get in.
                if info.claimed && !info.open && self.code.with_untracked(String::is_empty) {
                    self.registering.set(false);
                }
                self.found.set(Some((server, info)));
                Ok(())
            }
            Err(error) => {
                self.report(Field::Form, explain(error));
                Err(Some(error))
            }
        }
    }

    /// Forgets what was typed for another server: this one must not get to know it.
    fn turn_to(&self, server: &ServerAddress, code: Option<String>) {
        let same = self.found.with_untracked(|found| {
            let found = found.as_ref();
            found.is_some_and(|(found, _)| found.fingerprint == server.fingerprint)
        });
        batch(|| {
            if !same {
                self.found.set(None);
                self.password.set(String::new());
                self.code.set(String::new());
            }
            if let Some(code) = code {
                self.code.set(code);
            }
        });
    }

    /// The server that the user chose, and the code that came with a link.
    fn address(&self) -> Option<(ServerAddress, Option<String>)> {
        let text = |field: Signal<String>| field.get_untracked().trim().to_owned();
        if !self.by_hand.get_untracked() {
            let Ok(invite) = text(self.link).parse::<Invite>() else {
                self.report(Field::Link, "链接不完整，应以 callio:// 开头，请重新复制");
                return None;
            };
            let server = ServerAddress {
                host: invite.server,
                fingerprint: invite.fingerprint,
            };
            return Some((server, Some(invite.code)));
        }
        let mut host = text(self.host);
        if host.is_empty() {
            self.report(Field::Host, "请填写服务器地址");
            return None;
        }
        if !host.contains(':') {
            host = format!("{host}:{DEFAULT_PORT}");
        }
        let typed = text(self.fingerprint);
        let Ok(fingerprint) = typed.parse::<Fingerprint>() else {
            let length = typed.chars().filter(|c| !c.is_whitespace()).count();
            let message = format!("指纹应为 64 位十六进制，现在是 {length} 位");
            self.report(Field::Fingerprint, message);
            return None;
        };
        Some((ServerAddress { host, fingerprint }, None))
    }

    /// Creates the account or signs in. The attempt goes on until
    /// [`finish`](Self::finish), and only then the account may be [kept](Self::keep).
    pub(crate) async fn enter(self) -> Option<(u64, Saved, Account)> {
        self.clear_problem();
        let (server, info) = self.found.get_untracked()?;
        let text = |field: Signal<String>| field.get_untracked().trim().to_owned();
        let (name, code) = (text(self.name), text(self.code));
        // Spaces may be part of a password.
        let password = self.password.get_untracked();
        let creating = !info.claimed || self.registering.get_untracked();
        if creating && code.is_empty() && !(info.claimed && info.open) {
            self.report(Field::Code, "请填写这个码");
            return None;
        }
        // An older account may have a longer name.
        if name.is_empty() || (creating && name.chars().count() > MAX_NAME) {
            self.report(Field::Name, format!("名字应为 1 到 {MAX_NAME} 个字"));
            return None;
        }
        if password.chars().count() < MIN_PASSWORD {
            self.report(Field::Password, format!("密码至少 {MIN_PASSWORD} 位"));
            return None;
        }
        let _ = Storage::set_item("name", name.as_str());
        let attempt = self.begin();
        let answer = if creating {
            let auth = Auth::Register {
                name,
                password,
                code,
            };
            request(&server, auth).await
        } else {
            let auth = |code| Auth::Password {
                name: name.clone(),
                password: password.clone(),
                code,
            };
            let used = !code.is_empty();
            match request(&server, auth(code)).await {
                // The password was right. The link that made the account brings a code
                // that works only once.
                Err(SignInError::Refused(ErrorCode::InvalidCode))
                    if used && self.attempts.get() == attempt =>
                {
                    request(&server, auth(String::new())).await
                }
                answer => answer,
            }
        };
        match answer {
            Ok((account, token)) => {
                let saved = Saved {
                    server,
                    name: info.name,
                    token,
                };
                Some((attempt, saved, account))
            }
            Err(error) => {
                if !self.finish(attempt) {
                    return None;
                }
                let field = match error {
                    SignInError::Refused(ErrorCode::InvalidCode) if self.needs_code_untracked() => {
                        Field::Code
                    }
                    SignInError::Refused(ErrorCode::InvalidName | ErrorCode::NameTaken) => {
                        Field::Name
                    }
                    SignInError::Refused(
                        ErrorCode::InvalidPassword | ErrorCode::WrongCredentials,
                    ) => Field::Password,
                    _ => Field::Form,
                };
                let message = match error {
                    SignInError::Refused(ErrorCode::InvalidCode) if info.claimed => {
                        "邀请无效或已过期。已经有账号的话，请切换到“登录”"
                    }
                    error => explain(error),
                };
                self.report(field, message);
                None
            }
        }
    }

    /// Remembers the account, and forgets what the user typed to get in.
    pub(crate) fn keep(&self, saved: &Saved) {
        self.password.set(String::new());
        self.code.set(String::new());
        self.link.set(String::new());
        saved.save();
    }

    fn needs_code_untracked(self) -> bool {
        untracked(|| self.needs_code())
    }
}

/// Asks a server what it is.
pub(crate) async fn ask(server: &ServerAddress) -> Result<ServerInfo, SignInError> {
    match look_up(server.clone()) {
        Ok(answer) => answer.await.unwrap_or(Err(SignInError::Unreachable)),
        Err(error) => {
            tracing::error!("cannot look for the server: {error}");
            Err(SignInError::Unreachable)
        }
    }
}

async fn request(server: &ServerAddress, auth: Auth) -> Result<(Account, Token), SignInError> {
    match sign_in(server.clone(), auth) {
        Ok(answer) => answer.await.unwrap_or(Err(SignInError::Unreachable)),
        Err(error) => {
            tracing::error!("cannot sign in: {error}");
            Err(SignInError::Unreachable)
        }
    }
}

/// Why the client is not signed in, in the user's words.
pub(crate) fn explain(error: SignInError) -> &'static str {
    match error {
        SignInError::Unreachable => "连不上服务器。请检查地址，并确认服务器已启动、UDP 端口已放行",
        SignInError::FingerprintMismatch => "服务器证书与指纹不符。请核对指纹，或联系管理员",
        SignInError::Refused(code) => refusal(code),
    }
}

/// Why the server refused, in the user's words.
pub(crate) fn refusal(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::UnsupportedVersion => "版本与服务器不兼容，请更新 Callio 或服务器",
        ErrorCode::InvalidName => "这个名字不能用，请换一个",
        ErrorCode::NameTaken => "这个名字已经有人用了",
        ErrorCode::InvalidPassword => "这个密码不能用，请换一个",
        ErrorCode::WrongCredentials => "名字或密码不对",
        ErrorCode::InvalidCode => "邀请无效或已过期",
        ErrorCode::SignedOut => "登录已失效，请重新登录",
        ErrorCode::TooManyAttempts => "试得太频繁了，请过一分钟再试",
        ErrorCode::ServerFull => "服务器已满，请稍后再试",
        ErrorCode::NotAllowed => "你没有权限这样做",
        ErrorCode::NoSuchRoom => "这个房间已经不在了",
        ErrorCode::RoomFull => "房间已满",
        ErrorCode::InvalidRoom => "房间名或人数不对",
        ErrorCode::RoomNameTaken => "已经有同名房间",
        ErrorCode::TooManyRooms => "房间数量已到上限",
        ErrorCode::InvalidImage => "这张图片用不了，请换一张",
        ErrorCode::AlreadyPlaying => "已经有人在播放了",
        ErrorCode::UnexpectedMessage | ErrorCode::Internal => "服务器出错了，请重试",
    }
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a string cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes().as_chunks::<2>();
    if digits.0.len() != N || !digits.1.is_empty() {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, digits) in bytes.iter_mut().zip(digits.0) {
        let [high, low] = digits.map(|digit| char::from(digit).to_digit(16));
        *byte = u8::try_from(high? * 16 + low?).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_survive_saving() {
        let token = [0, 1, 0x7f, 0xff];
        assert_eq!(from_hex(&to_hex(&token)), Some(token));
        for broken in ["", "00", "0001zzff", "00017ff", "00017fff00"] {
            assert_eq!(from_hex::<4>(broken), None, "{broken}");
        }
    }
}

//! One client connection, from handshake to disconnect.

use std::{io::Cursor, sync::Arc, time::Duration};

use anyhow::{Context, bail};
use callio_proto::{
    Account, Auth, ClientMessage, ErrorCode, FileReply, FileRequest, MAX_AVATAR, MAX_AVATAR_SIDE,
    NOT_SIGNED_OUT, Notice, PROTOCOL_VERSION, SIGNED_OUT, ServerMessage, Token,
};
use callio_transport::{ControlReceiver, ControlSender};
use image::{ImageFormat, ImageReader, Limits};
use quinn::{Connection, Incoming};
use tokio::{
    sync::{SemaphorePermit, mpsc},
    time::timeout,
};
use tracing::{debug, info};

use crate::{
    Shared,
    accounts::SignedIn,
    state::{OUTBOX, State},
    store::Outcome,
};

/// A client that takes no notices must not collect them.
const NOTICE_TIME: Duration = Duration::from_secs(5);

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Enough to type a password: the app keeps the connection only while it signs in.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const FILE_TIMEOUT: Duration = Duration::from_secs(30);
const REFUSAL_GRACE: Duration = Duration::from_secs(1);

/// Removes the client when its session ends in any way, including a panic.
struct Registration<'a> {
    state: &'a State,
    sender: u32,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.state.remove(self.sender);
    }
}

pub(crate) async fn serve(incoming: Incoming, shared: Arc<Shared>) {
    if let Err(error) = run(incoming, &shared).await {
        debug!("session ended: {error:#}");
    }
}

async fn run(incoming: Incoming, shared: &Shared) -> anyhow::Result<()> {
    let connection = incoming.await.context("handshake")?;
    let state = &shared.state;
    let (mut control_out, mut control_in) = timeout(HELLO_TIMEOUT, greet(&connection, shared))
        .await
        .context("no hello in time")??;
    let auth = timeout(AUTH_TIMEOUT, control_in.recv())
        .await
        .context("no sign-in in time")??;
    let auth = match auth {
        // The client only looked at the greeting.
        None => return Ok(()),
        Some(ClientMessage::Auth(auth)) => Ok(auth),
        Some(_) => Err(ErrorCode::UnexpectedMessage),
    };
    let (outbox, mut messages) = mpsc::channel(OUTBOX);
    let registered = tokio::select! {
        registered = register(&connection, auth, outbox, shared) => registered,
        // Nobody waits for the answer any more.
        _ = connection.closed() => return Ok(()),
    };
    let (_place, sender, account, token, new) = match registered {
        Ok(registered) => registered,
        Err(code) => return refuse(&connection, &mut control_out, code).await,
    };
    let _registration = Registration { state, sender };
    let user = account.user;
    info!(sender, user, "client connected");
    let welcome = ServerMessage::Welcome {
        sender,
        account: account.clone(),
        token: new.then_some(token),
    };
    control_out.send(&welcome).await?;
    state.announce();
    // On its own, because a client may allow no such stream.
    let version = Notice::Version(env!("CARGO_PKG_VERSION").to_owned());
    let told = connection.clone();
    tokio::spawn(async move {
        for notice in [
            version,
            Notice::PassesThrows,
            Notice::PassesMusic,
            Notice::PassesVersions,
        ] {
            tell(told.clone(), notice).await;
        }
    });

    let requests = async {
        while let Some(message) = control_in.recv().await? {
            let outcome = match message {
                ClientMessage::Join { room } => state.join(sender, room),
                ClientMessage::Leave => {
                    state.leave(sender);
                    Ok(())
                }
                ClientMessage::SetPresence(presence) => {
                    state.set_presence(sender, presence);
                    Ok(())
                }
                ClientMessage::CreateRoom(settings) => state.create_room(sender, settings),
                ClientMessage::EditRoom { room, settings } => {
                    state.edit_room(sender, room, settings)
                }
                ClientMessage::DeleteRoom { room } => state.delete_room(sender, room),
                ClientMessage::SetRole { user, role } => state.set_role(sender, user, role),
                ClientMessage::CreateInvite { room } => state.create_invite(sender, room),
                ClientMessage::UseInvite { code } => {
                    let used = shared.use_invite(&connection, user, &code);
                    used.map(|room| {
                        tokio::spawn(tell(connection.clone(), Notice::InviteUsed { room }));
                    })
                }
                ClientMessage::PlayEffect { effect } => {
                    state.play_effect(sender, effect);
                    Ok(())
                }
                ClientMessage::Throw { to, emoji } => {
                    for connection in state.throw(sender, to) {
                        let from = sender;
                        tokio::spawn(tell(connection, Notice::Thrown { from, to, emoji }));
                    }
                    Ok(())
                }
                ClientMessage::ListenTogether { hear } => {
                    state.listen_together(sender, hear);
                    Ok(())
                }
                ClientMessage::StartPlaying { title } => state.start_playing(sender, title),
                ClientMessage::StopPlaying { sender: player } => state.stop_playing(sender, player),
                ClientMessage::ClientVersion(version) => {
                    state.set_version(sender, version);
                    Ok(())
                }
                ClientMessage::ListPeople => state.list_people(sender),
                ClientMessage::Kick { sender: target } => state.kick(sender, target),
                ClientMessage::RemoveAccount { user } => state.remove_account(sender, user),
                ClientMessage::ResetPassword { user } => shared.reset_password(sender, user).await,
                ClientMessage::ChangePassword { old, new } => {
                    let address = connection.remote_address().ip();
                    let changed =
                        shared
                            .accounts
                            .change_password(address, &account, &token, (old, new));
                    changed.await.map(|()| {
                        state.disconnect(user, Some(sender));
                        state.send(sender, ServerMessage::PasswordChanged);
                    })
                }
                ClientMessage::ListInvites => state.list_invites(sender),
                ClientMessage::RevokeInvite { id } => state.revoke_invite(sender, id),
                ClientMessage::SignOut => {
                    match shared.store.remove_token(&token) {
                        Ok(()) => connection.close(0_u32.into(), SIGNED_OUT),
                        Err(_) => connection.close(1_u32.into(), NOT_SIGNED_OUT),
                    }
                    return Ok(());
                }
                ClientMessage::Hello { .. } | ClientMessage::Auth(_) => bail!("a second greeting"),
            };
            if let Err(code) = outcome {
                state.refuse(sender, code);
            }
        }
        Ok(())
    };
    let voice = async {
        loop {
            state.relay(sender, &connection.read_datagram().await?);
        }
    };
    let files = async {
        loop {
            // One at a time, so a client cannot make the server hold many images.
            let (send, recv) = connection.accept_bi().await?;
            let streams = (ControlSender::new(send), ControlReceiver::new(recv));
            match timeout(FILE_TIMEOUT, serve_file(streams, user, shared)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => debug!("a file request failed: {error:#}"),
                Err(_) => debug!("a file request took too long"),
            }
        }
    };
    let replies = async {
        while let Some(message) = messages.recv().await {
            control_out.send(&message).await?;
        }
        Ok(())
    };
    let result = tokio::select! {
        result = requests => result,
        result = voice => result,
        result = files => result,
        result = replies => result,
    };
    info!(sender, "client disconnected");
    result
}

/// Signs a client in and adds it. Its place comes first, so that a full server neither
/// makes an account nor uses up an invite.
async fn register<'a>(
    connection: &Connection,
    auth: Outcome<Auth>,
    outbox: mpsc::Sender<ServerMessage>,
    shared: &'a Shared,
) -> Outcome<(SemaphorePermit<'a>, u32, Account, Token, bool)> {
    let auth = auth?;
    let place = shared.places.try_acquire();
    let place = place.map_err(|_| ErrorCode::ServerFull)?;
    let address = connection.remote_address().ip();
    let SignedIn {
        user,
        token,
        new,
        opened,
    } = shared.accounts.sign_in(address, auth).await?;
    shared.state.admit(user, opened);
    let (sender, account) = shared.state.add(&token, connection.clone(), outbox)?;
    Ok((place, sender, account, token, new))
}

/// Gives up on a client that does not take it in time.
async fn tell(connection: Connection, notice: Notice) {
    let telling = async {
        if let Ok(stream) = connection.open_uni().await {
            let mut stream = ControlSender::new(stream);
            if stream.send(&notice).await.is_ok() {
                stream.finish();
            }
        }
    };
    let _ = timeout(NOTICE_TIME, telling).await;
}

async fn greet(
    connection: &Connection,
    shared: &Shared,
) -> anyhow::Result<(ControlSender, ControlReceiver)> {
    let (send, recv) = connection.accept_bi().await?;
    let mut control_out = ControlSender::new(send);
    let mut control_in = ControlReceiver::new(recv);
    let info = match control_in.recv().await? {
        Some(ClientMessage::Hello { version }) if version == PROTOCOL_VERSION => {
            shared.accounts.info()
        }
        Some(ClientMessage::Hello { .. }) => Err(ErrorCode::UnsupportedVersion),
        _ => Err(ErrorCode::UnexpectedMessage),
    };
    match info {
        Ok(info) => {
            control_out.send(&ServerMessage::Greeting(info)).await?;
            Ok((control_out, control_in))
        }
        Err(code) => {
            refuse(connection, &mut control_out, code).await?;
            bail!("refused: {code:?}")
        }
    }
}

async fn refuse(
    connection: &Connection,
    control_out: &mut ControlSender,
    code: ErrorCode,
) -> anyhow::Result<()> {
    control_out.send(&ServerMessage::Error { code }).await?;
    // Closing at once could discard the reason before it is delivered.
    let _ = timeout(REFUSAL_GRACE, connection.closed()).await;
    Ok(())
}

async fn serve_file(
    (mut reply, mut request): (ControlSender, ControlReceiver),
    user: u32,
    shared: &Shared,
) -> anyhow::Result<()> {
    let outcome = match request.recv().await?.context("an empty file request")? {
        FileRequest::PutAvatar(image) => check_avatar(image)
            .await
            .and_then(|image| shared.state.set_avatar(user, Some(&image)))
            .map(|()| FileReply::Done),
        FileRequest::RemoveAvatar => shared
            .state
            .set_avatar(user, None)
            .map(|()| FileReply::Done),
        FileRequest::GetAvatar(id) => shared
            .store
            .avatar(id)
            .and_then(|image| image.ok_or(ErrorCode::InvalidImage))
            .map(FileReply::Avatar),
    };
    reply
        .send(&outcome.unwrap_or_else(FileReply::Refused))
        .await?;
    reply.finish();
    Ok(())
}

/// Decodes the image, so that others get only pictures their systems can show.
async fn check_avatar(image: Vec<u8>) -> Outcome<Vec<u8>> {
    if image.len() > MAX_AVATAR {
        return Err(ErrorCode::InvalidImage);
    }
    let decoded = tokio::task::spawn_blocking(move || {
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_AVATAR_SIDE);
        limits.max_image_height = Some(MAX_AVATAR_SIDE);
        let mut reader = ImageReader::with_format(Cursor::new(&image), ImageFormat::Jpeg);
        reader.limits(limits);
        reader.decode().is_ok().then_some(image)
    });
    let decoded = decoded.await.map_err(|_| ErrorCode::Internal)?;
    decoded.ok_or(ErrorCode::InvalidImage)
}

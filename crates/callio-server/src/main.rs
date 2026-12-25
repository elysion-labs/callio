//! Runs a Callio server:
//! `callio-server [ADDRESS] [DATA_DIRECTORY] [--name NAME] [--host HOST] [--open]`.
//!
//! For someone who forgot their password, the owner too, while the server may run:
//! `callio-server reset-password NAME [DATA_DIRECTORY]`.

use std::{
    env, fs,
    io::Write,
    net::{SocketAddr, UdpSocket},
    path::Path,
    sync::Arc,
};

use anyhow::{Context, bail};
use callio_server::{Options, Server, Store};
use callio_transport::{Link, ServerIdentity};

const DEFAULT_ADDRESS: &str = "0.0.0.0:7340";
const DEFAULT_DATA: &str = "callio-data";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let mut options = Options::default();
    let mut host = None;
    let mut positional = Vec::new();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--open" => options.open = true,
            "--name" => options.name = args.next().context("--name needs a name")?,
            "--host" => host = Some(args.next().context("--host needs a host name")?),
            flag if flag.starts_with("--") => bail!("unknown option {flag}"),
            _ => positional.push(arg),
        }
    }
    if positional
        .first()
        .is_some_and(|arg| arg == "reset-password")
    {
        return reset_password(&positional[1..]);
    }
    let mut positional = positional.into_iter();
    let address: SocketAddr = positional
        .next()
        .as_deref()
        .unwrap_or(DEFAULT_ADDRESS)
        .parse()
        .context("the address must look like 0.0.0.0:7340")?;
    let data = positional.next().unwrap_or_else(|| DEFAULT_DATA.to_owned());
    let data = Path::new(&data);

    let identity = load_identity(data)?;
    let store = Arc::new(Store::open(&data.join("callio.db"))?);
    let server =
        Server::bind(address, &identity, store, options).context("could not bind the address")?;
    let port = server.local_addr()?.port();
    let host = host.unwrap_or_else(local_host);
    println!("Listening on {} (UDP)", server.local_addr()?);
    println!("Fingerprint {}", identity.fingerprint());
    let code = server.setup_code();
    let link = Link {
        server: format!("{host}:{port}"),
        fingerprint: identity.fingerprint(),
        code: code.unwrap_or_default().to_owned(),
    };
    if code.is_some() {
        println!("\nThis server has no owner yet. Paste this link into Callio to become it:");
    } else {
        println!("\nPaste this link into Callio to sign in:");
    }
    println!("{link}\n\nIf others cannot reach {host}, start the server with --host ADDRESS.");
    tokio::select! {
        () = server.run() => {}
        result = stopped() => result?,
    }
    Ok(())
}

fn reset_password(args: &[String]) -> anyhow::Result<()> {
    let (name, data) = match args {
        [name] => (name, DEFAULT_DATA),
        [name, data] => (name, data.as_str()),
        _ => bail!("use: callio-server reset-password NAME [DATA_DIRECTORY]"),
    };
    let path = Path::new(data).join("callio.db");
    // Opening would create an empty one.
    if !path.exists() {
        bail!("there is no database at {}", path.display());
    }
    let password = callio_server::reset_password(&Store::open(&path)?, name)?;
    println!("The new password of {name}: {password}");
    Ok(())
}

/// Waits until the user or the system, such as Docker, ends the server.
async fn stopped() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

/// The address other computers on the network most likely reach.
fn local_host() -> String {
    // Connecting a UDP socket only chooses the route. It sends nothing.
    let route = || {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect("192.0.2.1:9").ok()?;
        Some(socket.local_addr().ok()?.ip().to_string())
    };
    route().unwrap_or_else(|| "localhost".to_owned())
}

/// Loads the server's identity, creating it on the first run. An incomplete identity
/// is an error, because replacing it would break every client's pinned fingerprint.
fn load_identity(directory: &Path) -> anyhow::Result<ServerIdentity> {
    let certificate = directory.join("server.crt");
    let key = directory.join("server.key");
    match (certificate.exists(), key.exists()) {
        (true, true) => Ok(ServerIdentity::from_der(
            fs::read(certificate)?,
            fs::read(key)?,
        )),
        (false, false) => {
            fs::create_dir_all(directory)?;
            let identity = ServerIdentity::generate()?;
            write_private(&key, identity.private_key_der())?;
            fs::write(certificate, identity.certificate_der())?;
            Ok(identity)
        }
        _ => bail!(
            "{} holds only one of server.crt and server.key; restore the other",
            directory.display()
        ),
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(bytes)?;
    Ok(())
}

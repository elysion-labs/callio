//! Runs a Callio server: `callio-server [ADDRESS] [DATA_DIRECTORY]`.

use std::{env, fs, io::Write, net::SocketAddr, path::Path};

use anyhow::{Context, bail};
use callio_server::Server;
use callio_transport::ServerIdentity;

const DEFAULT_ADDRESS: &str = "0.0.0.0:7340";
const DEFAULT_DATA: &str = "callio-data";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let mut args = env::args().skip(1);
    let address: SocketAddr = args
        .next()
        .as_deref()
        .unwrap_or(DEFAULT_ADDRESS)
        .parse()
        .context("the address must look like 0.0.0.0:7340")?;
    let data = args.next().unwrap_or_else(|| DEFAULT_DATA.to_owned());

    let identity = load_identity(Path::new(&data))?;
    let server = Server::bind(address, &identity).context("could not bind the address")?;
    println!("Listening on {} (UDP)", server.local_addr()?);
    println!("Fingerprint {}", identity.fingerprint());
    tokio::select! {
        () = server.run() => {}
        result = tokio::signal::ctrl_c() => result?,
    }
    Ok(())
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

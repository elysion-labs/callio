//! A client for the terminal: `callio-cli SERVER FINGERPRINT NAME ROOM [--fake]`.
//!
//! Type `m` to mute or unmute, `d` to list the devices, `i ID` or `o ID` to choose
//! one, and `q` to quit.

use std::{env, io, sync::Arc, thread};

use anyhow::{Context, bail};
use callio_audio_device::fake::FakeBackend;
use callio_client::{
    AudioBackend, AudioSelection, Client, ClientConfig, Command, ConnectionState, Snapshot,
    VoiceSettings,
};
use tokio::sync::mpsc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (fake, args): (Vec<_>, Vec<_>) = args.into_iter().partition(|arg| arg == "--fake");
    let [server, fingerprint, name, room] = args.as_slice() else {
        bail!("usage: callio-cli SERVER FINGERPRINT NAME ROOM [--fake]");
    };
    let room = room.parse().context("ROOM must be a number")?;
    let backend: Arc<dyn AudioBackend> = if fake.is_empty() {
        system_audio()?
    } else {
        Arc::new(FakeBackend::new(440.0))
    };
    let mut selection = AudioSelection::default();
    let client = Client::start(
        ClientConfig {
            server: server.clone(),
            fingerprint: fingerprint.parse()?,
            name: name.clone(),
            audio: selection.clone(),
            voice: VoiceSettings {
                // The fake microphone's tone is not speech.
                voice_threshold: fake.is_empty().then_some(0.5),
                ..VoiceSettings::default()
            },
        },
        backend,
    )?;
    client.command(Command::Join(room));

    let (lines, mut input) = mpsc::unbounded_channel();
    thread::spawn(move || {
        for line in io::stdin().lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let mut snapshots = client.subscribe();
    let mut shown = String::new();
    loop {
        let status = describe(&snapshots.borrow_and_update());
        if status != shown {
            println!("{status}");
            shown = status;
        }
        if matches!(snapshots.borrow().connection, ConnectionState::Failed(_)) {
            break;
        }
        tokio::select! {
            changed = snapshots.changed() => changed?,
            line = input.recv() => {
                let line = line.unwrap_or_else(|| "q".to_owned());
                let (key, id) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
                let id = (!id.is_empty()).then(|| id.trim().to_owned());
                match key {
                    "q" => break,
                    "m" => client.command(Command::SetMuted(!snapshots.borrow().muted)),
                    "d" => println!("{:#?}", snapshots.borrow().audio.devices),
                    "i" => selection.input = id,
                    "o" => selection.output = id,
                    _ => println!("m, d, i ID, o ID or q"),
                }
                if matches!(key, "i" | "o") {
                    client.command(Command::SelectAudio(selection.clone()));
                }
            }
        }
    }
    client.shutdown();
    Ok(())
}

fn system_audio() -> anyhow::Result<Arc<dyn AudioBackend>> {
    #[cfg(windows)]
    return Ok(Arc::new(callio_audio_device::WasapiBackend));
    #[cfg(not(windows))]
    bail!("audio devices are not supported on this system yet; use --fake");
}

fn describe(snapshot: &Snapshot) -> String {
    let members: Vec<_> = snapshot
        .members
        .values()
        .map(|member| {
            let link = member.link.map_or_else(
                || "-".to_owned(),
                |link| format!("{} ms, {}‰ loss", link.rtt_ms, link.loss_permille),
            );
            let mark = if member.speaking { "*" } else { "" };
            format!("{}{mark} ({link})", member.name)
        })
        .collect();
    let audio = &snapshot.audio;
    let errors: Vec<_> = [&audio.input_error, &audio.output_error]
        .into_iter()
        .flatten()
        .map(ToString::to_string)
        .collect();
    format!(
        "{:?} | room {:?} | muted {} | echo canceller {:?} | {} {}",
        snapshot.connection,
        snapshot.room,
        snapshot.muted,
        audio.aec,
        members.join(", "),
        errors.join("; "),
    )
}

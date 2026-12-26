//! A client for the terminal: `callio-cli LINK NAME ROOM [--new] [--fake]`.
//!
//! `LINK` is an invite, or `callio://HOST:PORT/#FINGERPRINT`. The password comes from
//! `CALLIO_PASSWORD`. `--new` creates the account.
//!
//! Type `m` to mute or unmute, `e NUMBER` to show an emoji, `t NUMBER` to
//! throw one at who threw last or at someone in the room, `p` to play what this computer
//! plays to the room or `p ID` for one of the programs and outputs that
//! `l` lists, `s` to stop it, `d` to list the devices,
//! `i ID` or `o ID` to choose one, and `q` to quit.

use std::{collections::HashMap, env, io, sync::Arc, thread};

use anyhow::{Context, anyhow, bail};
use callio_audio_device::fake::FakeBackend;
use callio_client::{
    AudioBackend, AudioSelection, Auth, Client, ClientConfig, Command, ConnectionState, Emoji,
    Invite, ServerAddress, Snapshot, Source, Suppressor, Talk, VoiceSettings, sign_in,
};
use tokio::sync::mpsc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (flags, args): (Vec<_>, Vec<_>) = args.into_iter().partition(|a| a.starts_with("--"));
    let [link, name, room] = args.as_slice() else {
        bail!("usage: callio-cli LINK NAME ROOM [--new] [--fake]");
    };
    let fake = flags.iter().any(|flag| flag == "--fake");
    let room = room.parse().context("ROOM must be a number")?;
    let password = env::var("CALLIO_PASSWORD").context("CALLIO_PASSWORD is not set")?;
    let Invite {
        server: host,
        fingerprint,
        code,
    } = link.parse()?;
    let server = ServerAddress { host, fingerprint };
    let name = name.clone();
    let auth = if flags.iter().any(|flag| flag == "--new") {
        Auth::Register {
            name,
            password,
            code,
        }
    } else {
        Auth::Password {
            name,
            password,
            code,
        }
    };
    let (_, token) = sign_in(server.clone(), auth)?
        .await?
        .map_err(|error| anyhow!("cannot sign in: {error:?}"))?;
    let backend: Arc<dyn AudioBackend> = if fake {
        Arc::new(FakeBackend::new(440.0))
    } else {
        system_audio()?
    };
    let mut selection = AudioSelection::default();
    let client = Client::start(
        ClientConfig {
            server,
            token,
            audio: selection.clone(),
            voice: VoiceSettings {
                // The fake microphone's tone is not speech, but noise.
                talk: if fake { Talk::Always } else { Talk::Voice(0.5) },
                noise_suppression: (!fake).then(Suppressor::default),
                ..VoiceSettings::default()
            },
            volumes: HashMap::new(),
        },
        Arc::clone(&backend),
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
                    "m" => {
                        // The command waits until nobody reads the snapshot.
                        let muted = snapshots.borrow().muted;
                        client.command(Command::SetMuted(!muted));
                    }
                    "d" => println!("{:#?}", snapshots.borrow().audio.devices),
                    "l" => println!("{:#?}", backend.sources().map(|all| {
                        let programs = all.programs.into_iter();
                        let programs = programs.map(|p| (p.id, p.name, p.sounds));
                        (programs.collect::<Vec<_>>(), all.outputs)
                    })),
                    "p" => {
                        let source = id.map_or(Source::Everything, |id| {
                            id.parse().map_or(Source::Output(id), Source::Program)
                        });
                        let programs = backend.sources().map(|all| all.programs);
                        let mut programs = programs.into_iter().flatten();
                        let title = programs
                            .find(|program| source == Source::Program(program.id))
                            .map(|program| program.name);
                        client.command(Command::Play { source, title });
                    }
                    "s" => {
                        let player = snapshots.borrow().player;
                        if let Some(player) = player {
                            client.command(Command::StopPlaying(player));
                        }
                    }
                    "i" => selection.input = id,
                    "o" => selection.output = id,
                    "e" | "t" => {
                        let number = id.and_then(|id| id.parse().ok()).unwrap_or(0);
                        match Emoji::ALL.get::<usize>(number) {
                            Some(emoji) if key == "e" => {
                                client.command(Command::SendEmoji(*emoji));
                            }
                            Some(&emoji) => {
                                let other = {
                                    let s = snapshots.borrow();
                                    let mut members = s.current().into_iter().flat_map(|r| &r.members);
                                    let first = members.find(|m| Some(m.sender) != s.me);
                                    // Back at who threw last, for a high five.
                                    let mut sent = s.emojis.iter().rev().map(|e| e.value);
                                    let thrower = sent.find(|sent| sent.to == s.me);
                                    thrower.map(|sent| sent.from).or(first.map(|m| m.sender))
                                };
                                if let Some(to) = other {
                                    client.command(Command::Throw { to, emoji });
                                }
                            }
                            None => println!("0 to {}", Emoji::ALL.len() - 1),
                        }
                    }
                    _ => println!("m, d, l, p ID, s, e NUMBER, t NUMBER, i ID, o ID or q"),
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
    let members = snapshot.current().map_or(&[][..], |room| &room.members);
    let members: Vec<_> = members
        .iter()
        .map(|member| {
            let link = snapshot.links.get(&member.sender).map_or_else(
                || "-".to_owned(),
                |link| format!("{} ms, {}‰ loss", link.rtt_ms, link.loss_permille),
            );
            let speaks = snapshot.speaking.contains(&member.sender);
            let mark = if speaks { "*" } else { "" };
            let plays = snapshot.player == Some(member.sender);
            let plays = if plays { " plays" } else { "" };
            format!("{}{mark}{plays} ({link})", member.account.name)
        })
        .collect();
    let audio = &snapshot.audio;
    let errors: Vec<_> = [&audio.input_error, &audio.output_error]
        .into_iter()
        .flatten()
        .map(ToString::to_string)
        .collect();
    format!(
        "{:?} | {:?} | room {:?} | muted {} | echo canceller {:?} | {} {}",
        snapshot.connection,
        snapshot.problem.as_ref().map(|problem| problem.value),
        snapshot.room,
        snapshot.muted,
        audio.aec,
        members.join(", "),
        errors.join("; "),
    )
}

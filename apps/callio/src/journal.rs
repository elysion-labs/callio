//! The log on this device, which the user can hand over to find out what went wrong or
//! runs slowly. Nothing sends it by itself.
//!
//! It holds only what Callio's own crates write: no names, addresses, passwords, tokens,
//! invites or voice.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    sync::{OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

use tracing_subscriber::{
    Layer, filter::Targets, fmt::MakeWriter, layer::SubscriberExt, util::SubscriberInitExt,
};

use crate::platform;

/// The file becomes the old one past this size. A call writes about 300 KB an hour.
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const CURRENT: &str = "callio.log";
const OLD: &str = "callio.1.log";
/// How long to wait for the writing thread.
const PATIENCE: Duration = Duration::from_secs(1);

static JOURNAL: OnceLock<Journal> = OnceLock::new();

enum Entry {
    Line(Vec<u8>),
    /// Answers once everything before it is in the file.
    Flush(mpsc::Sender<()>),
}

/// Passes lines on to a thread of its own, so that no audio waits for the disk.
#[derive(Clone)]
struct Journal {
    directory: PathBuf,
    entries: mpsc::Sender<Entry>,
}

/// Collects one line.
struct Line<'a> {
    journal: &'a Journal,
    text: Vec<u8>,
}

/// The files on the disk.
struct Files {
    directory: PathBuf,
    max: u64,
    current: File,
    size: u64,
}

/// Begins to write to the app's data directory. Later calls do nothing.
pub(crate) fn start(data: &Path) {
    if JOURNAL.get().is_some() {
        return;
    }
    let journal = match Journal::open(&data.join("logs"), MAX_BYTES) {
        Ok(journal) => JOURNAL.get_or_init(|| journal),
        Err(error) => return tracing::warn!("there is no log file: {error}"),
    };
    let lines = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(journal.clone())
        // The network's own crates may write addresses.
        .with_filter(Targets::new().with_targets([
            ("callio", tracing::Level::DEBUG),
            ("nsh_app_callio", tracing::Level::DEBUG),
        ]));
    if tracing_subscriber::registry()
        .with(lines)
        .try_init()
        .is_err()
    {
        return;
    }
    let next = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        tracing::error!("{info}");
        journal.flush();
        next(info);
    }));
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        system = platform::system(),
        cores = thread::available_parallelism().map_or(0, usize::from),
        "started"
    );
}

/// Writes the whole log to one file.
pub(crate) fn export(to: &Path) -> io::Result<()> {
    let missing = || io::Error::new(io::ErrorKind::NotFound, "there is no log");
    JOURNAL.get().ok_or_else(missing)?.export(to)
}

impl Journal {
    fn open(directory: &Path, max: u64) -> io::Result<Self> {
        let mut files = Files::open(directory, max)?;
        let (entries, received) = mpsc::channel();
        thread::Builder::new()
            .name("journal".to_owned())
            .spawn(move || {
                for entry in received {
                    match entry {
                        // A full disk must not stop the app.
                        Entry::Line(line) => drop(files.write(&line)),
                        Entry::Flush(done) => drop(done.send(())),
                    }
                }
            })?;
        Ok(Self {
            directory: directory.to_owned(),
            entries,
        })
    }

    fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.entries.send(Entry::Flush(done)).is_ok() {
            // Without an answer, the last lines are missing, which is no reason to fail.
            let _ = wait.recv_timeout(PATIENCE);
        }
    }

    fn export(&self, to: &Path) -> io::Result<()> {
        self.flush();
        // The system may have cleared the cache, with the directory.
        if let Some(directory) = to.parent() {
            fs::create_dir_all(directory)?;
        }
        let mut out = File::create(to)?;
        for name in [OLD, CURRENT] {
            match File::open(self.directory.join(name)) {
                Ok(mut file) => drop(io::copy(&mut file, &mut out)?),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        out.flush()
    }
}

impl<'a> MakeWriter<'a> for Journal {
    type Writer = Line<'a>;

    fn make_writer(&'a self) -> Line<'a> {
        Line {
            journal: self,
            text: Vec::new(),
        }
    }
}

impl Write for Line<'_> {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.text.extend_from_slice(text);
        Ok(text.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Line<'_> {
    fn drop(&mut self) {
        let text = std::mem::take(&mut self.text);
        // The thread ends only with the app.
        let _ = self.journal.entries.send(Entry::Line(text));
    }
}

impl Files {
    fn open(directory: &Path, max: u64) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let current = OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join(CURRENT))?;
        Ok(Self {
            directory: directory.to_owned(),
            max,
            size: current.metadata()?.len(),
            current,
        })
    }

    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        if self.size >= self.max {
            fs::rename(self.directory.join(CURRENT), self.directory.join(OLD))?;
            *self = Self::open(&self.directory, self.max)?;
        }
        self.current.write_all(line)?;
        self.size += line.len() as u64;
        Ok(())
    }
}

/// Measures the app itself while a call runs.
pub(crate) struct Load {
    since: Instant,
    turned: Instant,
    pause: Duration,
    processor: Option<Duration>,
}

impl Load {
    /// How often to call [`turn`](Self::turn).
    pub(crate) const TURN: Duration = Duration::from_millis(250);
    const PERIOD: Duration = Duration::from_secs(10);

    pub(crate) fn new() -> Self {
        let now = Instant::now();
        Self {
            since: now,
            turned: now,
            pause: Duration::ZERO,
            processor: platform::processor_time(),
        }
    }

    /// Notes how late the interface's thread is, and sometimes writes to the log.
    pub(crate) fn turn(&mut self) {
        let now = Instant::now();
        let late = (now - self.turned).saturating_sub(Self::TURN);
        self.pause = self.pause.max(late);
        self.turned = now;
        let period = now - self.since;
        if period < Self::PERIOD {
            return;
        }
        let next = Self::new();
        let used = next.processor.zip(self.processor);
        let share = used.map(|(now, before)| {
            100.0 * now.saturating_sub(before).as_secs_f32() / period.as_secs_f32()
        });
        tracing::info!(
            // Of one core.
            processor_percent = share.map(f32::round),
            memory_mb = platform::memory().map(|bytes| bytes / (1024 * 1024)),
            interface_late_ms = self.pause.as_millis(),
            "app"
        );
        *self = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("callio-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn keeps_the_last_lines_in_two_files() {
        let directory = directory("journal");
        let journal = Journal::open(&directory, 40).unwrap();
        for number in 0..20 {
            writeln!(journal.make_writer(), "line number {number:02}").unwrap();
        }
        let whole = directory.join("not there yet").join("whole.log");
        journal.export(&whole).unwrap();
        let text = fs::read_to_string(&whole).unwrap();
        // Three lines fill a file. Older ones are gone, and the order is kept.
        assert!(text.ends_with("line number 18\nline number 19\n"), "{text}");
        assert!(text.starts_with("line number 15\n"), "{text}");
        assert_eq!(text.lines().count(), 5);

        // Another start goes on where the last one ended.
        drop(journal);
        let journal = Journal::open(&directory, 4_000).unwrap();
        writeln!(journal.make_writer(), "again").unwrap();
        journal.export(&whole).unwrap();
        let text = fs::read_to_string(&whole).unwrap();
        assert!(text.ends_with("line number 19\nagain\n"), "{text}");
        drop(journal);
        let _ = fs::remove_dir_all(&directory);
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_system_tells_how_much_the_app_uses() {
        assert!(platform::processor_time().is_some());
        assert!(platform::memory().unwrap() > 1024 * 1024);
    }
}

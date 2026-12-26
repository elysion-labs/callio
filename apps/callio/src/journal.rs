//! The log on this device, which the user can hand over to find out what went wrong or
//! runs slowly. Nothing sends it by itself.
//!
//! It holds only what Callio's own crates write: no names, addresses, passwords, tokens,
//! invites or voice. Addresses that errors of the system bring along are taken out.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    net::{IpAddr, SocketAddr},
    panic,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use nsh_core::{
    FpsMode,
    platform::{Lifecycle, Network},
    prelude::*,
};
use tracing_subscriber::{
    Layer, filter::Targets, fmt::MakeWriter, layer::SubscriberExt, util::SubscriberInitExt,
};

use crate::platform::{self, ThreadTime};

/// The file becomes the old one past this size. A call writes about 500 KB an hour.
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const CURRENT: &str = "callio.log";
const OLD: &str = "callio.1.log";
/// How long to wait for the writing thread.
const PATIENCE: Duration = Duration::from_secs(1);

static JOURNAL: OnceLock<Journal> = OnceLock::new();
/// Whether the user lets the app write.
static WRITES: AtomicBool = AtomicBool::new(false);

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

/// Begins to write to the app's data directory, once the user [allows](allow) it. Later
/// calls do nothing.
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
}

/// Writes from now on, or no longer. What was written stays for the user to export.
pub(crate) fn allow(writes: bool) {
    if WRITES.swap(writes, Ordering::Relaxed) || !writes {
        return;
    }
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
            match fs::read(self.directory.join(name)) {
                // Older versions of the app wrote some addresses.
                Ok(text) => {
                    let text = String::from_utf8_lossy(&text);
                    out.write_all(without_addresses(&text).as_bytes())?;
                }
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
        if !WRITES.load(Ordering::Relaxed) {
            return;
        }
        let text = match without_addresses(&String::from_utf8_lossy(&self.text)) {
            Cow::Owned(text) => text.into_bytes(),
            Cow::Borrowed(_) => std::mem::take(&mut self.text),
        };
        // The thread ends only with the app.
        let _ = self.journal.entries.send(Entry::Line(text));
    }
}

/// Replaces every IP address, with its port.
fn without_addresses(line: &str) -> Cow<'_, str> {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.');
    let address = |word: &str| word.parse::<IpAddr>().is_ok() || word.parse::<SocketAddr>().is_ok();
    let mut clean = String::new();
    let mut kept = 0;
    let mut from = 0;
    while let Some(start) = line[from..].find(part).map(|at| from + at) {
        let end = line[start..]
            .find(|c| !part(c))
            .map_or(line.len(), |at| start + at);
        // A colon or a full stop may follow it. `::` alone is part of a path.
        let word = line[start..end].trim_end_matches(['.', ':']);
        if address(word) {
            clean.push_str(&line[kept..start]);
            clean.push_str("<address>");
            kept = start + word.len();
        }
        from = end;
    }
    if kept == 0 {
        return Cow::Borrowed(line);
    }
    clean.push_str(&line[kept..]);
    Cow::Owned(clean)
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

/// Writes what the system does to the app, such as after a change of it.
pub(crate) fn write_state(why: &'static str, lifecycle: Lifecycle, network: Network) {
    if !WRITES.load(Ordering::Relaxed) {
        return;
    }
    tracing::info!(
        why,
        app = lifecycle.name(),
        network = network.kind.name(),
        metered = network.expensive,
        saves_data = network.constrained,
        device = platform::state(),
        "state"
    );
}

/// Measures the app itself while a call runs.
pub(crate) struct Load {
    since: Instant,
    turned: Instant,
    pause: Duration,
    processor: Option<Duration>,
    threads: HashMap<u32, ThreadTime>,
    /// Periods since the frames were counted.
    periods: u32,
    /// When counting them began.
    counting: Option<Instant>,
}

impl Load {
    /// How often to call [`turn`](Self::turn).
    pub(crate) const TURN: Duration = Duration::from_millis(250);
    const PERIOD: Duration = Duration::from_secs(10);
    /// Counting frames makes the app draw at every refresh, so it happens only for a
    /// moment, once in so many periods.
    const COUNT_EVERY: u32 = 6;
    /// The first second of it is not complete.
    const COUNT_FOR: Duration = Duration::from_millis(2_500);

    pub(crate) fn new() -> Self {
        let now = Instant::now();
        Self {
            since: now,
            turned: now,
            pause: Duration::ZERO,
            processor: platform::processor_time(),
            threads: platform::threads(),
            periods: 0,
            counting: None,
        }
    }

    /// Notes how late the interface's thread is, and sometimes writes to the log.
    /// `shows` tells what is on the screen.
    pub(crate) fn turn(&mut self, lifecycle: Lifecycle, shows: impl FnOnce() -> String) {
        let now = Instant::now();
        let late = (now - self.turned).saturating_sub(Self::TURN);
        self.pause = self.pause.max(late);
        self.turned = now;
        self.count_frames(now);
        let period = now - self.since;
        if period < Self::PERIOD {
            return;
        }
        let percent = |time: Duration| 100.0 * time.as_secs_f32() / period.as_secs_f32();
        let processor = platform::processor_time();
        let threads = platform::threads();
        let used = processor.zip(self.processor);
        let share = used.map(|(now, before)| percent(now.saturating_sub(before)));
        tracing::info!(
            // Of one core.
            processor_percent = share.map(f32::round),
            threads = busiest(&self.threads, &threads, percent),
            memory_mb = platform::memory().map(|bytes| bytes / (1024 * 1024)),
            interface_late_ms = self.pause.as_millis(),
            app = lifecycle.name(),
            shows = shows(),
            device = platform::state(),
            "app"
        );
        self.since = now;
        self.pause = Duration::ZERO;
        self.processor = processor;
        self.threads = threads;
        self.periods += 1;
        if self.periods >= Self::COUNT_EVERY && lifecycle == Lifecycle::Active {
            self.periods = 0;
            self.counting = Some(now);
            set_fps_mode(FpsMode::Hidden);
            set_fps_enabled(true);
        }
    }

    fn count_frames(&mut self, now: Instant) {
        if self
            .counting
            .is_none_or(|began| now - began < Self::COUNT_FOR)
        {
            return;
        }
        if let Some(stats) = untracked(perf_stats) {
            tracing::info!(
                shown_a_second = stats.fps.round(),
                screen_hz = stats.refresh_rate.map(f32::round),
                late_percent = (stats.dropped.0 * 100.0).round(),
                "frames"
            );
        }
        self.end_counting();
    }

    fn end_counting(&mut self) {
        if self.counting.take().is_some() {
            set_fps_enabled(false);
        }
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.end_counting();
    }
}

/// The threads that worked the most, by name, in percent of one core.
fn busiest(
    before: &HashMap<u32, ThreadTime>,
    now: &HashMap<u32, ThreadTime>,
    percent: impl Fn(Duration) -> f32,
) -> String {
    const SHOWN: usize = 8;
    let mut names = BTreeMap::<&str, Duration>::new();
    for (id, thread) in now {
        let last = before.get(id).filter(|last| last.name == thread.name);
        let last = last.map_or(Duration::ZERO, |last| last.time);
        *names.entry(&thread.name).or_default() += thread.time.saturating_sub(last);
    }
    let mut names: Vec<_> = names
        .into_iter()
        .map(|(name, t)| (name, percent(t)))
        .collect();
    names.retain(|(_, share)| *share >= 0.1);
    names.sort_by(|a, b| b.1.total_cmp(&a.1));
    let names = names.iter().take(SHOWN);
    let names: Vec<_> = names
        .map(|(name, share)| format!("{name} {share:.1}"))
        .collect();
    names.join(", ")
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
        WRITES.store(true, Ordering::Relaxed);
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
        journal.flush();
        let last = directory.join(CURRENT);
        let old = fs::read_to_string(&last).unwrap() + "from /192.0.2.7 (port 1)\n";
        fs::write(&last, old).unwrap();
        journal.export(&whole).unwrap();
        let text = fs::read_to_string(&whole).unwrap();
        let end = "line number 19\nagain\nfrom /<address> (port 1)\n";
        assert!(text.ends_with(end), "{text}");
        drop(journal);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn addresses_do_not_get_into_the_log() {
        let clean = without_addresses(
            "failed to connect to github.com/198.51.100.4 (port 443) from /192.0.2.7 \
             (port 41234), [2409:8a00::1]:443, fe80::1%wlan0 and 10.0.0.2:7340.",
        );
        assert_eq!(
            clean,
            "failed to connect to github.com/<address> (port 443) from /<address> \
             (port 41234), [<address>]:443, <address>%wlan0 and <address>."
        );
        let harmless = "2026-12-27T03:04:05.123456Z  INFO nsh_app_callio::journal: started \
                        version=\"0.1.2\" capture=2.50/4.00ms*2";
        assert!(matches!(without_addresses(harmless), Cow::Borrowed(_)));
    }

    #[test]
    fn the_busiest_threads_come_first() {
        let thread = |name: &str, ms| ThreadTime {
            name: name.to_owned(),
            time: Duration::from_millis(ms),
        };
        let before = HashMap::from([(1, thread("voice", 100)), (2, thread("net", 5))]);
        let now = HashMap::from([
            (1, thread("voice", 300)),
            (2, thread("net", 5)),
            (3, thread("pool", 500)),
            (4, thread("pool", 500)),
        ]);
        let shown = busiest(&before, &now, |time| time.as_secs_f32() * 10.0);
        assert_eq!(shown, "pool 10.0, voice 2.0");
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_system_tells_how_much_the_app_uses() {
        assert!(platform::processor_time().is_some());
        assert!(platform::memory().unwrap() > 1024 * 1024);
        let named = thread::Builder::new().name("callio-test".to_owned());
        let threads = named.spawn(platform::threads).unwrap().join().unwrap();
        assert!(threads.values().any(|thread| thread.name == "callio-test"));
    }
}

//! Devices without hardware, for tests and for trying the client on one computer.

use std::{
    f32::consts::TAU,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use rtrb::RingBuffer;

use crate::{
    AudioBackend, AudioError, AudioSession, Capture, DeviceInfo, DeviceList, OpenRequest, Output,
    Program, RING, SAMPLE_RATE, Source, Sources, Tap,
};

const TICK: Duration = Duration::from_millis(10);
const TICK_SAMPLES: usize = 480;
/// The longest delay that is caught up. The client keeps 40 ms of playback ahead.
const LATE: Duration = Duration::from_millis(30);
/// What the fake programs play.
const PROGRAM_HZ: f32 = 660.0;
/// Playback kept for inspection: one second of stereo.
const HISTORY: usize = SAMPLE_RATE as usize * 2;

/// Makes a device whose name is its identifier.
#[must_use]
pub fn device(id: &str) -> DeviceInfo {
    DeviceInfo {
        id: id.to_owned(),
        name: id.to_owned(),
    }
}

/// A microphone that hears a tone, and speakers that remember the last second.
pub struct FakeBackend {
    frequency: f32,
    devices: Mutex<DeviceList>,
    opened: Mutex<Vec<OpenRequest>>,
    /// Of the streams opened last.
    played: Mutex<Arc<Mutex<Vec<f32>>>>,
    lost: Mutex<Arc<AtomicBool>>,
    /// Another app uses the microphone.
    taken: AtomicBool,
    /// The programs ended.
    ended: Arc<AtomicBool>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeBackend {
    /// Creates one microphone, `mic`, and one output, `speakers`. A frequency of zero
    /// makes the microphone silent.
    #[must_use]
    pub fn new(frequency: f32) -> Self {
        Self {
            frequency,
            devices: Mutex::new(DeviceList {
                inputs: vec![device("mic")],
                outputs: vec![device("speakers")],
                default_input: Some("mic".to_owned()),
                default_output: Some("speakers".to_owned()),
            }),
            opened: Mutex::default(),
            played: Mutex::default(),
            lost: Mutex::default(),
            taken: AtomicBool::new(false),
            ended: Arc::default(),
        }
    }

    /// Changes which devices exist.
    pub fn set_devices(&self, devices: DeviceList) {
        *lock(&self.devices) = devices;
    }

    /// Stops the current streams the way an unplugged device does.
    pub fn lose_streams(&self) {
        lock(&self.lost).store(true, Ordering::Relaxed);
    }

    /// Makes the microphone refuse to open, or open again.
    pub fn take_microphone(&self, taken: bool) {
        self.taken.store(taken, Ordering::Relaxed);
    }

    /// Ends the programs that can be listened to.
    pub fn end_programs(&self) {
        self.ended.store(true, Ordering::Relaxed);
    }

    /// Everything that was opened, oldest first.
    #[must_use]
    pub fn opened(&self) -> Vec<OpenRequest> {
        lock(&self.opened).clone()
    }

    /// Up to one second of the latest playback, as interleaved stereo. It starts empty
    /// whenever the devices open, and stays when they close.
    #[must_use]
    pub fn played(&self) -> Vec<f32> {
        lock(&lock(&self.played)).clone()
    }
}

/// When the next tick is due. Short delays are caught up, because the system wakes threads
/// late. After a long one the stream goes on from `now`: rushing through the time that
/// passed would play a silence in the middle of a sound.
fn after_tick(last: Instant, now: Instant) -> Instant {
    let next = last + TICK;
    if now.saturating_duration_since(next) > LATE {
        now
    } else {
        next
    }
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl AudioBackend for FakeBackend {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        Ok(lock(&self.devices).clone())
    }

    fn open(&self, request: &OpenRequest) -> AudioSession {
        lock(&self.opened).push(request.clone());
        let lost = Arc::new(AtomicBool::new(false));
        *lock(&self.lost) = Arc::clone(&lost);
        let stop = Arc::new(AtomicBool::new(false));
        let (mut microphone, samples) = RingBuffer::new(RING);
        let (playback, mut speakers) = RingBuffer::new(RING);

        let step = TAU * self.frequency / SAMPLE_RATE as f32;
        let played = Arc::new(Mutex::default());
        *lock(&self.played) = Arc::clone(&played);
        let (stopped, dead) = (Arc::clone(&stop), Arc::clone(&lost));
        thread::spawn(move || {
            let mut phase = 0.0_f32;
            let mut block = [0.0; TICK_SAMPLES * 2];
            let mut next = Instant::now();
            while !stopped.load(Ordering::Relaxed) && !dead.load(Ordering::Relaxed) {
                for _ in 0..TICK_SAMPLES {
                    let _ = microphone.push(0.4 * phase.sin());
                    phase = (phase + step) % TAU;
                }
                block.fill(0.0);
                let _ = speakers.pop_partial_slice(&mut block);
                let mut played = lock(&played);
                played.extend_from_slice(&block);
                let extra = played.len().saturating_sub(HISTORY);
                played.drain(..extra);
                drop(played);
                next = after_tick(next, Instant::now());
                thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        });

        let route = &request.route;
        AudioSession {
            capture: route.input.is_some().then(|| {
                if self.taken.load(Ordering::Relaxed) {
                    return Err(AudioError("another app uses it".to_owned()));
                }
                Ok(Capture {
                    samples,
                    channels: 1,
                    system_aec: false,
                    buffer: TICK_SAMPLES as u32,
                })
            }),
            playback: route.output.is_some().then_some(Ok(playback)),
            playback_buffer: TICK_SAMPLES as u32,
            lost,
            _streams: vec![Box::new(StopOnDrop(stop))],
        }
    }

    fn can_listen(&self) -> bool {
        true
    }

    fn sources(&self) -> Result<Sources, AudioError> {
        if self.ended.load(Ordering::Relaxed) {
            return Ok(Sources::default());
        }
        let programs = [(1, "player", true), (2, "browser", false)];
        let programs = programs.map(|(id, name, sounds)| Program {
            id,
            name: name.to_owned(),
            icon: None,
            sounds,
        });
        let outputs = [("cable", true), ("speakers", false)];
        let outputs = outputs.map(|(id, sounds)| Output {
            device: device(id),
            sounds,
        });
        Ok(Sources {
            programs: programs.into(),
            outputs: outputs.into(),
        })
    }

    fn listen(&self, source: Source) -> Result<Tap, AudioError> {
        // Like the list says.
        let loudness = if source == Source::Program(2) {
            0.0
        } else {
            0.3
        };
        let ended = Arc::clone(&self.ended);
        if ended.load(Ordering::Relaxed) {
            return Err(AudioError("the program is gone".to_owned()));
        }
        let (mut program, samples) = RingBuffer::new(RING);
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, lost) = (Arc::clone(&stop), Arc::clone(&ended));
        thread::spawn(move || {
            let step = TAU * PROGRAM_HZ / SAMPLE_RATE as f32;
            let mut phase = 0.0_f32;
            let mut next = Instant::now();
            while !stopped.load(Ordering::Relaxed) && !ended.load(Ordering::Relaxed) {
                if program.slots() >= TICK_SAMPLES * 2 {
                    for _ in 0..TICK_SAMPLES {
                        let _ = program.push(loudness * phase.sin());
                        let _ = program.push(loudness * phase.sin());
                        phase = (phase + step) % TAU;
                    }
                }
                next += TICK;
                thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        });
        Ok(Tap {
            samples,
            lost,
            _stream: Box::new(StopOnDrop(stop)),
        })
    }
}

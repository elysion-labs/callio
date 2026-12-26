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
    AudioBackend, AudioError, AudioSession, Capture, DeviceInfo, DeviceList, OpenRequest, RING,
    SAMPLE_RATE,
};

const TICK: Duration = Duration::from_millis(10);
const TICK_SAMPLES: usize = 480;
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
    played: Arc<Mutex<Vec<f32>>>,
    lost: Mutex<Arc<AtomicBool>>,
    /// Another app uses the microphone.
    taken: AtomicBool,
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
            played: Arc::default(),
            lost: Mutex::default(),
            taken: AtomicBool::new(false),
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

    /// Everything that was opened, oldest first.
    #[must_use]
    pub fn opened(&self) -> Vec<OpenRequest> {
        lock(&self.opened).clone()
    }

    /// Up to one second of the latest playback, as interleaved stereo.
    #[must_use]
    pub fn played(&self) -> Vec<f32> {
        lock(&self.played).clone()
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
        let played = Arc::clone(&self.played);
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
                next += TICK;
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
                })
            }),
            playback: route.output.is_some().then_some(Ok(playback)),
            lost,
            _streams: vec![Box::new(StopOnDrop(stop))],
        }
    }
}

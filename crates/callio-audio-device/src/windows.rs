//! WASAPI shared-mode streams.

use std::{
    any::Any,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use ::windows::{
    Win32::{
        Media::Audio::AUDIO_EFFECT_STATE_ON,
        Media::KernelStreaming::AUDIO_EFFECT_TYPE_ACOUSTIC_ECHO_CANCELLATION,
        System::Threading::AvSetMmThreadCharacteristicsW,
    },
    core::w,
};
use rtrb::{Consumer, Producer, RingBuffer};
use wasapi::{
    AudioClient, AudioClientProperties, Device, DeviceEnumerator, Direction, Role, SampleType,
    SessionState, StreamCategory, StreamMode, WasapiError, WaveFormat, initialize_mta,
};

use crate::{
    AudioBackend, AudioError, AudioSession, Capture, DeviceInfo, DeviceList, OpenRequest, Output,
    RING, SAMPLE_RATE, Source, Sources, Tap,
    programs::{Process, Programs},
};

/// A stream without an event for this long is dead.
const EVENT_TIMEOUT_MS: u32 = 1_000;
/// An output without any sound sends no event. After this long it counts as silent.
const QUIET_MS: u32 = 50;
/// Device buffer of 20 ms, in units of 100 ns.
const BUFFER_100NS: i64 = 200_000;
const SAMPLE_BYTES: usize = size_of::<f32>();

impl From<WasapiError> for AudioError {
    fn from(error: WasapiError) -> Self {
        Self(error.to_string())
    }
}

/// The outputs where this app plays now, by identifier.
static OURS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn ours() -> MutexGuard<'static, Vec<String>> {
    OURS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells that this app plays on an output, while it lives.
struct Occupied(String);

impl Occupied {
    fn new(id: &str) -> Self {
        ours().push(id.to_owned());
        Self(id.to_owned())
    }
}

impl Drop for Occupied {
    fn drop(&mut self) {
        let mut ours = ours();
        if let Some(index) = ours.iter().position(|id| *id == self.0) {
            ours.swap_remove(index);
        }
    }
}

/// The Windows audio system.
#[derive(Debug, Default)]
pub struct WasapiBackend;

impl AudioBackend for WasapiBackend {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        let enumerator = enumerator()?;
        let list = |direction| -> Result<Vec<DeviceInfo>, AudioError> {
            let devices = enumerator.get_device_collection(direction)?;
            // A device can vanish while it is read; the others are still good.
            Ok((&devices)
                .into_iter()
                .flatten()
                .filter_map(|device| {
                    let id = device.get_id().ok()?;
                    let name = device.get_friendlyname().ok()?;
                    Some(DeviceInfo { id, name })
                })
                .collect())
        };
        let default = |direction| {
            enumerator
                .get_default_device_for_role(direction, Role::Communications)
                .and_then(|device| device.get_id())
                .ok()
        };
        Ok(DeviceList {
            inputs: list(Direction::Capture)?,
            outputs: list(Direction::Render)?,
            default_input: default(Direction::Capture),
            default_output: default(Direction::Render),
        })
    }

    fn open(&self, request: &OpenRequest) -> AudioSession {
        let lost = Arc::new(AtomicBool::new(false));
        let mut streams: Vec<Box<dyn Any + Send>> = Vec::new();
        let mut playback_buffer = 0;
        let playback = request.route.output.clone().map(|id| {
            let (producer, consumer) = RingBuffer::new(RING);
            let thread = StreamThread::start("callio-playback", &lost, move |run, ready| {
                play(&id, consumer, run, ready)
            });
            let (thread, buffer) = thread?;
            playback_buffer = buffer;
            streams.push(Box::new(thread));
            Ok(producer)
        });
        let capture = request.route.input.clone().map(|id| {
            let (producer, samples) = RingBuffer::new(RING);
            let request = request.clone();
            let thread = StreamThread::start("callio-capture", &lost, move |run, ready| {
                record(&id, &request, producer, run, ready)
            });
            let (thread, (channels, system_aec, buffer)) = thread?;
            streams.push(Box::new(thread));
            Ok(Capture {
                samples,
                channels,
                system_aec,
                buffer,
            })
        });
        AudioSession {
            capture,
            playback,
            playback_buffer,
            lost,
            _streams: streams,
        }
    }

    fn can_listen(&self) -> bool {
        // Whether the system has it shows only when it is tried.
        self.listen(Source::Everything).is_ok()
    }

    fn sources(&self) -> Result<Sources, AudioError> {
        let mut found = Programs::running()?;
        let mut outputs = Vec::new();
        let devices = enumerator()?.get_device_collection(Direction::Render)?;
        // A device can vanish while it is read; the others are still good.
        for device in (&devices).into_iter().flatten() {
            let (Ok(id), Ok(name)) = (device.get_id(), device.get_friendlyname()) else {
                continue;
            };
            let sessions = device
                .get_iaudiosessionmanager()
                .and_then(|manager| manager.get_audiosessionenumerator());
            let mut sounds = false;
            for session in sessions.iter().flatten().flatten() {
                if let (Ok(process), Ok(state)) = (session.get_process_id(), session.get_state())
                    && state != SessionState::Expired
                    && let Some(program) = found.program_of(process)
                {
                    let active = state == SessionState::Active;
                    sounds |= active;
                    found.add(program, active);
                }
            }
            outputs.push(Output {
                sounds,
                device: DeviceInfo { id, name },
            });
        }
        outputs.sort_by_key(|output| !output.sounds);
        Ok(Sources {
            programs: found.list(),
            outputs,
        })
    }

    fn listen(&self, source: Source) -> Result<Tap, AudioError> {
        let lost = Arc::new(AtomicBool::new(false));
        let (producer, samples) = RingBuffer::new(RING);
        let thread = StreamThread::start("callio-tap", &lost, move |run, ready| {
            tap(&source, producer, run, ready)
        });
        let (thread, ()) = thread?;
        Ok(Tap {
            samples,
            lost,
            _stream: Box::new(thread),
        })
    }
}

/// Whether a stream should go on.
struct Run(Arc<AtomicBool>);

impl Run {
    fn goes_on(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }
}

/// Reports to the opening thread, once, that the stream runs.
struct Ready<T>(mpsc::SyncSender<Result<T, AudioError>>);

impl<T> Ready<T> {
    fn send(&self, value: T) {
        let _ = self.0.send(Ok(value));
    }
}

struct StreamThread {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl StreamThread {
    /// Runs `stream` on its own thread and waits until it is ready or fails.
    fn start<T: Send + 'static>(
        name: &str,
        lost: &Arc<AtomicBool>,
        stream: impl FnOnce(&Run, &Ready<T>) -> Result<(), AudioError> + Send + 'static,
    ) -> Result<(Self, T), AudioError> {
        let stop = Arc::new(AtomicBool::new(false));
        let run = Run(Arc::clone(&stop));
        let lost = Arc::clone(lost);
        let (sender, receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                raise_priority();
                let ready = Ready(sender);
                if let Err(error) = stream(&run, &ready) {
                    // Before the stream is ready this is the answer to `open`. Afterwards
                    // nobody receives it, and the lost flag tells.
                    if ready.0.send(Err(error)).is_err() {
                        lost.store(true, Ordering::Relaxed);
                    }
                }
            })
            .map_err(|error| AudioError(error.to_string()))?;
        let ready = receiver
            .recv()
            .unwrap_or_else(|_| Err(AudioError("the audio thread stopped".to_owned())))?;
        let thread = Self {
            stop,
            thread: Some(thread),
        };
        Ok((thread, ready))
    }
}

impl Drop for StreamThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Protects the audio thread from other load. Without it audio still works.
fn raise_priority() {
    let mut task = 0;
    // SAFETY: both arguments are valid for the call. Windows reverts the priority when
    // the thread ends.
    let _ = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &raw mut task) };
}

fn enumerator() -> Result<DeviceEnumerator, AudioError> {
    // COM stays initialized for the thread's life. A thread that already is in another
    // apartment reports an error that does not matter here.
    let _ = initialize_mta();
    Ok(DeviceEnumerator::new()?)
}

fn find(enumerator: &DeviceEnumerator, id: &str) -> Result<Device, AudioError> {
    Ok(enumerator.get_device(id)?)
}

fn format(channels: usize) -> WaveFormat {
    WaveFormat::new(
        32,
        32,
        SampleType::Float,
        SAMPLE_RATE as usize,
        channels,
        None,
    )
}

fn initialize(
    client: &mut AudioClient,
    channels: usize,
    direction: Direction,
) -> Result<(), AudioError> {
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: BUFFER_100NS,
    };
    Ok(client.initialize_client(&format(channels), direction, mode, None)?)
}

fn play(
    id: &str,
    mut samples: Consumer<f32>,
    run: &Run,
    ready: &Ready<u32>,
) -> Result<(), AudioError> {
    const FRAME_BYTES: usize = 2 * SAMPLE_BYTES;
    let mut client = find(&enumerator()?, id)?.get_iaudioclient()?;
    // Windows turns every other app down while a `Communications` stream plays.
    client.set_properties(AudioClientProperties::new().set_category(StreamCategory::GameChat))?;
    initialize(&mut client, 2, Direction::Render)?;
    let event = client.set_get_eventhandle()?;
    let render = client.get_audiorenderclient()?;
    let buffer = client.get_buffer_size()?;
    let mut bytes = vec![0; buffer as usize * FRAME_BYTES];
    // Before anyone can hear it, or a tap of this output would catch it.
    let _occupied = Occupied::new(id);
    client.start_stream()?;
    ready.send(buffer);
    while run.goes_on() {
        let frames = client.get_available_space_in_frames()? as usize;
        let block = &mut bytes[..frames * FRAME_BYTES];
        for frame in block.as_chunks_mut::<FRAME_BYTES>().0 {
            // Whole frames only, so that the channels never swap after an underrun.
            let whole = samples.slots() >= 2;
            for sample in frame.as_chunks_mut::<SAMPLE_BYTES>().0 {
                let value = if whole {
                    samples.pop().unwrap_or(0.0)
                } else {
                    0.0
                };
                *sample = value.to_le_bytes();
            }
        }
        render.write_to_device(block, None)?;
        event.wait_for_event(EVENT_TIMEOUT_MS)?;
    }
    client.stop_stream()?;
    Ok(())
}

fn record(
    id: &str,
    request: &OpenRequest,
    mut samples: Producer<f32>,
    run: &Run,
    ready: &Ready<(usize, bool, u32)>,
) -> Result<(), AudioError> {
    let mut client = find(&enumerator()?, id)?.get_iaudioclient()?;
    if request.system_aec {
        // Drivers apply their echo cancellation only to communication streams.
        client.set_properties(
            AudioClientProperties::new().set_category(StreamCategory::Communications),
        )?;
    }
    let has_stereo = client.get_mixformat()?.get_nchannels() >= 2;
    let channels = if request.stereo && has_stereo { 2 } else { 1 };
    initialize(&mut client, channels, Direction::Capture)?;
    let system_aec = request.system_aec && enable_aec(&client, request.route.output.clone());

    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    let buffer = client.get_buffer_size()?;
    let mut bytes = vec![0; buffer as usize * channels * SAMPLE_BYTES];
    client.start_stream()?;
    ready.send((channels, system_aec, buffer));
    while run.goes_on() {
        event.wait_for_event(EVENT_TIMEOUT_MS)?;
        while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
            let (frames, _) = capture.read_from_device(&mut bytes)?;
            let count = frames as usize * channels;
            // A full ring means that the reader stalled. Dropping whole packets keeps
            // the channels in order.
            if samples.slots() >= count {
                let block = &bytes[..count * SAMPLE_BYTES];
                for sample in block.as_chunks::<SAMPLE_BYTES>().0 {
                    let _ = samples.push(f32::from_le_bytes(*sample));
                }
            }
        }
    }
    client.stop_stream()?;
    Ok(())
}

/// Records what other programs play, until the program ends or the output is gone.
fn tap(
    source: &Source,
    mut samples: Producer<f32>,
    run: &Run,
    ready: &Ready<()>,
) -> Result<(), AudioError> {
    let _ = initialize_mta();
    match source {
        Source::Program(id) => {
            let (process, id) = Process::open(*id)?;
            let client = AudioClient::new_application_loopback_client(id, true)?;
            take(client, false, &mut samples, ready, || {
                if process.has_ended() {
                    return Err(AudioError("the program ended".to_owned()));
                }
                Ok(run.goes_on())
            })
        }
        Source::Everything => take(all_but_ours()?, false, &mut samples, ready, || {
            Ok(run.goes_on())
        }),
        Source::Output(id) => {
            let device = find(&enumerator()?, id)?;
            while run.goes_on() {
                let shared = ours().contains(id);
                let client = if shared {
                    all_but_ours()?
                } else {
                    device.get_iaudioclient()?
                };
                take(client, !shared, &mut samples, ready, || {
                    Ok(run.goes_on() && ours().contains(id) == shared)
                })?;
            }
            Ok(())
        }
    }
}

/// Everything that this computer plays without this app, or the others would hear
/// themselves. The system also leaves out other apps' calls.
fn all_but_ours() -> Result<AudioClient, AudioError> {
    let us = std::process::id();
    Ok(AudioClient::new_application_loopback_client(us, false)?)
}

/// Takes what a client records while `goes_on`. A client that `pauses` sends nothing while nothing plays.
fn take(
    mut client: AudioClient,
    pauses: bool,
    samples: &mut Producer<f32>,
    ready: &Ready<()>,
    goes_on: impl Fn() -> Result<bool, AudioError>,
) -> Result<(), AudioError> {
    const CHANNELS: usize = 2;
    const QUIET: usize = SAMPLE_RATE as usize / 1_000 * QUIET_MS as usize * CHANNELS;
    initialize(&mut client, CHANNELS, Direction::Capture)?;
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    let mut bytes = Vec::new();
    client.start_stream()?;
    ready.send(());
    while goes_on()? {
        if !pauses {
            event.wait_for_event(EVENT_TIMEOUT_MS)?;
        } else if event.wait_for_event(QUIET_MS).is_err() && samples.slots() >= QUIET {
            for _ in 0..QUIET {
                let _ = samples.push(0.0);
            }
        }
        while let Some(frames) = capture.get_next_packet_size()?.filter(|frames| *frames > 0) {
            // Some of these streams do not tell the size of their buffer before.
            let needed = frames as usize * CHANNELS * SAMPLE_BYTES;
            if bytes.len() < needed {
                bytes.resize(needed, 0);
            }
            let (frames, info) = capture.read_from_device(&mut bytes)?;
            let count = frames as usize * CHANNELS;
            if samples.slots() >= count {
                let block = &bytes[..count * SAMPLE_BYTES];
                for sample in block.as_chunks::<SAMPLE_BYTES>().0 {
                    let sample = f32::from_le_bytes(*sample);
                    let _ = samples.push(if info.flags.silent { 0.0 } else { sample });
                }
            }
        }
    }
    client.stop_stream()?;
    Ok(())
}

/// Turns the driver's echo cancellation on and reports whether it really runs. Before
/// Windows 11 the system cannot tell, which counts as not running.
fn enable_aec(client: &AudioClient, output: Option<String>) -> bool {
    if client.is_aec_supported().unwrap_or(false)
        && let Ok(control) = client.get_aec_control()
    {
        // Without this the driver uses the default output as its reference.
        let _ = control.set_echo_cancellation_render_endpoint(output);
    }
    let effects = client
        .get_audio_effects_manager()
        .and_then(|manager| manager.get_audio_effects());
    effects.ok().flatten().is_some_and(|effects| {
        effects.iter().any(|effect| {
            effect.id == AUDIO_EFFECT_TYPE_ACOUSTIC_ECHO_CANCELLATION
                && effect.state == AUDIO_EFFECT_STATE_ON
        })
    })
}

//! `AudioRecord` and `AudioTrack` streams set up as a phone call, or as media with the
//! phone's own microphone.
//!
//! The Java API is used instead of `AAudio` because it reports whether the echo
//! canceller runs, and because it can request voice processing on Android 8, where
//! `AAudio` cannot.

use std::{
    any::Any,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JFloatArray, JObject, JObjectArray, JString, JValue},
};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{
    AudioBackend, AudioError, AudioSession, Capture, DeviceInfo, DeviceList, OpenRequest, RING,
    Route, SAMPLE_RATE, Source, Tap,
};

/// The microphone of the output: Android routes both ends of a call together.
const CALL_MICROPHONE: &str = "call";
/// The microphone of the phone, whatever plays the sound. Without a call, Bluetooth
/// headphones keep the quality they have for music.
const PHONE_MICROPHONE: &str = "phone";

const SAMPLE_RATE_HZ: i32 = SAMPLE_RATE as i32;
const ENCODING_PCM_FLOAT: i32 = 4;
const CHANNEL_IN_MONO: i32 = 16;
const CHANNEL_IN_STEREO: i32 = 12;
const CHANNEL_OUT_STEREO: i32 = 12;
const SOURCE_VOICE_COMMUNICATION: i32 = 7;
const SOURCE_VOICE_RECOGNITION: i32 = 6;
const USAGE_VOICE_COMMUNICATION: i32 = 2;
const CONTENT_TYPE_SPEECH: i32 = 1;
const USAGE_UNKNOWN: i32 = 0;
const USAGE_MEDIA: i32 = 1;
const USAGE_GAME: i32 = 14;
const CONTENT_TYPE_MUSIC: i32 = 2;
const PERFORMANCE_MODE_LOW_LATENCY: i32 = 1;
const MODE_NORMAL: i32 = 0;
const MODE_IN_COMMUNICATION: i32 = 3;
const PRIORITY_URGENT_AUDIO: i32 = -19;
/// `setCommunicationDevice` exists from Android 12.
const API_COMMUNICATION_DEVICE: i32 = 31;

const TYPE_EARPIECE: i32 = 1;
const TYPE_SPEAKER: i32 = 2;
const TYPE_BLUETOOTH_CALL: i32 = 7;
const TYPE_BLUETOOTH_MEDIA: i32 = 8;
const TYPE_BUILT_IN_MICROPHONE: i32 = 15;
const GET_DEVICES_INPUTS: i32 = 1;
const GET_DEVICES_OUTPUTS: i32 = 2;

/// Apps can take what others play from Android 10.
const API_PLAYBACK_CAPTURE: i32 = 29;

/// 10 ms per channel.
const BLOCK: usize = 480;

type JniResult<T> = jni::errors::Result<T>;

/// The user's permission to take what other apps play.
static PROJECTION: Mutex<Option<GlobalRef>> = Mutex::new(None);
/// Counts the permissions, so that a [`Tap`] notices that its own is gone.
static PROJECTIONS: AtomicU32 = AtomicU32::new(0);

/// Sets the `MediaProjection` that [`AndroidBackend`] listens to other apps with. What
/// listened with the one before is lost.
///
/// # Errors
///
/// Fails when Java is out of references.
pub fn set_projection(env: &mut JNIEnv<'_>, projection: Option<&JObject<'_>>) -> JniResult<()> {
    let projection = projection.map(|p| env.new_global_ref(p)).transpose()?;
    *PROJECTION.lock().unwrap_or_else(PoisonError::into_inner) = projection;
    PROJECTIONS.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// The Android audio system. It needs `ndk-context` to be initialized, and the
/// `RECORD_AUDIO` and `MODIFY_AUDIO_SETTINGS` permissions.
#[derive(Debug, Default)]
pub struct AndroidBackend;

struct Output {
    kind: i32,
    info: DeviceInfo,
}

impl AudioBackend for AndroidBackend {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        with_env(|env| {
            let outputs: Vec<_> = list_outputs(env)?.into_iter().map(|(o, _)| o).collect();
            let default_output = outputs
                .iter()
                .max_by_key(|output| preference(output.kind))
                .map(|output| output.info.id.clone());
            Ok(DeviceList {
                inputs: [
                    (CALL_MICROPHONE, "跟随扬声器或耳机"),
                    (PHONE_MICROPHONE, "手机麦克风"),
                ]
                .map(|(id, name)| DeviceInfo {
                    id: id.to_owned(),
                    name: name.to_owned(),
                })
                .into(),
                outputs: outputs.into_iter().map(|output| output.info).collect(),
                default_input: Some(CALL_MICROPHONE.to_owned()),
                default_output,
            })
        })
    }

    fn open(&self, request: &OpenRequest) -> AudioSession {
        let lost = Arc::new(AtomicBool::new(false));
        let mut streams: Vec<Box<dyn Any + Send>> = Vec::new();
        // The route must exist before the streams, and end after them. `Vec` drops its
        // elements in order, so the route goes last.
        let media = plays_as_media(&request.route);
        // Trying the microphone alone must not end the route of what plays.
        let calls = !media && request.route.output.is_some();
        let route = calls.then(|| CallRoute::start(request.route.output.as_deref()));
        let mut playback_buffer = 0;
        let playback = request.route.output.clone().map(|output| {
            let (producer, consumer) = RingBuffer::new(RING);
            let (thread, buffer) =
                StreamThread::start("callio-playback", &lost, move |env, run, ready| {
                    play(env, media.then_some(output.as_str()), consumer, run, ready)
                })?;
            playback_buffer = buffer;
            streams.push(Box::new(thread));
            Ok(producer)
        });
        // The phone cancels only the echo of a call.
        let system_aec = request.system_aec && !media;
        let capture = request.route.input.as_ref().map(|_| {
            let (producer, samples) = RingBuffer::new(RING);
            let (thread, (system_aec, buffer)) =
                StreamThread::start("callio-capture", &lost, move |env, run, ready| {
                    record(env, system_aec, media, producer, run, ready)
                })?;
            streams.push(Box::new(thread));
            Ok(Capture {
                samples,
                channels: 1,
                system_aec,
                buffer,
            })
        });
        streams.push(Box::new(route));
        AudioSession {
            capture,
            playback,
            playback_buffer,
            lost,
            _streams: streams,
        }
    }

    fn output_kind(&self, route: &Route) -> Option<&'static str> {
        let kind = kind_of(route.output.as_deref()?)?;
        Some(match (kind, plays_as_media(route)) {
            (TYPE_EARPIECE, _) => "earpiece",
            (TYPE_SPEAKER, false) => "speaker, call",
            (TYPE_SPEAKER, true) => "speaker, media",
            (3 | 4, _) => "wired",
            (TYPE_BLUETOOTH_CALL | 26 | 27, false) => "bluetooth, call",
            (TYPE_BLUETOOTH_CALL | 26 | 27, true) => "bluetooth, media",
            (11 | 22, _) => "usb",
            (23, _) => "hearing aid",
            _ => return None,
        })
    }

    fn can_listen(&self) -> bool {
        with_env(|env| Ok(api_level(env)? >= API_PLAYBACK_CAPTURE)).unwrap_or(false)
    }

    /// Everything is all there is, and only while [`set_projection`] allows it.
    fn listen(&self, source: Source) -> Result<Tap, AudioError> {
        if source != Source::Everything {
            return Err(AudioError("a phone has only one source".to_owned()));
        }
        // Counted first: a change right after shows as one.
        let count = PROJECTIONS.load(Ordering::Relaxed);
        let projection = PROJECTION
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| AudioError("the user did not allow it".to_owned()))?;
        let lost = Arc::new(AtomicBool::new(false));
        let (producer, samples) = RingBuffer::new(RING);
        let (thread, ()) = StreamThread::start("callio-listen", &lost, move |env, run, ready| {
            record_others(env, &projection, count, producer, run, ready)
        })?;
        Ok(Tap {
            samples,
            lost,
            _stream: Box::new(thread),
        })
    }
}

/// Whether to play like music instead of like a call. The earpiece exists only in calls.
fn plays_as_media(route: &Route) -> bool {
    let earpiece = |output: &String| kind_of(output) == Some(TYPE_EARPIECE);
    let calls = route
        .input
        .as_deref()
        .is_some_and(|input| input != PHONE_MICROPHONE);
    !calls && !route.output.as_ref().is_some_and(earpiece)
}

/// The type in an output's identifier.
fn kind_of(id: &str) -> Option<i32> {
    id.split_once(':')?.0.parse().ok()
}

/// Headsets first, then the speaker, because a group call is usually hands-free.
fn preference(kind: i32) -> u8 {
    match kind {
        TYPE_EARPIECE => 0,
        TYPE_SPEAKER => 1,
        _ => 2,
    }
}

fn type_name(kind: i32) -> Option<&'static str> {
    Some(match kind {
        TYPE_EARPIECE => "听筒",
        TYPE_SPEAKER => "扬声器",
        3 | 4 => "有线耳机",
        7 | 26 | 27 => "蓝牙",
        11 | 22 => "USB 耳机",
        23 => "助听器",
        _ => return None,
    })
}

fn java_vm() -> JniResult<JavaVM> {
    // SAFETY: the application set the pointer to its process's Java VM, which lives as
    // long as the process.
    unsafe { JavaVM::from_raw(ndk_context::android_context().vm().cast()) }
}

/// Runs Java calls on this thread and turns a pending exception into an error.
fn with_env<T>(work: impl FnOnce(&mut JNIEnv<'_>) -> JniResult<T>) -> Result<T, AudioError> {
    let vm = java_vm().map_err(|error| AudioError(error.to_string()))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|error| AudioError(error.to_string()))?;
    keep_name();
    let result = env.with_local_frame(64, work);
    result.map_err(|error| describe(&mut env, &error))
}

/// Java gives a thread that it gets to know a name of its own. The log tells by the names
/// which thread works how much.
fn keep_name() {
    if let Some(name) = thread::current().name() {
        // Without its name it works as well.
        let _ = std::fs::write("/proc/thread-self/comm", name);
    }
}

fn describe(env: &mut JNIEnv<'_>, error: &jni::errors::Error) -> AudioError {
    let Ok(exception) = env.exception_occurred() else {
        return AudioError(error.to_string());
    };
    let _ = env.exception_clear();
    if exception.is_null() {
        return AudioError(error.to_string());
    }
    let text = env
        .call_method(&exception, "toString", "()Ljava/lang/String;", &[])
        .and_then(|value| value.l())
        .and_then(|text| string(env, text));
    let _ = env.exception_clear();
    AudioError(text.unwrap_or_else(|_| error.to_string()))
}

fn string(env: &mut JNIEnv<'_>, object: JObject<'_>) -> JniResult<String> {
    if object.is_null() {
        return Ok(String::new());
    }
    let text = JString::from(object);
    let text = env.get_string(&text)?;
    Ok(text.into())
}

fn audio_manager<'a>(env: &mut JNIEnv<'a>) -> JniResult<JObject<'a>> {
    // SAFETY: the application keeps a global reference to its context for the life of
    // the process. `JObject` does not delete references when it is dropped.
    let context = unsafe { JObject::from_raw(ndk_context::android_context().context().cast()) };
    let service = env.new_string("audio")?;
    env.call_method(
        &context,
        "getSystemService",
        "(Ljava/lang/String;)Ljava/lang/Object;",
        &[JValue::Object(&service)],
    )?
    .l()
}

fn api_level(env: &mut JNIEnv<'_>) -> JniResult<i32> {
    env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
        .i()
}

/// The outputs a call can use, each with its `AudioDeviceInfo`.
fn list_outputs<'a>(env: &mut JNIEnv<'a>) -> JniResult<Vec<(Output, JObject<'a>)>> {
    let manager = audio_manager(env)?;
    let devices: Vec<JObject<'a>> = if api_level(env)? >= API_COMMUNICATION_DEVICE {
        let list = env
            .call_method(
                &manager,
                "getAvailableCommunicationDevices",
                "()Ljava/util/List;",
                &[],
            )?
            .l()?;
        let list = env
            .call_method(&list, "toArray", "()[Ljava/lang/Object;", &[])?
            .l()?;
        elements(env, list)?
    } else {
        all_devices(env, &manager, GET_DEVICES_OUTPUTS)?
    };
    let mut outputs: Vec<(Output, JObject<'a>)> = Vec::new();
    for device in devices {
        let kind = env.call_method(&device, "getType", "()I", &[])?.i()?;
        let Some(name) = type_name(kind) else {
            continue;
        };
        let name = if matches!(kind, TYPE_EARPIECE | TYPE_SPEAKER) {
            name.to_owned()
        } else {
            format!("{name}（{}）", product_name(env, &device)?)
        };
        // Android's own identifiers change each time a device connects.
        let id = format!("{kind}:{name}");
        if outputs.iter().all(|(output, _)| output.info.id != id) {
            let info = DeviceInfo { id, name };
            outputs.push((Output { kind, info }, device));
        }
    }
    Ok(outputs)
}

fn all_devices<'a>(
    env: &mut JNIEnv<'a>,
    manager: &JObject<'_>,
    direction: i32,
) -> JniResult<Vec<JObject<'a>>> {
    let list = env
        .call_method(
            manager,
            "getDevices",
            "(I)[Landroid/media/AudioDeviceInfo;",
            &[JValue::Int(direction)],
        )?
        .l()?;
    elements(env, list)
}

fn product_name(env: &mut JNIEnv<'_>, device: &JObject<'_>) -> JniResult<String> {
    let name = env
        .call_method(device, "getProductName", "()Ljava/lang/CharSequence;", &[])?
        .l()?;
    let name = env
        .call_method(&name, "toString", "()Ljava/lang/String;", &[])?
        .l()?;
    string(env, name)
}

/// Asks for a device. Without it, the system's own choice still carries sound.
fn prefer(
    env: &mut JNIEnv<'_>,
    stream: &JObject<'_>,
    direction: i32,
    kind: i32,
    name: Option<&str>,
) -> JniResult<()> {
    let manager = audio_manager(env)?;
    let mut found = None;
    for device in all_devices(env, &manager, direction)? {
        if env.call_method(&device, "getType", "()I", &[])?.i()? != kind {
            continue;
        }
        // Two headphones may be connected. The identifier ends with the name.
        let named = match name {
            Some(name) => name.ends_with(&format!("（{}）", product_name(env, &device)?)),
            None => true,
        };
        if named || found.is_none() {
            found = Some(device);
        }
        if named {
            break;
        }
    }
    if let Some(device) = found {
        env.call_method(
            stream,
            "setPreferredDevice",
            "(Landroid/media/AudioDeviceInfo;)Z",
            &[JValue::Object(&device)],
        )?;
    }
    Ok(())
}

fn elements<'a>(env: &mut JNIEnv<'a>, array: JObject<'a>) -> JniResult<Vec<JObject<'a>>> {
    let array = JObjectArray::from(array);
    (0..env.get_array_length(&array)?)
        .map(|index| env.get_object_array_element(&array, index))
        .collect()
}

/// The phone's audio mode and output while a call runs.
struct CallRoute;

impl CallRoute {
    fn start(output: Option<&str>) -> Self {
        // A failure leaves the system's own choice, which still carries sound.
        let _ = with_env(|env| {
            let manager = audio_manager(env)?;
            set_mode(env, &manager, MODE_IN_COMMUNICATION)?;
            let chosen = list_outputs(env)?
                .into_iter()
                .find(|(candidate, _)| Some(candidate.info.id.as_str()) == output);
            let Some((output, device)) = chosen else {
                return Ok(());
            };
            if api_level(env)? >= API_COMMUNICATION_DEVICE {
                env.call_method(
                    &manager,
                    "setCommunicationDevice",
                    "(Landroid/media/AudioDeviceInfo;)Z",
                    &[JValue::Object(&device)],
                )?;
                return Ok(());
            }
            let bluetooth = output.kind == TYPE_BLUETOOTH_CALL;
            if bluetooth {
                env.call_method(&manager, "startBluetoothSco", "()V", &[])?;
            }
            set_flag(env, &manager, "setBluetoothScoOn", bluetooth)?;
            set_flag(
                env,
                &manager,
                "setSpeakerphoneOn",
                output.kind == TYPE_SPEAKER,
            )
        });
        Self
    }
}

impl Drop for CallRoute {
    fn drop(&mut self) {
        let _ = with_env(|env| {
            let manager = audio_manager(env)?;
            if api_level(env)? >= API_COMMUNICATION_DEVICE {
                env.call_method(&manager, "clearCommunicationDevice", "()V", &[])?;
            } else {
                env.call_method(&manager, "stopBluetoothSco", "()V", &[])?;
                set_flag(env, &manager, "setBluetoothScoOn", false)?;
                set_flag(env, &manager, "setSpeakerphoneOn", false)?;
            }
            set_mode(env, &manager, MODE_NORMAL)
        });
    }
}

fn set_mode(env: &mut JNIEnv<'_>, manager: &JObject<'_>, mode: i32) -> JniResult<()> {
    env.call_method(manager, "setMode", "(I)V", &[JValue::Int(mode)])?
        .v()
}

fn set_flag(env: &mut JNIEnv<'_>, manager: &JObject<'_>, name: &str, on: bool) -> JniResult<()> {
    env.call_method(manager, name, "(Z)V", &[JValue::Bool(on.into())])?
        .v()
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
    /// Runs `stream` on its own Java thread and waits until it is ready or fails.
    fn start<T: Send + 'static>(
        name: &str,
        lost: &Arc<AtomicBool>,
        stream: impl FnOnce(&mut JNIEnv<'_>, &Run, &Ready<T>) -> JniResult<()> + Send + 'static,
    ) -> Result<(Self, T), AudioError> {
        let stop = Arc::new(AtomicBool::new(false));
        let run = Run(Arc::clone(&stop));
        let lost = Arc::clone(lost);
        let (sender, receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let ready = Ready(sender);
                let result = with_env(|env| {
                    env.call_static_method(
                        "android/os/Process",
                        "setThreadPriority",
                        "(I)V",
                        &[JValue::Int(PRIORITY_URGENT_AUDIO)],
                    )?;
                    stream(env, &run, &ready)
                });
                if let Err(error) = result
                    && ready.0.send(Err(error)).is_err()
                {
                    // The stream already ran, so nobody waits for the answer.
                    lost.store(true, Ordering::Relaxed);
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

/// Fails like a Java exception, with a message for the user interface.
fn fail(env: &mut JNIEnv<'_>, message: &str) -> jni::errors::Error {
    match env.throw_new("java/lang/IllegalStateException", message) {
        Ok(()) => jni::errors::Error::JavaException,
        Err(error) => error,
    }
}

fn builder<'a>(
    env: &mut JNIEnv<'a>,
    object: &JObject<'_>,
    class: &str,
    method: &str,
    value: i32,
) -> JniResult<JObject<'a>> {
    let signature = format!("(I)L{class};");
    env.call_method(object, method, signature, &[JValue::Int(value)])?
        .l()
}

fn audio_format<'a>(env: &mut JNIEnv<'a>, channel_mask: i32) -> JniResult<JObject<'a>> {
    const BUILDER: &str = "android/media/AudioFormat$Builder";
    let format = env.new_object(BUILDER, "()V", &[])?;
    builder(env, &format, BUILDER, "setSampleRate", SAMPLE_RATE_HZ)?;
    builder(env, &format, BUILDER, "setEncoding", ENCODING_PCM_FLOAT)?;
    builder(env, &format, BUILDER, "setChannelMask", channel_mask)?;
    env.call_method(&format, "build", "()Landroid/media/AudioFormat;", &[])?
        .l()
}

/// Plays as a call, or as media on the output `media`.
fn play(
    env: &mut JNIEnv<'_>,
    media: Option<&str>,
    mut samples: Consumer<f32>,
    run: &Run,
    ready: &Ready<u32>,
) -> JniResult<()> {
    const ATTRIBUTES: &str = "android/media/AudioAttributes$Builder";
    const TRACK: &str = "android/media/AudioTrack$Builder";
    let (usage, content) = if media.is_some() {
        (USAGE_MEDIA, CONTENT_TYPE_MUSIC)
    } else {
        (USAGE_VOICE_COMMUNICATION, CONTENT_TYPE_SPEECH)
    };
    let attributes = env.new_object(ATTRIBUTES, "()V", &[])?;
    builder(env, &attributes, ATTRIBUTES, "setUsage", usage)?;
    builder(env, &attributes, ATTRIBUTES, "setContentType", content)?;
    let attributes = env
        .call_method(
            &attributes,
            "build",
            "()Landroid/media/AudioAttributes;",
            &[],
        )?
        .l()?;
    let format = audio_format(env, CHANNEL_OUT_STEREO)?;
    let size = env
        .call_static_method(
            "android/media/AudioTrack",
            "getMinBufferSize",
            "(III)I",
            &[
                JValue::Int(SAMPLE_RATE_HZ),
                JValue::Int(CHANNEL_OUT_STEREO),
                JValue::Int(ENCODING_PCM_FLOAT),
            ],
        )?
        .i()?;
    if size <= 0 {
        return Err(fail(env, "the speaker does not support 48 kHz"));
    }
    let track = env.new_object(TRACK, "()V", &[])?;
    env.call_method(
        &track,
        "setAudioAttributes",
        format!("(Landroid/media/AudioAttributes;)L{TRACK};"),
        &[JValue::Object(&attributes)],
    )?;
    env.call_method(
        &track,
        "setAudioFormat",
        format!("(Landroid/media/AudioFormat;)L{TRACK};"),
        &[JValue::Object(&format)],
    )?;
    builder(env, &track, TRACK, "setBufferSizeInBytes", size)?;
    builder(
        env,
        &track,
        TRACK,
        "setPerformanceMode",
        PERFORMANCE_MODE_LOW_LATENCY,
    )?;
    let track = env
        .call_method(&track, "build", "()Landroid/media/AudioTrack;", &[])?
        .l()?;
    let result = media
        .and_then(|id| Some((id, kind_of(id)?)))
        .map_or(Ok(()), |(id, kind)| {
            // The same headphones have one entry for calls and one for music.
            let (kind, name) = match kind {
                TYPE_BLUETOOTH_CALL => (TYPE_BLUETOOTH_MEDIA, Some(id)),
                TYPE_SPEAKER => (kind, None),
                _ => (kind, Some(id)),
            };
            prefer(env, &track, GET_DEVICES_OUTPUTS, kind, name)
        })
        .and_then(|()| play_on(env, &track, &mut samples, run, ready));
    release(env, &track);
    result
}

fn play_on(
    env: &mut JNIEnv<'_>,
    track: &JObject<'_>,
    samples: &mut Consumer<f32>,
    run: &Run,
    ready: &Ready<u32>,
) -> JniResult<()> {
    env.call_method(track, "play", "()V", &[])?;
    let array = env.new_float_array(BLOCK as i32 * 2)?;
    ready.send(buffer_of(env, track)?);
    while run.goes_on() {
        let mut block = [0.0; BLOCK * 2];
        // Whole frames only, so that the channels never swap after an underrun.
        let count = samples.slots().min(block.len()) & !1;
        let _ = samples.pop_entire_slice(&mut block[..count]);
        env.set_float_array_region(&array, 0, &block)?;
        // Blocking writes keep the pace of the device.
        transfer(env, track, "write", &array, block.len())?;
    }
    Ok(())
}

/// Frames that the buffer of an `AudioTrack` or `AudioRecord` holds.
fn buffer_of(env: &mut JNIEnv<'_>, stream: &JObject<'_>) -> JniResult<u32> {
    let frames = env
        .call_method(stream, "getBufferSizeInFrames", "()I", &[])?
        .i()?;
    Ok(u32::try_from(frames).unwrap_or(0))
}

fn record(
    env: &mut JNIEnv<'_>,
    system_aec: bool,
    built_in: bool,
    mut samples: Producer<f32>,
    run: &Run,
    ready: &Ready<(bool, u32)>,
) -> JniResult<()> {
    const RECORD: &str = "android/media/AudioRecord$Builder";
    let format = audio_format(env, CHANNEL_IN_MONO)?;
    let size = env
        .call_static_method(
            "android/media/AudioRecord",
            "getMinBufferSize",
            "(III)I",
            &[
                JValue::Int(SAMPLE_RATE_HZ),
                JValue::Int(CHANNEL_IN_MONO),
                JValue::Int(ENCODING_PCM_FLOAT),
            ],
        )?
        .i()?;
    if size <= 0 {
        return Err(fail(env, "the microphone does not support 48 kHz"));
    }
    let record = env.new_object(RECORD, "()V", &[])?;
    let source = if system_aec {
        SOURCE_VOICE_COMMUNICATION
    } else {
        // The source with the least processing by the phone.
        SOURCE_VOICE_RECOGNITION
    };
    builder(env, &record, RECORD, "setAudioSource", source)?;
    env.call_method(
        &record,
        "setAudioFormat",
        format!("(Landroid/media/AudioFormat;)L{RECORD};"),
        &[JValue::Object(&format)],
    )?;
    builder(env, &record, RECORD, "setBufferSizeInBytes", size * 2)?;
    let record = env
        .call_method(&record, "build", "()Landroid/media/AudioRecord;", &[])?
        .l()?;
    let mut canceller = JObject::null();
    let chosen = if built_in {
        prefer(
            env,
            &record,
            GET_DEVICES_INPUTS,
            TYPE_BUILT_IN_MICROPHONE,
            None,
        )
    } else {
        Ok(())
    };
    let result = chosen.and_then(|()| {
        record_on(
            env,
            &record,
            system_aec,
            &mut canceller,
            &mut samples,
            run,
            ready,
        )
    });
    if !canceller.is_null() {
        release(env, &canceller);
    }
    release(env, &record);
    result
}

fn record_on<'a>(
    env: &mut JNIEnv<'a>,
    record: &JObject<'_>,
    system_aec: bool,
    canceller: &mut JObject<'a>,
    samples: &mut Producer<f32>,
    run: &Run,
    ready: &Ready<(bool, u32)>,
) -> JniResult<()> {
    let session = env
        .call_method(record, "getAudioSessionId", "()I", &[])?
        .i()?;
    if system_aec {
        *canceller = env
            .call_static_method(
                "android/media/audiofx/AcousticEchoCanceler",
                "create",
                "(I)Landroid/media/audiofx/AcousticEchoCanceler;",
                &[JValue::Int(session)],
            )?
            .l()?;
    }
    let mut cancels = false;
    if !canceller.is_null() {
        env.call_method(&*canceller, "setEnabled", "(Z)I", &[JValue::Bool(1)])?;
        cancels = env
            .call_method(&*canceller, "getEnabled", "()Z", &[])?
            .z()?;
    }
    env.call_method(record, "startRecording", "()V", &[])?;
    let state = env
        .call_method(record, "getRecordingState", "()I", &[])?
        .i()?;
    if state != 3 {
        return Err(fail(env, "another app is using the microphone"));
    }
    let array = env.new_float_array(BLOCK as i32)?;
    ready.send((cancels, buffer_of(env, record)?));
    while run.goes_on() {
        let count = transfer(env, record, "read", &array, BLOCK)?;
        let mut block = [0.0; BLOCK];
        env.get_float_array_region(&array, 0, &mut block[..count])?;
        // A full ring means that the reader stalled. The audio is out of date then.
        let _ = samples.push_entire_slice(&block[..count]);
    }
    Ok(())
}

/// Takes what other apps play for as long as the permission numbered `count` lasts.
fn record_others(
    env: &mut JNIEnv<'_>,
    projection: &GlobalRef,
    count: u32,
    mut samples: Producer<f32>,
    run: &Run,
    ready: &Ready<()>,
) -> JniResult<()> {
    const CONFIG: &str = "android/media/AudioPlaybackCaptureConfiguration$Builder";
    const RECORD: &str = "android/media/AudioRecord$Builder";
    let config = env.new_object(
        CONFIG,
        "(Landroid/media/projection/MediaProjection;)V",
        &[JValue::Object(projection.as_obj())],
    )?;
    for usage in [USAGE_MEDIA, USAGE_GAME, USAGE_UNKNOWN] {
        builder(env, &config, CONFIG, "addMatchingUsage", usage)?;
    }
    // The others must not hear themselves, also when this app plays as media.
    let own = env
        .call_static_method("android/os/Process", "myUid", "()I", &[])?
        .i()?;
    builder(env, &config, CONFIG, "excludeUid", own)?;
    let config = env
        .call_method(
            &config,
            "build",
            "()Landroid/media/AudioPlaybackCaptureConfiguration;",
            &[],
        )?
        .l()?;
    let format = audio_format(env, CHANNEL_IN_STEREO)?;
    let record = env.new_object(RECORD, "()V", &[])?;
    env.call_method(
        &record,
        "setAudioFormat",
        format!("(Landroid/media/AudioFormat;)L{RECORD};"),
        &[JValue::Object(&format)],
    )?;
    env.call_method(
        &record,
        "setAudioPlaybackCaptureConfig",
        format!("(Landroid/media/AudioPlaybackCaptureConfiguration;)L{RECORD};"),
        &[JValue::Object(&config)],
    )?;
    // 80 ms of two channels.
    let size = 8 * BLOCK * 2 * size_of::<f32>();
    builder(env, &record, RECORD, "setBufferSizeInBytes", size as i32)?;
    let record = env
        .call_method(&record, "build", "()Landroid/media/AudioRecord;", &[])?
        .l()?;
    let result = record_others_on(env, &record, count, &mut samples, run, ready);
    release(env, &record);
    result
}

fn record_others_on(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
    count: u32,
    samples: &mut Producer<f32>,
    run: &Run,
    ready: &Ready<()>,
) -> JniResult<()> {
    env.call_method(record, "startRecording", "()V", &[])?;
    let array = env.new_float_array(BLOCK as i32 * 2)?;
    ready.send(());
    while run.goes_on() {
        // Without the permission the system goes on with silence.
        if PROJECTIONS.load(Ordering::Relaxed) != count {
            return Err(fail(env, "the permission is gone"));
        }
        let mut block = [0.0; BLOCK * 2];
        let read = transfer(env, record, "read", &array, block.len())?;
        env.get_float_array_region(&array, 0, &mut block[..read])?;
        let _ = samples.push_entire_slice(&block[..read]);
    }
    Ok(())
}

/// Blocking `read` or `write` of a whole array. Returns the samples moved.
fn transfer(
    env: &mut JNIEnv<'_>,
    stream: &JObject<'_>,
    method: &str,
    array: &JFloatArray<'_>,
    length: usize,
) -> JniResult<usize> {
    let count = env
        .call_method(
            stream,
            method,
            "([FIII)I",
            &[
                JValue::Object(array),
                JValue::Int(0),
                JValue::Int(length as i32),
                JValue::Int(0),
            ],
        )?
        .i()?;
    usize::try_from(count)
        .map_err(|_| fail(env, &format!("the audio device stopped (error {count})")))
}

/// Frees a stream or effect also after an exception, which is kept for the caller.
fn release(env: &mut JNIEnv<'_>, object: &JObject<'_>) {
    let pending = env.exception_occurred().ok().filter(|e| !e.is_null());
    let _ = env.exception_clear();
    let _ = env.call_method(object, "release", "()V", &[]);
    let _ = env.exception_clear();
    if let Some(exception) = pending {
        let _ = env.throw(exception);
    }
}

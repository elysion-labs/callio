//! What differs between systems: the audio backend, permissions, and staying alive in
//! the background.

use std::{sync::Arc, time::Duration};

use callio_client::AudioBackend;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

/// A request from outside the app's window.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_os = "android"), expect(dead_code))]
pub(crate) enum CallEvent {
    ToggleMuted,
    Leave,
    /// The system needs the audio devices, or gives them back.
    Hold(bool),
}

#[cfg(target_os = "android")]
pub(crate) use android::{
    CallService, ask_unrestricted, listen, open_installer, packages_folder, request_permissions,
    share, share_sound, system, unrestricted, unshare_sound,
};
#[cfg(not(target_os = "android"))]
pub(crate) use other::{
    CallService, ask_unrestricted, listen, request_permissions, share_sound, system, unrestricted,
    unshare_sound,
};

/// Whether [`held`] works here.
pub(crate) const HAS_TALK_KEYS: bool = cfg!(windows);

/// A key or button that opens the microphone, also while another app is in front.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TalkKey {
    #[default]
    RightControl,
    RightAlt,
    LeftAlt,
    CapsLock,
    MouseBack,
    MouseForward,
}

impl TalkKey {
    pub(crate) const ALL: [Self; 6] = [
        Self::RightControl,
        Self::RightAlt,
        Self::LeftAlt,
        Self::CapsLock,
        Self::MouseBack,
        Self::MouseForward,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::RightControl => "右 Ctrl",
            Self::RightAlt => "右 Alt",
            Self::LeftAlt => "左 Alt",
            Self::CapsLock => "大写锁定",
            Self::MouseBack => "鼠标后退键",
            Self::MouseForward => "鼠标前进键",
        }
    }
}

/// Whether the user holds `key` down now.
#[cfg(windows)]
pub(crate) fn held(key: TalkKey) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CAPITAL, VK_LMENU, VK_RCONTROL, VK_RMENU, VK_XBUTTON1, VK_XBUTTON2,
    };
    let code = match key {
        TalkKey::RightControl => VK_RCONTROL,
        TalkKey::RightAlt => VK_RMENU,
        TalkKey::LeftAlt => VK_LMENU,
        TalkKey::CapsLock => VK_CAPITAL,
        TalkKey::MouseBack => VK_XBUTTON1,
        TalkKey::MouseForward => VK_XBUTTON2,
    };
    // SAFETY: the function only reads the state of a key and takes any code.
    let state = unsafe { GetAsyncKeyState(i32::from(code)) };
    // The sign says that the key is down.
    state < 0
}

#[cfg(not(windows))]
pub(crate) fn held(_: TalkKey) -> bool {
    false
}

/// How long the processor has worked for the app.
#[cfg(windows)]
pub(crate) fn processor_time() -> Option<Duration> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let mut times = [FILETIME::default(); 4];
    let [created, ended, kernel, user] = &mut times;
    // SAFETY: the handle always means this process, and each time is written to its own
    // place, which outlives the call.
    let done = unsafe { GetProcessTimes(GetCurrentProcess(), created, ended, kernel, user) };
    let time = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // Windows counts in units of 100 ns.
    (done != 0).then(|| Duration::from_nanos((time(times[2]) + time(times[3])) * 100))
}

/// The bytes of memory that the app takes up.
#[cfg(windows)]
pub(crate) fn memory() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: the handle always means this process, and `size` is that of `counters`.
    let done = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size) };
    (done != 0).then_some(counters.WorkingSetSize as u64)
}

/// How long the processor has worked for the app.
#[cfg(not(windows))]
pub(crate) fn processor_time() -> Option<Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The name before the last parenthesis may hold spaces. After it, the times are the
    // 12th and 13th fields, in the 100 ticks a second of every kernel.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<u64>().ok();
    Some(Duration::from_millis((ticks()? + ticks()?) * 10))
}

/// The bytes of memory that the app takes up.
#[cfg(not(windows))]
pub(crate) fn memory() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    let kilobytes: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kilobytes * 1024)
}

/// The system's audio devices.
pub(crate) fn audio_backend() -> Arc<dyn AudioBackend> {
    #[cfg(target_os = "android")]
    return Arc::new(callio_audio_device::AndroidBackend);
    #[cfg(windows)]
    return Arc::new(callio_audio_device::WasapiBackend);
    // Other systems have no backend yet. The app shows that there are no devices.
    #[cfg(not(any(target_os = "android", windows)))]
    return Arc::new(NoDevices);
}

#[cfg(not(any(target_os = "android", windows)))]
struct NoDevices;

#[cfg(not(any(target_os = "android", windows)))]
impl AudioBackend for NoDevices {
    fn devices(&self) -> Result<callio_client::DeviceList, callio_client::AudioError> {
        Ok(callio_client::DeviceList::default())
    }

    fn open(&self, _: &callio_audio_device::OpenRequest) -> callio_audio_device::AudioSession {
        callio_audio_device::AudioSession::default()
    }
}

#[cfg(not(target_os = "android"))]
mod other {
    use super::{CallEvent, UnboundedSender};

    pub(crate) struct CallService;

    impl CallService {
        pub(crate) fn start(_room: &str) -> Self {
            Self
        }

        #[expect(clippy::unused_self)]
        pub(crate) fn show(&self, _room: &str, _muted: bool, _held: bool) {}
    }

    pub(crate) fn listen(_events: UnboundedSender<CallEvent>) {}

    pub(crate) async fn request_permissions() {}

    /// Other systems need no permission.
    pub(crate) async fn share_sound() -> bool {
        true
    }

    pub(crate) fn unshare_sound() {}

    pub(crate) fn unrestricted() -> bool {
        true
    }

    pub(crate) fn ask_unrestricted() {}

    /// What the app runs on, for the log.
    pub(crate) fn system() -> String {
        let (major, minor) = nsh_core::prelude::os_version();
        let (os, processor) = (std::env::consts::OS, std::env::consts::ARCH);
        format!("{os} {major}.{minor} {processor}")
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::{
        cell::RefCell,
        path::{Path, PathBuf},
        pin::Pin,
        result::Result as StdResult,
        sync::{Mutex, PoisonError},
    };

    use nsh::{
        activity::{self, ActivityError, ActivityResult},
        jni::{
            JNIEnv,
            errors::Result,
            objects::{JClass, JObject, JString, JValue},
        },
        permissions, receiver,
    };
    use tokio::sync::oneshot;

    use super::{CallEvent, UnboundedSender};

    const ACTION: &str = "dev.elysionlabs.callio.CALL";
    const SERVICE: &str = "dev.elysionlabs.callio.CallService";
    /// NSH's bridge to the system's installer, which has no Rust interface.
    const UPDATER: &str = "com.longbridge.nsh.Updater";

    /// The foreground service that lets a call go on in the background.
    pub(crate) struct CallService {
        shown: RefCell<Shown>,
    }

    #[derive(Clone, PartialEq)]
    struct Shown {
        room: String,
        muted: bool,
        held: bool,
    }

    impl CallService {
        pub(crate) fn start(room: &str) -> Self {
            let shown = Shown {
                room: room.to_owned(),
                muted: false,
                held: false,
            };
            shown.send();
            Self {
                shown: RefCell::new(shown),
            }
        }

        /// Updates the notification.
        pub(crate) fn show(&self, room: &str, muted: bool, held: bool) {
            self.update(|shown| {
                room.clone_into(&mut shown.room);
                shown.muted = muted;
                shown.held = held;
            });
        }

        fn update(&self, change: impl FnOnce(&mut Shown)) {
            let mut shown = self.shown.borrow_mut();
            let before = shown.clone();
            change(&mut shown);
            if *shown != before {
                shown.send();
            }
        }
    }

    impl Shown {
        fn send(&self) {
            let text = match (self.held, self.muted) {
                (true, _) => "通话已暂停",
                (false, true) => "已静音",
                (false, false) => "正在通话",
            };
            let mute = if self.muted { "取消静音" } else { "静音" };
            call_service(|env, class, context| {
                let title = env.new_string(&self.room)?;
                let text = env.new_string(text)?;
                let mute = env.new_string(mute)?;
                let leave = env.new_string("离开")?;
                env.call_static_method(
                    class,
                    "show",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;\
                     Ljava/lang/String;Ljava/lang/String;Z)V",
                    &[
                        JValue::Object(context),
                        JValue::Object(&title),
                        JValue::Object(&text),
                        JValue::Object(&mute),
                        JValue::Object(&leave),
                        JValue::Bool(self.muted.into()),
                    ],
                )?
                .v()
            });
        }
    }

    impl Drop for CallService {
        fn drop(&mut self) {
            call_service(|env, class, context| {
                env.call_static_method(
                    class,
                    "stop",
                    "(Landroid/content/Context;)V",
                    &[JValue::Object(context)],
                )?
                .v()
            });
        }
    }

    /// Waits for the service to say whether it can take what other apps play.
    static SHARED: Mutex<Option<oneshot::Sender<bool>>> = Mutex::new(None);

    /// Asks the user whether to share what other apps play. The system shows the question,
    /// each time.
    pub(crate) async fn share_sound() -> bool {
        type Answer = Pin<Box<dyn Future<Output = StdResult<ActivityResult, ActivityError>>>>;
        let asked = call_service(|env, class, context| {
            let question = env
                .call_static_method(
                    class,
                    "askToShare",
                    "(Landroid/content/Context;)Landroid/content/Intent;",
                    &[JValue::Object(context)],
                )?
                .l()?;
            let answer: Answer = Box::pin(activity::start_for_result(env, &question));
            Ok(answer)
        });
        let Some(asked) = asked else { return false };
        let answer = match asked.await {
            Ok(answer) => answer,
            Err(error) => {
                tracing::error!("cannot ask to share the sound: {error}");
                return false;
            }
        };
        let (activity::RESULT_OK, Some(data)) = (answer.code, answer.data) else {
            return false;
        };
        let (sender, shared) = oneshot::channel();
        *SHARED.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
        let told = call_service(|env, class, context| {
            env.call_static_method(
                class,
                "share",
                "(Landroid/content/Context;ILandroid/content/Intent;)V",
                &[
                    JValue::Object(context),
                    JValue::Int(answer.code),
                    JValue::Object(data.as_obj()),
                ],
            )?
            .v()
        });
        // Otherwise nobody would answer.
        told.is_some() && shared.await.unwrap_or(false)
    }

    /// Gives back what [`share_sound`] got.
    pub(crate) fn unshare_sound() {
        call_service(|env, class, context| {
            env.call_static_method(
                class,
                "unshare",
                "(Landroid/content/Context;)V",
                &[JValue::Object(context)],
            )?
            .v()
        });
    }

    /// Hands the permission that the service has now to the audio backend, or takes it
    /// away. Returns whether there is one.
    fn take_projection() -> bool {
        let done = call_service(|env, class, _| {
            let projection = env
                .call_static_method(
                    class,
                    "projection",
                    "()Landroid/media/projection/MediaProjection;",
                    &[],
                )?
                .l()?;
            let projection = Some(&projection).filter(|p| !p.is_null());
            callio_audio_device::set_projection(env, projection)?;
            Ok(projection.is_some())
        });
        done.unwrap_or(false)
    }

    /// Tells who waits for it that the service has the permission, or cannot get it.
    fn answered(shared: bool) {
        let waiting = SHARED.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(waiting) = waiting {
            // Nobody waits once the app's window is gone.
            let _ = waiting.send(shared);
        }
    }

    /// Whether the system leaves the app alone in the background.
    pub(crate) fn unrestricted() -> bool {
        let answer = call_service(|env, class, context| {
            env.call_static_method(
                class,
                "unrestricted",
                "(Landroid/content/Context;)Z",
                &[JValue::Object(context)],
            )?
            .z()
        });
        // Without an answer there is nothing to ask for.
        answer.unwrap_or(true)
    }

    /// Asks the user to let the app run in the background without limits.
    pub(crate) fn ask_unrestricted() {
        call_service(|env, class, context| {
            env.call_static_method(
                class,
                "askUnrestricted",
                "(Landroid/content/Context;)V",
                &[JValue::Object(context)],
            )?
            .v()
        });
    }

    /// The device's model and the system, for the log.
    pub(crate) fn system() -> String {
        let known = nsh::with_env(|env| {
            let model = env
                .get_static_field("android/os/Build", "MODEL", "Ljava/lang/String;")?
                .l()?;
            let model = String::from(env.get_string(&JString::from(model))?);
            let api = env
                .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
                .i()?;
            Ok(format!("{model}, Android API {api}"))
        });
        known.unwrap_or_else(|_| "Android".to_owned())
    }

    /// Lets the user choose an app to hand a file of the app's own storage to.
    pub(crate) fn share(path: &Path) -> bool {
        const READ: i32 = 1;
        const NEW_TASK: i32 = 0x1000_0000;
        let shown = nsh::with_env(|env| {
            let Ok(Some(file)) = activity::content_uri(env, path) else {
                return Ok(false);
            };
            // SAFETY: as in `call_service`.
            let context =
                unsafe { JObject::from_raw(ndk_context::android_context().context().cast()) };
            let intent = "android/content/Intent";
            let action = env.new_string("android.intent.action.SEND")?;
            let send =
                env.new_object(intent, "(Ljava/lang/String;)V", &[JValue::Object(&action)])?;
            // NSH says "application/txt" here, which no app that takes text asks for.
            let mime = env.new_string("text/plain")?;
            env.call_method(
                &send,
                "setType",
                "(Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&mime)],
            )?;
            let stream = env.new_string("android.intent.extra.STREAM")?;
            env.call_method(
                &send,
                "putExtra",
                "(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;",
                &[JValue::Object(&stream), JValue::Object(file.uri.as_obj())],
            )?;
            env.call_method(
                &send,
                "addFlags",
                "(I)Landroid/content/Intent;",
                &[JValue::Int(READ)],
            )?;
            let chooser = env
                .call_static_method(
                    intent,
                    "createChooser",
                    "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
                    &[JValue::Object(&send), JValue::Object(&JObject::null())],
                )?
                .l()?;
            env.call_method(
                &chooser,
                "addFlags",
                "(I)Landroid/content/Intent;",
                &[JValue::Int(READ | NEW_TASK)],
            )?;
            env.call_method(
                &context,
                "startActivity",
                "(Landroid/content/Intent;)V",
                &[JValue::Object(&chooser)],
            )?;
            Ok(true)
        });
        shown
            .inspect_err(|error| tracing::error!("cannot share: {error}"))
            .unwrap_or(false)
    }

    /// Calls the service's class. A failure only costs the background, so it is logged.
    fn call_service<T>(
        call: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>, &JObject<'_>) -> Result<T>,
    ) -> Option<T> {
        with_class(SERVICE, call)
    }

    /// Where NSH's installer takes packages from.
    pub(crate) fn packages_folder() -> Option<PathBuf> {
        with_class(UPDATER, |env, class, _| {
            let folder = env
                .call_static_method(class, "stagingDir", "()Ljava/lang/String;", &[])?
                .l()?;
            if folder.is_null() {
                return Ok(None);
            }
            let folder = String::from(env.get_string(&JString::from(folder))?);
            Ok(Some(folder.into()))
        })?
    }

    /// Opens the system's installer for a package in [`packages_folder`]. Before the first
    /// time, the system's settings open for the user to allow it.
    pub(crate) fn open_installer(package: &Path) -> bool {
        // NSH reports the outcome under this number, which none of its requests has.
        const NOBODY: i64 = -1;
        let Some(package) = package.to_str() else {
            return false;
        };
        let opened = with_class(UPDATER, |env, class, _| {
            let package = env.new_string(package)?;
            env.call_static_method(
                class,
                "installApk",
                "(Ljava/lang/String;J)V",
                &[JValue::Object(&package), JValue::Long(NOBODY)],
            )?
            .v()
        });
        opened.is_some()
    }

    fn with_class<T>(
        name: &str,
        call: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>, &JObject<'_>) -> Result<T>,
    ) -> Option<T> {
        let done = nsh::with_env(|env| {
            // SAFETY: NSH keeps a global reference to the context for the life of the
            // process. `JObject` does not delete references when it is dropped.
            let context =
                unsafe { JObject::from_raw(ndk_context::android_context().context().cast()) };
            // This thread's own class loader knows only the system's classes.
            let loader = env
                .call_method(&context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
                .l()?;
            let java_name = env.new_string(name)?;
            let class = env
                .call_method(
                    &loader,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&java_name)],
                )?
                .l()?;
            call(env, &JClass::from(class), &context)
        });
        done.inspect_err(|error| tracing::error!("{name} failed: {error}"))
            .ok()
    }

    /// Forwards the notification's buttons and the system's needs to `events`.
    pub(crate) fn listen(events: UnboundedSender<CallEvent>) {
        let registered = nsh::with_env(|env| {
            receiver::register(env, ACTION, move |env, intent| {
                let key = env.new_string("event")?;
                let event = env
                    .call_method(
                        intent,
                        "getStringExtra",
                        "(Ljava/lang/String;)Ljava/lang/String;",
                        &[JValue::Object(&key)],
                    )?
                    .l()?;
                let event = String::from(env.get_string(&JString::from(event))?);
                let event = match event.as_str() {
                    "mute" => CallEvent::ToggleMuted,
                    "leave" => CallEvent::Leave,
                    "hold" => CallEvent::Hold(true),
                    "resume" => CallEvent::Hold(false),
                    "shared" | "refused" => {
                        answered(take_projection());
                        return Ok(());
                    }
                    "unshared" => {
                        take_projection();
                        return Ok(());
                    }
                    _ => return Ok(()),
                };
                // Nobody listens once the app's window is gone.
                let _ = events.send(event);
                Ok(())
            })
        });
        match registered {
            Ok(receiver) => nsh_core::prelude::cleanup(move || drop(receiver)),
            Err(error) => tracing::error!("notification buttons do not work: {error}"),
        }
    }

    /// Asks for the microphone and the notification. The call works without either.
    pub(crate) async fn request_permissions() {
        const PERMISSIONS: [&str; 2] = [
            "android.permission.RECORD_AUDIO",
            "android.permission.POST_NOTIFICATIONS",
        ];
        if let Err(error) = permissions::request(&PERMISSIONS).await {
            tracing::error!("could not ask for permissions: {error}");
        }
    }
}

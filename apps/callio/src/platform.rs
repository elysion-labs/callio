//! What differs between systems: the audio backend, permissions, and staying alive in
//! the background.

use std::sync::Arc;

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
    CallService, ask_unrestricted, listen, request_permissions, unrestricted,
};
#[cfg(not(target_os = "android"))]
pub(crate) use other::{CallService, ask_unrestricted, listen, request_permissions, unrestricted};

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
        pub(crate) fn start(_room: &str, _exclusive: bool) -> Self {
            Self
        }

        #[expect(clippy::unused_self)]
        pub(crate) fn show(&self, _room: &str, _muted: bool, _held: bool) {}

        #[expect(clippy::unused_self)]
        pub(crate) fn set_exclusive(&self, _exclusive: bool) {}
    }

    pub(crate) fn listen(_events: UnboundedSender<CallEvent>) {}

    pub(crate) async fn request_permissions() {}

    pub(crate) fn unrestricted() -> bool {
        true
    }

    pub(crate) fn ask_unrestricted() {}
}

#[cfg(target_os = "android")]
mod android {
    use std::cell::RefCell;

    use nsh::{
        jni::{
            JNIEnv,
            errors::Result,
            objects::{JClass, JObject, JString, JValue},
        },
        permissions, receiver,
    };

    use super::{CallEvent, UnboundedSender};

    const ACTION: &str = "dev.elysionlabs.callio.CALL";
    const SERVICE: &str = "dev.elysionlabs.callio.CallService";

    /// The foreground service that lets a call go on in the background.
    pub(crate) struct CallService {
        shown: RefCell<Shown>,
    }

    #[derive(Clone, PartialEq)]
    struct Shown {
        room: String,
        muted: bool,
        held: bool,
        exclusive: bool,
    }

    impl CallService {
        /// With `exclusive`, other apps pause during the call.
        pub(crate) fn start(room: &str, exclusive: bool) -> Self {
            let shown = Shown {
                room: room.to_owned(),
                muted: false,
                held: false,
                exclusive,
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

        /// Pauses other apps, or lets them play beside the call.
        pub(crate) fn set_exclusive(&self, exclusive: bool) {
            self.update(|shown| shown.exclusive = exclusive);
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
                     Ljava/lang/String;Ljava/lang/String;ZZ)V",
                    &[
                        JValue::Object(context),
                        JValue::Object(&title),
                        JValue::Object(&text),
                        JValue::Object(&mute),
                        JValue::Object(&leave),
                        JValue::Bool(self.muted.into()),
                        JValue::Bool(self.exclusive.into()),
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

    /// Calls the service's class. A failure only costs the background, so it is logged.
    fn call_service<T>(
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
            let name = env.new_string(SERVICE)?;
            let class = env
                .call_method(
                    &loader,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            call(env, &JClass::from(class), &context)
        });
        done.inspect_err(|error| log::error!("the call service failed: {error}"))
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
                    _ => return Ok(()),
                };
                // Nobody listens once the app's window is gone.
                let _ = events.send(event);
                Ok(())
            })
        });
        match registered {
            Ok(receiver) => nsh_core::prelude::cleanup(move || drop(receiver)),
            Err(error) => log::error!("notification buttons do not work: {error}"),
        }
    }

    /// Asks for the microphone and the notification. The call works without either.
    pub(crate) async fn request_permissions() {
        const PERMISSIONS: [&str; 2] = [
            "android.permission.RECORD_AUDIO",
            "android.permission.POST_NOTIFICATIONS",
        ];
        if let Err(error) = permissions::request(&PERMISSIONS).await {
            log::error!("could not ask for permissions: {error}");
        }
    }
}

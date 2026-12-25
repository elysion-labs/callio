//! What differs between systems: the audio backend, permissions, and staying alive in
//! the background.

use std::sync::Arc;

use callio_client::AudioBackend;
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
pub(crate) use android::{CallService, listen, request_permissions};
#[cfg(not(target_os = "android"))]
pub(crate) use other::{CallService, listen, request_permissions};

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
        pub(crate) fn start(_room: u32) -> Self {
            Self
        }

        #[expect(clippy::unused_self)]
        pub(crate) fn show(&self, _muted: bool, _held: bool) {}
    }

    pub(crate) fn listen(_events: UnboundedSender<CallEvent>) {}

    pub(crate) async fn request_permissions() {}
}

#[cfg(target_os = "android")]
mod android {
    use std::cell::Cell;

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
        room: u32,
        shown: Cell<Option<(bool, bool)>>,
    }

    impl CallService {
        pub(crate) fn start(room: u32) -> Self {
            let service = Self {
                room,
                shown: Cell::new(None),
            };
            service.show(false, false);
            service
        }

        /// Updates the notification.
        pub(crate) fn show(&self, muted: bool, held: bool) {
            if self.shown.replace(Some((muted, held))) == Some((muted, held)) {
                return;
            }
            let title = format!("房间 {}", self.room);
            let text = match (held, muted) {
                (true, _) => "通话已暂停",
                (false, true) => "已静音",
                (false, false) => "正在通话",
            };
            let mute = if muted { "取消静音" } else { "静音" };
            call_service(|env, class, context| {
                let title = env.new_string(title)?;
                let text = env.new_string(text)?;
                let mute = env.new_string(mute)?;
                let leave = env.new_string("离开")?;
                env.call_static_method(
                    class,
                    "show",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;\
                     Ljava/lang/String;Ljava/lang/String;)V",
                    &[
                        JValue::Object(context),
                        JValue::Object(&title),
                        JValue::Object(&text),
                        JValue::Object(&mute),
                        JValue::Object(&leave),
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

    /// Calls the service's class. A failure only costs the background, so it is logged.
    fn call_service(call: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>, &JObject<'_>) -> Result<()>) {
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
        if let Err(error) = done {
            log::error!("the call service failed: {error}");
        }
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

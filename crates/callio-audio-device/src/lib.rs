//! Audio devices: listing, selection, capture and playback.
//!
//! All audio is interleaved 48 kHz `f32`, moved through lock-free ring buffers.

#[cfg(target_os = "android")]
mod android;
pub mod fake;
#[cfg(windows)]
mod windows;

use std::{
    any::Any,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use rtrb::{Consumer, Producer};
use thiserror::Error;

#[cfg(target_os = "android")]
pub use android::AndroidBackend;
#[cfg(windows)]
pub use windows::WasapiBackend;

/// Sample rate of all streams.
pub const SAMPLE_RATE: u32 = 48_000;

/// Samples a stream's ring holds: 200 ms of stereo.
const RING: usize = SAMPLE_RATE as usize / 5 * 2;

/// The audio system refused an operation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct AudioError(pub String);

/// An input or output device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable identifier.
    pub id: String,
    /// Name to show.
    pub name: String,
}

/// The devices that can be used now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceList {
    /// Microphones.
    pub inputs: Vec<DeviceInfo>,
    /// Speakers and headphones.
    pub outputs: Vec<DeviceInfo>,
    /// Identifier of the system's default input for calls.
    pub default_input: Option<String>,
    /// Identifier of the system's default output for calls.
    pub default_output: Option<String>,
}

/// The user's choice. `None` follows the system's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioSelection {
    /// Identifier of the chosen input.
    pub input: Option<String>,
    /// Identifier of the chosen output.
    pub output: Option<String>,
}

/// The devices to use. `None` means that there is no device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Route {
    /// Identifier of the input.
    pub input: Option<String>,
    /// Identifier of the output.
    pub output: Option<String>,
}

impl AudioSelection {
    /// Finds the devices to use. A chosen device that is missing falls back to the
    /// default, and is used again once it is back.
    #[must_use]
    pub fn resolve(&self, devices: &DeviceList) -> Route {
        let pick = |chosen: &Option<String>, list: &[DeviceInfo], default: &Option<String>| {
            chosen
                .as_ref()
                .filter(|id| list.iter().any(|device| device.id == **id))
                .or(default.as_ref())
                .cloned()
        };
        Route {
            input: pick(&self.input, &devices.inputs, &devices.default_input),
            output: pick(&self.output, &devices.outputs, &devices.default_output),
        }
    }
}

/// What to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    /// Devices to use.
    pub route: Route,
    /// Capture two channels when the microphone has them.
    pub stereo: bool,
    /// Ask the system to cancel echo.
    pub system_aec: bool,
}

/// A running microphone.
pub struct Capture {
    /// Captured samples.
    pub samples: Consumer<f32>,
    /// Interleaved channels, 1 or 2.
    pub channels: usize,
    /// The system confirmed that it cancels echo on this stream.
    pub system_aec: bool,
}

/// Open streams. Dropping it stops them.
///
/// One side failing does not stop the other: without microphone permission, for
/// example, playback still works.
pub struct AudioSession {
    /// The microphone, `None` when the route has none.
    pub capture: Option<Result<Capture, AudioError>>,
    /// Where to write interleaved stereo, `None` when the route has no output.
    pub playback: Option<Result<Producer<f32>, AudioError>>,
    lost: Arc<AtomicBool>,
    _streams: Vec<Box<dyn Any + Send>>,
}

impl AudioSession {
    /// Whether a stream stopped by itself, for example because its device is gone.
    #[must_use]
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

/// An audio system.
pub trait AudioBackend: Send + Sync {
    /// Lists the devices. May take tens of milliseconds.
    ///
    /// # Errors
    ///
    /// Fails when the audio system does not answer.
    fn devices(&self) -> Result<DeviceList, AudioError>;

    /// Starts streams on the devices of a route.
    fn open(&self, request: &OpenRequest) -> AudioSession;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::device;

    #[test]
    fn selection_falls_back_to_the_default_and_returns() {
        let selection = AudioSelection {
            input: Some("usb".into()),
            output: None,
        };
        let mut devices = DeviceList {
            inputs: vec![device("built-in"), device("usb")],
            outputs: vec![device("speakers")],
            default_input: Some("built-in".into()),
            default_output: Some("speakers".into()),
        };
        let route = |input: &str| Route {
            input: Some(input.into()),
            output: Some("speakers".into()),
        };
        assert_eq!(selection.resolve(&devices), route("usb"));
        let usb = devices.inputs.pop().unwrap();
        assert_eq!(selection.resolve(&devices), route("built-in"));
        devices.inputs.push(usb);
        assert_eq!(selection.resolve(&devices), route("usb"));
        assert_eq!(selection.resolve(&DeviceList::default()), Route::default());
    }
}

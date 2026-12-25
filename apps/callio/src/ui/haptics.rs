//! What the user feels on a phone. Desktops have nothing to feel it with.

use std::sync::atomic::{AtomicBool, Ordering};

use nsh_core::prelude::*;

static ENABLED: AtomicBool = AtomicBool::new(true);

/// Why the phone moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Feel {
    /// Another option was chosen.
    Choice,
    /// Something was switched or put away.
    Switch,
    /// Something important changed, such as the microphone.
    Strong,
    /// What the user waited for is there.
    Done,
    /// It did not work.
    Refused,
}

pub(crate) fn enable_haptics(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Moves the phone, unless the user turned that off here or in the system.
pub(crate) fn feel(what: Feel) {
    if is_desktop() || !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    haptic(match what {
        Feel::Choice => Haptic::Selection,
        Feel::Switch => Haptic::Impact(HapticImpact::Light),
        Feel::Strong => Haptic::Impact(HapticImpact::Medium),
        Feel::Done => Haptic::Notification(HapticNotification::Success),
        Feel::Refused => Haptic::Notification(HapticNotification::Error),
    });
}

//! What the user feels on a phone. Desktops have nothing to feel it with.

use std::sync::atomic::{AtomicBool, Ordering};

use nsh_core::prelude::*;

static ENABLED: AtomicBool = AtomicBool::new(true);
/// Something was felt since the last press began.
static FELT: AtomicBool = AtomicBool::new(false);

/// Why the phone moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Feel {
    /// A slider moved a step. Many phones hardly let it be felt.
    Step,
    /// Something was pressed, chosen, switched or put away.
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
    FELT.store(true, Ordering::Relaxed);
    if is_desktop() || !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    haptic(match what {
        Feel::Step => Haptic::Selection,
        Feel::Switch => Haptic::Impact(HapticImpact::Light),
        Feel::Strong => Haptic::Impact(HapticImpact::Medium),
        Feel::Done => Haptic::Notification(HapticNotification::Success),
        Feel::Refused => Haptic::Notification(HapticNotification::Error),
    });
}

/// Lets a button be felt, unless what it does already is.
pub(crate) fn felt(on_press: impl Fn() + 'static) -> impl Fn() + 'static {
    move || {
        FELT.store(false, Ordering::Relaxed);
        on_press();
        if !FELT.load(Ordering::Relaxed) {
            feel(Feel::Switch);
        }
    }
}

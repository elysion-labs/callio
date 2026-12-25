//! Motion tokens. `DESIGN.md` lists where each is used.

use nsh_core::{
    animation::{Easing, KeyframeTiming, MotionChannel, MotionSpec},
    prelude::*,
};

/// Colors, in milliseconds.
pub(crate) const INSTANT: f32 = 120.0;
/// Presses and small states.
pub(crate) const FAST: f32 = 180.0;
/// Things that move or swap.
pub(crate) const BASE: f32 = 240.0;
/// Whole pages.
pub(crate) const SLOW: f32 = 360.0;

/// Comes in from `distance` points below while fading in. Call it once, where the
/// element is made.
pub(crate) fn rise<E: Element>(element: E, distance: f32, duration_ms: f32) -> E {
    let mut timing = KeyframeTiming::default();
    timing.duration_ms = duration_ms;
    timing.easing = Easing::EaseOut;
    let spec = MotionSpec::new(timing)
        .values(MotionChannel::Opacity, [0.0, 1.0])
        .values(MotionChannel::TranslateY, [distance, 0.0]);
    element.bind_motion(&motion().entering(spec))
}

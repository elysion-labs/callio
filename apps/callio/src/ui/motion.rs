//! Motion tokens. `DESIGN.md` lists where each is used.

use nsh_core::{
    animation::{Easing, Keyframe, KeyframeTiming, MotionChannel, MotionSpec},
    element::{LayoutAnimation, LayoutCurve, LayoutTransition},
    prelude::*,
};

/// Colors, in milliseconds.
pub(crate) const INSTANT: f32 = 120.0;
/// Presses and small states.
pub(crate) const FAST: f32 = 180.0;
/// Things that move or swap.
pub(crate) const BASE: f32 = 240.0;
/// The response of the drawer's spring. It stands almost still after two thirds of it.
pub(crate) const DRAWER: f32 = 300.0;
/// Whole pages.
pub(crate) const SLOW: f32 = 360.0;

/// Before text that passes by starts to move, each time it comes round.
const HOLD: f32 = 1_500.0;
/// Of text that passes by, in points a millisecond. It can be read on the way.
const PACE: f32 = 0.03;

/// One turn of a record.
const TURN: f32 = 4_000.0;

/// Between two tiles of a wave.
const WAVE_STEP: f32 = 40.0;
/// Tiles after this one arrive together.
const WAVE_LENGTH: usize = 8;

/// Comes in from `distance` points below while fading in. Call it once, where the
/// element is made.
pub(crate) fn rise<E: Element>(element: E, distance: f32, duration_ms: f32) -> E {
    enter(
        element,
        MotionChannel::TranslateY,
        distance,
        0.0,
        duration_ms,
        0.0,
    )
}

/// Comes in from `distance` points at the right while fading in, or at the left if it is
/// negative.
pub(crate) fn slide<E: Element>(element: E, distance: f32) -> E {
    let channel = MotionChannel::TranslateX;
    enter(element, channel, distance, 0.0, BASE, 0.0)
}

/// Goes `distance` points to the right while fading out, or to the left if it is negative.
/// It stays there, unseen.
pub(crate) fn slide_away<E: Element>(element: E, distance: f32) -> E {
    let mut timing = KeyframeTiming::new(FAST);
    timing.easing = Easing::EaseOut;
    let spec = MotionSpec::new(timing)
        .values(MotionChannel::Opacity, [1.0, 0.0])
        .values(MotionChannel::TranslateX, [0.0, distance]);
    element.bind_motion(&motion().entering(spec))
}

/// Rises as the one at `index` among several.
pub(crate) fn wave<E: Element>(element: E, index: usize) -> E {
    #[expect(clippy::cast_precision_loss, reason = "at most the wave's length")]
    let delay = index.min(WAVE_LENGTH) as f32 * WAVE_STEP;
    enter(element, MotionChannel::TranslateY, 8.0, 0.0, BASE, delay)
}

/// Grows into place while fading in.
pub(crate) fn pop<E: Element>(element: E) -> E {
    enter(element, MotionChannel::Scale, 0.96, 1.0, BASE, 0.0)
}

/// Turns without end, as calmly as a record.
pub(crate) fn revolve<E: Element>(element: E) -> E {
    if reduce_motion() {
        return element;
    }
    let timing = KeyframeTiming::new(TURN)
        .easing(Easing::Linear)
        .infinite()
        .frame_rate(30.0);
    let spec = MotionSpec::new(timing).values(MotionChannel::Rotate, [0.0, 360.0]);
    element.bind_motion(&motion().entering(spec))
}

/// Goes `way` points to the left without end, and rests before each time.
pub(crate) fn pass<E: Element>(element: E, way: f32) -> E {
    let time = HOLD + way / PACE;
    let timing = KeyframeTiming::new(time)
        .easing(Easing::Linear)
        .infinite()
        .frame_rate(60.0);
    let spec = MotionSpec::new(timing).track(
        MotionChannel::TranslateX,
        [
            Keyframe::at(0.0, 0.0),
            Keyframe::at(HOLD / time, 0.0),
            Keyframe::at(1.0, -way),
        ],
    );
    element.bind_motion(&motion().entering(spec))
}

/// Follows the `moves` once, evenly spread over `time_ms`, and stays where they end.
pub(crate) fn act<E: Element>(
    element: E,
    delay_ms: f32,
    time_ms: f32,
    moves: Vec<(MotionChannel, Vec<f32>)>,
) -> E {
    let mut timing = KeyframeTiming::new(time_ms);
    timing.delay_ms = delay_ms;
    timing.easing = Easing::Linear;
    let spec = MotionSpec::new(timing);
    let spec = moves
        .into_iter()
        .fold(spec, |spec, (channel, values)| spec.values(channel, values));
    element.bind_motion(&motion().entering(spec))
}

/// Lands on something at once, stays, and fades away before `time_ms` are over.
pub(crate) fn stick<E: Element>(element: E, time_ms: f32) -> E {
    if reduce_motion() {
        return element;
    }
    let mut timing = KeyframeTiming::new(time_ms);
    timing.easing = Easing::EaseOut;
    let spec = MotionSpec::new(timing)
        .values(MotionChannel::Opacity, [1.0, 1.0, 1.0, 1.0, 0.0])
        .track(
            MotionChannel::Scale,
            [
                Keyframe::at(0.0, 0.5),
                Keyframe::at(0.04, 1.15),
                Keyframe::at(0.09, 1.0),
                Keyframe::at(1.0, 1.0),
            ],
        );
    element.bind_motion(&motion().entering(spec))
}

/// Something hit it `times` times, 220 ms apart, and moved it by `distance` points.
pub(crate) fn shake(element: &Motion, distance: f32, times: u8) {
    let mut timing = KeyframeTiming::new(220.0);
    timing.easing = Easing::EaseInOut;
    timing.iterations = Some(u32::from(times) + 1);
    let spec = MotionSpec::new(timing)
        .values(
            MotionChannel::TranslateX,
            [0.0, -1.0, 0.8, -0.5, 0.3, 0.0].map(|share| share * distance),
        )
        .values(
            MotionChannel::ScaleY,
            [1.0, 1.0 - 0.02 * distance, 1.0 + 0.01 * distance, 1.0],
        );
    element.play(spec);
}

fn enter<E: Element>(
    element: E,
    channel: MotionChannel,
    from: f32,
    to: f32,
    duration_ms: f32,
    delay_ms: f32,
) -> E {
    if reduce_motion() {
        return element;
    }
    let mut timing = KeyframeTiming::default();
    timing.duration_ms = duration_ms;
    timing.delay_ms = delay_ms;
    timing.easing = Easing::EaseOut;
    let spec = MotionSpec::new(timing)
        .values(MotionChannel::Opacity, [0.0, 1.0])
        .values(channel, [from, to]);
    element.bind_motion(&motion().entering(spec))
}

/// Lets what the next change moves or resizes glide there. Call it right before.
pub(crate) fn glide() {
    if !reduce_motion() {
        animate_layout(LayoutAnimation {
            create: None,
            update: Some(LayoutTransition::new(LayoutCurve::EaseOut, FAST)),
            delete: None,
        });
    }
}

/// Lets `element` spring to the size that the current change gives it.
pub(crate) fn stretch(element: ElementRef) {
    if !reduce_motion() {
        element.animate_layout(LayoutTransition::spring(Spring::new(DRAWER)));
    }
}

/// Lets style changes take `duration_ms`.
pub(crate) fn smooth<S: Styled>(element: S, duration_ms: f32) -> S {
    if reduce_motion() {
        element
    } else {
        element.transition().duration(duration_ms).ease_out()
    }
}

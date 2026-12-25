use nsh_base::theme;
use nsh_core::prelude::*;

use super::{motion, tokens};

/// How loud the microphone is, from 0 to 1. With a `threshold`, a line marks it.
pub(crate) fn meter(
    level: impl Fn() -> f32 + Copy + 'static,
    threshold: Option<Memo<f32>>,
) -> impl IntoElement {
    rail(level, tokens::success, motion::INSTANT)
        .role(AccessibilityRole::Image)
        .label("麦克风音量")
        .children(threshold.map(|threshold| {
            view()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(2.0))
                .left(move || relative(threshold.get()))
                .bg(|| tokens::named("foreground"))
        }))
}

/// How much of something is done, from 0 to 1.
pub(crate) fn progress(label: &'static str, done: impl Fn() -> f32 + Copy + 'static) -> View {
    rail(done, || theme().ring, motion::BASE)
        .role(AccessibilityRole::Progressbar)
        .label(label)
}

fn rail(
    level: impl Fn() -> f32 + Copy + 'static,
    color: impl Fn() -> AdaptiveColor + 'static,
    duration: f32,
) -> View {
    view()
        .h(px(10.0))
        .rounded_full()
        .overflow_hidden()
        .bg(|| tokens::named("well"))
        .shadow(tokens::sunken())
        .child(
            motion::smooth(view(), duration)
                .absolute()
                .inset_0()
                .rounded_full()
                .bg(color)
                // Slides in instead of growing, which needs no layout.
                .translate_x(move || relative(level().clamp(0.0, 1.0) - 1.0)),
        )
}

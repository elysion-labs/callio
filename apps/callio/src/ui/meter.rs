use nsh_core::prelude::*;

use super::{motion, tokens};

/// How loud the microphone is, from 0 to 1. With a `threshold`, a line marks it.
pub(crate) fn meter(
    level: impl Fn() -> f32 + Copy + 'static,
    threshold: Option<Memo<f32>>,
) -> impl IntoElement {
    view()
        .h(px(10.0))
        .rounded_full()
        .overflow_hidden()
        .bg(|| tokens::named("well"))
        .shadow(tokens::sunken())
        .role(AccessibilityRole::Image)
        .label("麦克风音量")
        .child(
            motion::smooth(view(), motion::INSTANT)
                .absolute()
                .inset_0()
                .rounded_full()
                .bg(tokens::success)
                // Slides in instead of growing, which needs no layout.
                .translate_x(move || relative(level().clamp(0.0, 1.0) - 1.0)),
        )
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

use nsh_base::theme;
use nsh_core::prelude::*;

use super::tokens::Corners;

use super::{Feel, Icon, feel, icon, motion, tokens};

/// A setting that is on or off, with what it does.
pub(crate) fn switch(
    shape: Icon,
    label: &'static str,
    explanation: &'static str,
    checked: impl Fn() -> bool + Copy + 'static,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    nsh_base::switch()
        .checked(checked)
        .on_change(move |next: &bool| {
            on_change(*next);
            feel(Feel::Switch);
        })
        .accessibility_label(label)
        .accessibility_hint(explanation)
        .flex_row_reverse()
        .items_center()
        .gap_3()
        .min_h(px(48.0))
        .corners(move || theme().radius)
        .focus_visible(tokens::focus_ring)
        .track_style(|s| {
            motion::smooth(
                s.w(px(46.0))
                    .h(px(28.0))
                    .p(px(3.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(|| tokens::named("well"))
                    .shadow(tokens::sunken())
                    .checked(|s| s.bg(move || theme().ring)),
                motion::FAST,
            )
        })
        .thumb_style(|s| {
            motion::smooth(
                s.size(px(22.0))
                    .rounded_full()
                    .bg(|| tokens::named("knob"))
                    .shadow(tokens::raised_knob())
                    .checked(|s| s.translate_x(px(18.0)).bg(|| tokens::named("knob-on"))),
                motion::FAST,
            )
        })
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_1()
                .child(icon(shape, 24.0))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(tokens::body(text(label)).font_weight(FontWeight::MEDIUM))
                        .child(text(explanation).text_xs().text_color(tokens::muted)),
                ),
        )
}

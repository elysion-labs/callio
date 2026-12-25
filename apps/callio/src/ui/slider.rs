use nsh_base::{SliderValue, theme};
use nsh_core::prelude::*;

use super::{Icon, icon, motion, tokens};

/// A value on a rail, with its name and what it is now above.
pub(crate) fn slider(
    shape: Icon,
    label: &'static str,
    (min, max, step): (u8, u8, u8),
    unit: &'static str,
    value: impl Fn() -> u8 + Copy + 'static,
    on_change: impl Fn(u8) + 'static,
) -> impl IntoElement {
    let thumb = 22.0;
    view()
        .gap_1p5()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(icon::label(shape, label))
                .child(
                    text(move || format!("{}{unit}", value()))
                        .text_sm()
                        .tabular_nums()
                        .text_color(tokens::muted),
                ),
        )
        .child(
            nsh_base::slider()
                .min(f64::from(min))
                .max(f64::from(max))
                .step(f64::from(step))
                .value(move || Some(SliderValue::Single(f64::from(value()))))
                .on_change(move |next: &SliderValue| {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "the limits are of this type"
                    )]
                    on_change(next.end().round() as u8);
                })
                .accessibility_label(label)
                .h(px(if is_desktop() { 28.0 } else { 44.0 }))
                .justify_center()
                .track_style(move |s| {
                    s.h(px(8.0))
                        .px(px(thumb / 2.0))
                        .rounded_full()
                        .bg(|| tokens::named("well"))
                        .shadow(tokens::sunken())
                })
                .indicator_style(|s| s.h_full())
                .range_style(move |s| {
                    s.ml(px(-thumb / 2.0))
                        .rounded_full()
                        .bg(move || theme().ring)
                })
                .thumb_class("focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring active:scale-110 motion-reduce:active:scale-100")
                .thumb_style(move |s| {
                    let s = s
                        .size(px(thumb))
                        .rounded_full()
                        .bg(move || theme().primary)
                        .shadow(tokens::raised_primary());
                    if reduce_motion() {
                        return s;
                    }
                    s.transition_transform()
                        .duration(motion::FAST)
                }),
        )
}

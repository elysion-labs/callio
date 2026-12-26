//! Things to choose from. They lie flat in one groove, so that they do not look like the
//! keys that do something, and only the chosen one stands out.

use nsh_base::{ButtonElement, theme};
use nsh_core::{Checked, prelude::*};

use super::tokens::Corners;

use super::{felt, motion, tokens};

const PADDING: f32 = 6.0;
const CORNERS: f32 = 16.0;

/// The groove. It shrinks to the room it gets, and what is in it scrolls.
pub(crate) fn tray(content: View) -> View {
    view()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .overflow_hidden()
        .corners(px(CORNERS))
        .bg(|| tokens::named("well"))
        .shadow(tokens::sunken())
        .child(
            scroll()
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .child(content.p(px(PADDING))),
        )
}

/// One of the things in a [`tray`]. While it is `heard`, small bars beside its drawing
/// say so.
pub(crate) fn tray_option(
    drawing: impl IntoElement,
    name: String,
    heard: impl Fn() -> bool + Copy + 'static,
    chosen: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let spoken = name.clone();
    let name = text(name)
        // A long name without spaces would else be as wide as it is.
        .w_full()
        .text_xs()
        .text_center()
        .number_of_lines(2)
        .text_color(move || {
            if chosen() {
                theme().foreground
            } else {
                tokens::muted()
            }
        });
    let bars = when(heard, || {
        let bars = [(8.0, 700.0), (12.0, 900.0), (6.0, 1_100.0)].map(|(height, time)| {
            let bar = view()
                .w(px(3.0))
                .h(px(height))
                .rounded_full()
                .bg(tokens::success);
            motion::sway(bar, time)
        });
        view()
            .absolute()
            .top(px(2.0))
            .left(relative(1.0))
            .ml_1()
            .flex_row()
            .h(px(12.0))
            .items_center()
            .gap_0p5()
            .children(bars)
    });
    let animated = !reduce_motion();
    // It comes forward when it is chosen.
    let drawing = motion::smooth(
        view().style_when(chosen, |s| s.scale(1.1)).child(drawing),
        motion::FAST,
    );
    let button = nsh_base::button()
        .on_press(felt(on_press))
        .role(AccessibilityRole::Radio)
        .accessibility_label(move || {
            let spoken = spoken.as_str();
            Some(if heard() {
                format!("{spoken}，正在出声").into()
            } else {
                SharedString::from(spoken.to_owned())
            })
        })
        .accessibility_state(move || AccessibilityState {
            checked: Some(if chosen() {
                Checked::True
            } else {
                Checked::False
            }),
            ..AccessibilityState::default()
        })
        .min_w(px(0.0))
        .items_center()
        .gap_1p5()
        .px_1()
        .py_3()
        .corners(px(CORNERS - PADDING))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .hover(move |s| {
            s.bg(move || {
                tokens::named(if chosen() {
                    "secondary-hover"
                } else {
                    "secondary"
                })
            })
        })
        .active(move |s| {
            if animated {
                s.scale(0.95)
            } else {
                s.opacity(0.7)
            }
        })
        .style_when(chosen, |s| {
            s.bg(move || theme().secondary).shadow(tokens::raised())
        })
        .child(view().child(drawing).child(bars))
        .child(name);
    motion::smooth(button, motion::FAST)
}

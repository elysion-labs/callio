//! Things to choose from. They lie flat in one groove, so that they do not look like the
//! keys that do something, and only the chosen one stands out.

use nsh_base::{ButtonElement, theme};
use nsh_core::{Checked, prelude::*};

use super::tokens::Corners;

use super::{felt, motion, tip::tip, tokens};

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

/// One of the things in a [`tray`]. Screen readers say whether it is `heard`.
pub(crate) fn tray_option(
    drawing: impl IntoElement,
    name: String,
    heard: impl Fn() -> bool + Copy + 'static,
    chosen: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let spoken = name.clone();
    let whole = SharedString::from(name);
    let name = text(whole.clone())
        // Else it is as wide as it needs.
        .w_full()
        .text_xs()
        .text_center()
        .number_of_lines(1)
        .text_color(move || {
            if chosen() {
                theme().foreground
            } else {
                tokens::muted()
            }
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
        .px_2p5()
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
        .when(is_desktop(), |b| b.tooltip(tip(whole)))
        .child(drawing)
        .child(name);
    motion::smooth(button, motion::FAST)
}

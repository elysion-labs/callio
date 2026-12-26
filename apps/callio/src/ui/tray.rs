//! Things to choose from. They lie flat in one groove, so that they do not look like the
//! keys that do something, and only the chosen one stands out.

use callio_client::Emoji;
use nsh_base::{ButtonElement, theme};
use nsh_core::{Checked, prelude::*};

use super::tokens::Corners;

use super::{art::emoji as emoji_drawing, felt, motion, tip::tip, tokens};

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
    option(drawing, chosen, on_press)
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
        .gap_1p5()
        .px_2p5()
        .py_3()
        .when(is_desktop(), |b| b.tooltip(tip(whole)))
        .child(name)
}

/// An emoji in a [`tray`], which fills its share of the row. A `held` one waits for whom
/// it is thrown at.
pub(crate) fn tray_emoji(
    emoji: Emoji,
    name: &'static str,
    shows_name: bool,
    held: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    option(emoji_face(emoji, name, shows_name), held, on_press)
        .flex_1()
        .justify_center()
        .accessibility_label(name)
        .when(is_desktop() && !shows_name, |b| b.tooltip(tip(name)))
}

/// What a [`tray_emoji`] shows, where nothing can be pressed.
pub(crate) fn tray_emoji_still(emoji: Emoji, name: &'static str, shows_name: bool) -> View {
    view()
        .flex_1()
        .min_w(px(0.0))
        .items_center()
        .justify_center()
        .child(emoji_face(emoji, name, shows_name))
}

fn emoji_face(emoji: Emoji, name: &'static str, shows_name: bool) -> View {
    view()
        .items_center()
        .gap_1()
        .child(emoji_drawing(emoji, 32.0))
        .when(shows_name, |v| {
            v.child(
                text(name)
                    .text_xs()
                    .number_of_lines(1)
                    .text_color(tokens::muted),
            )
        })
}

/// Lies flat until it is `chosen`.
fn option(
    drawing: impl IntoElement,
    chosen: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let animated = !reduce_motion();
    // It comes forward when it is chosen.
    let drawing = motion::smooth(
        view().style_when(chosen, |s| s.scale(1.1)).child(drawing),
        motion::FAST,
    );
    let button = nsh_base::button()
        .on_press(felt(on_press))
        .min_w(px(0.0))
        .items_center()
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
        .child(drawing);
    motion::smooth(button, motion::FAST)
}

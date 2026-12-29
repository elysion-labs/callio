use nsh_base::{hover_card, theme};
use nsh_core::{element::StyleRefinement, prelude::*};

use super::tokens::Corners;

use super::motion;

/// The whole of a small window without a frame. It is moved by any part of it.
pub(crate) fn bar() -> View {
    view()
        .flex_1()
        .flex_row()
        .items_center()
        .corners(px(18.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().popover)
        .text_color(move || theme().foreground)
        // Who leaves fades out where the bar may end already.
        .overflow_hidden()
        .window_drag(true)
}

/// Shows more about `trigger` while the pointer rests on it.
pub(crate) fn preview<E: IntoElement>(
    trigger: View,
    content: impl Fn() -> E + 'static,
) -> impl IntoElement {
    let animated = !reduce_motion();
    let hidden = move |s: StyleRefinement| {
        if animated { s.opacity(0.0) } else { s }
    };
    hover_card()
        .open_delay(200.0)
        .close_delay(200.0)
        .offset(px(8.0))
        .popup_style(move |s| {
            let s = s
                .bg(move || theme().popover)
                .text_color(move || theme().foreground)
                .corners(px(14.0))
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg();
            if animated {
                s.transition().duration(motion::FAST).ease_out()
            } else {
                s
            }
        })
        .popup_starting_style(hidden)
        .popup_ending_style(hidden)
        .trigger(trigger)
        .child(dynamic(move || Some(content())))
}

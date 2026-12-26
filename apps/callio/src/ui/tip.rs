use nsh_base::{TooltipElement, theme, tooltip};
use nsh_core::prelude::*;

use super::tokens::Corners;

use super::{motion, tokens};

/// What something without a name is, next to the pointer that rests on it. It covers what
/// is behind it.
pub(super) fn tip(name: impl IntoReactive<SharedString>) -> TooltipElement {
    let tip = tooltip()
        .px_2()
        .py_1()
        .corners(px(8.0))
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().input)
        .shadow_md()
        .child(tokens::body(text(name)).text_xs());
    if reduce_motion() {
        return tip;
    }
    tip.transition()
        .duration(motion::INSTANT)
        .ease_out()
        .starting_style(|s| s.opacity(0.0))
        .ending_style(|s| s.opacity(0.0))
}

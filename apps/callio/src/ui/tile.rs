use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;

use super::tokens::Corners;

use super::{Icon, felt, icon, motion, tokens};

/// A square card for a room or a person. `live` gives it the green edge.
pub(crate) fn tile(
    label: impl IntoReactive<SharedString>,
    live: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    base(on_press)
        .accessibility_label(label.into_reactive().map(Some))
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .shadow(tokens::lit())
        .hover(|s| s.bg(|| tokens::named("card-hover")))
        .style_when(live, |s| {
            s.border_color(tokens::success)
                .outline(px(1.0))
                .outline_color(tokens::success)
        })
}

/// Lights up a card while something is held over it.
pub(crate) fn aimed(tile: ButtonElement, at: impl Fn() -> bool + 'static) -> ButtonElement {
    tile.style_when(at, |s| s.bg(|| tokens::named("secondary-hover")))
}

/// A place where another card can come.
pub(crate) fn plain_tile(
    shape: Icon,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    base(on_press)
        .items_center()
        .justify_center()
        .gap_2()
        .border_dashed()
        .border_color(|| tokens::named("dashed"))
        .text_color(tokens::muted)
        .hover(|s| s.bg(move || theme().card))
        .child(icon(shape, 36.0))
        .child(tokens::body(text(label)).text_center())
}

fn base(on_press: impl Fn() + 'static) -> ButtonElement {
    let tile = nsh_base::button()
        .on_press(felt(on_press))
        .aspect_square()
        .min_w(px(0.0))
        .p(px(13.0))
        .corners(px(18.0))
        .border_1()
        .focus_visible(tokens::focus_ring);
    if reduce_motion() {
        tile.active(|s| s.bg(|| tokens::named("secondary-pressed")))
    } else {
        motion::smooth(tile, motion::FAST)
            .active(|s| s.bg(|| tokens::named("secondary-pressed")).scale(0.97))
    }
}

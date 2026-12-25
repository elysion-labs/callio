use nsh_base::theme;
use nsh_core::{LiveRegion, prelude::*};

use super::tokens::Corners;

use super::{Icon, icon, motion, tokens};

/// A short message over the lower part of the page, which goes by itself.
pub(crate) fn toast(
    shape: Icon,
    message: SharedString,
    leaving: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    let message = view()
        .max_w(relative(0.92))
        .flex_row()
        .items_center()
        .gap_1p5()
        .px_4()
        .py_2()
        .corners(move || theme().radius)
        .border_1()
        .border_color(|| tokens::named("dashed"))
        .bg(move || theme().secondary)
        .accessibility_live_region(|| LiveRegion::Polite)
        .child(icon(shape, 22.0))
        .child(text(message).flex_shrink(1.0).text_sm());
    motion::smooth(
        view()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(112.0))
            .items_center()
            .pointer_events(PointerEvents::None),
        motion::FAST,
    )
    .style_when(leaving, |s| s.opacity(0.0))
    .child(motion::rise(message, 8.0, motion::BASE))
}

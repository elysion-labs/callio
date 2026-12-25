use nsh_base::theme;
use nsh_core::{LiveRegion, prelude::*};

use super::tokens::Corners;

use super::{Icon, icon, motion, spinner};

/// How serious a notice is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Something goes on and will end by itself.
    Progress,
    /// Something works badly.
    Warning,
}

/// A line about the state of things, which screen readers announce.
pub(crate) fn notice(tone: Tone, message: impl IntoReactive<SharedString>) -> impl IntoElement {
    let row = view()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .corners(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().muted)
        .text_color(move || theme().foreground)
        .accessibility_live_region(|| LiveRegion::Polite)
        .child(match tone {
            Tone::Progress => spinner().into_element(),
            Tone::Warning => icon(Icon::Warning, 24.0).into_element(),
        })
        .child(text(message).flex_1().min_w(px(0.0)).text_sm());
    motion::rise(row, 4.0, motion::BASE)
}

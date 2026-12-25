use nsh_base::theme;
use nsh_core::prelude::*;

use super::{motion, tokens};

/// What a button means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    /// The one main action of a page.
    Primary,
    /// Any other action.
    Secondary,
    /// Ends something.
    Danger,
}

impl Variant {
    fn background(self) -> AdaptiveColor {
        match self {
            Self::Primary => theme().primary,
            Self::Secondary => theme().secondary,
            Self::Danger => theme().destructive,
        }
    }

    fn foreground(self) -> AdaptiveColor {
        match self {
            Self::Primary => theme().primary_foreground,
            Self::Secondary => theme().secondary_foreground,
            Self::Danger => tokens::destructive_foreground(),
        }
    }
}

/// A button with a text.
pub(crate) fn button(
    variant: Variant,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    content_button(variant, [text(label).into_element()], on_press)
}

/// A button with an icon and a text, which must name it.
pub(crate) fn content_button(
    variant: Variant,
    content: impl IntoIterator<Item = AnyElement>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let button = nsh_base::button()
        .on_press(on_press)
        .min_h(tokens::control_height())
        .px_4()
        .py_2()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded(move || theme().radius)
        .bg(move || variant.background())
        .text_color(move || variant.foreground())
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(move || variant.background().opacity(0.88)))
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(2.0))
                .outline_color(move || theme().ring)
        })
        .disabled_style(|s| s.opacity(0.5))
        .children(content);
    let button = tokens::body(button);
    if reduce_motion() {
        button.active(move |s| s.bg(move || variant.background().opacity(0.76)))
    } else {
        button
            .transition()
            .duration(motion::INSTANT)
            .ease_out()
            .active(move |s| {
                s.bg(move || variant.background().opacity(0.76))
                    .scale(0.97)
                    .duration(motion::FAST)
            })
    }
}

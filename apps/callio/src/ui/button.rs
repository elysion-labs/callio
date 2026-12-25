use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;

use super::{motion, tokens};

/// What a button means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    /// The one main action of a page.
    Primary,
    /// Any other action.
    Secondary,
    /// Ends or destroys something.
    Danger,
}

/// How large a button with only an icon is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonSize {
    /// Beside a title or in the bar of a running call.
    Small,
    /// The controls of a room.
    Large,
}

/// A button with a text.
pub(crate) fn button(
    variant: Variant,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    content_button(variant, [text(label).into_element()], on_press)
}

/// A button with an icon and a text, which must name it.
pub(crate) fn content_button(
    variant: Variant,
    content: impl IntoIterator<Item = AnyElement>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let button = key(variant, 0.97, on_press)
        .min_h(tokens::control_height())
        .px_4()
        .py_2()
        .flex_row()
        .gap_1p5()
        .rounded(move || theme().radius)
        .font_weight(FontWeight::MEDIUM)
        .children(content);
    tokens::body(button)
}

/// A small action that should not draw the eye.
pub(crate) fn quiet_button(label: &'static str, on_press: impl Fn() + 'static) -> ButtonElement {
    nsh_base::button()
        .on_press(on_press)
        .self_center()
        .min_h(px(if is_desktop() { 28.0 } else { 44.0 }))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .focus_visible(tokens::focus_ring)
        .hover(|s| s.bg(|| tokens::named("secondary-hover")))
        .active(|s| s.opacity(0.7))
        .child(text(label).text_sm().text_color(tokens::muted))
}

/// A square button with only an icon. `off` marks something that is switched off.
pub(crate) fn icon_button(
    size: ButtonSize,
    label: impl IntoReactive<SharedString>,
    content: impl IntoElement,
    off: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let label = label.into_reactive();
    let (side, radius) = match size {
        ButtonSize::Small => (44.0, 12.0),
        ButtonSize::Large => (56.0, 16.0),
    };
    key(Variant::Secondary, 0.94, on_press)
        .size(px(side))
        .flex_shrink_0()
        .rounded(px(radius))
        .style_when(off, |s| s.bg(|| tokens::named("secondary-off")))
        .accessibility_label(label.clone().map(Some))
        .when(is_desktop(), |b| b.tooltip(text(label)))
        .child(content)
}

/// The look and feel that all buttons share.
fn key(variant: Variant, scale: f32, on_press: impl Fn() + 'static) -> ButtonElement {
    let primary = variant == Variant::Primary;
    let name = move |state: &str| {
        let base = if primary { "primary" } else { "secondary" };
        tokens::named(&format!("{base}{state}"))
    };
    let button = nsh_base::button()
        .on_press(on_press)
        .items_center()
        .justify_center()
        .bg(move || name(""))
        .text_color(move || match variant {
            Variant::Primary => theme().primary_foreground,
            Variant::Secondary => theme().secondary_foreground,
            Variant::Danger => theme().destructive,
        })
        .shadow(if primary {
            tokens::raised_primary()
        } else {
            tokens::raised()
        })
        .hover(move |s| s.bg(move || name("-hover")))
        .focus_visible(tokens::focus_ring)
        .disabled_style(|s| s.opacity(0.5))
        .active(move |s| {
            let s = s.bg(move || name("-pressed")).shadow(tokens::pressed());
            if reduce_motion() { s } else { s.scale(scale) }
        });
    motion::smooth(button, motion::FAST)
}

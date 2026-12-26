use callio_client::Emoji;
use nsh_base::{ButtonElement, theme};
use nsh_core::{Checked, prelude::*};

use super::tokens::Corners;

use super::icon::{chevron_right, icon_of, label_of};
use super::{Icon, emoji as emoji_drawing, felt, label, motion, tokens};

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
        .py_1p5()
        .flex_row()
        .gap_1p5()
        .corners(move || theme().radius)
        .font_weight(FontWeight::MEDIUM)
        .children(content);
    tokens::body(button)
}

/// An action as a line of a list, which opens something.
pub(crate) fn list_action(
    shape: Icon,
    variant: Variant,
    name: &'static str,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    line(variant, name, label(shape, name), on_press)
}

/// A [`list_action`] whose icon and text follow the state it changes.
pub(crate) fn list_action_of(
    shape: impl Fn() -> Icon + 'static,
    name: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let name = name.into_reactive();
    let content = label_of(icon_of(shape, 24.0), name.clone());
    line(Variant::Secondary, name, content, on_press)
}

/// Someone as a line of a list, which opens what can be done about them.
pub(crate) fn person_action(
    picture: View,
    name: String,
    about: String,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let spoken = format!("{name}，{about}");
    let content = person_line(picture, name, about).flex_1().min_w(px(0.0));
    line(Variant::Secondary, spoken, content, on_press)
}

/// Someone as a line of a list.
pub(crate) fn person_line(picture: View, name: String, about: String) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .min_h(px(52.0))
        .child(picture)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    tokens::body(text(name))
                        .font_weight(FontWeight::MEDIUM)
                        .number_of_lines(1),
                )
                .child(text(about).text_xs().text_color(tokens::muted)),
        )
}

/// A line of a list that does something, with an arrow at its end.
fn line(
    variant: Variant,
    name: impl IntoReactive<SharedString>,
    content: View,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let button = nsh_base::button()
        .on_press(felt(on_press))
        .accessibility_label(name.into_reactive().map(Some))
        .flex_row()
        .items_center()
        .justify_between()
        .min_h(px(44.0))
        // The wash reaches past the text, which lines up with what is around it.
        .mx(px(-8.0))
        .px(px(8.0))
        .corners(move || theme().radius)
        .text_color(move || match variant {
            Variant::Danger => theme().destructive,
            Variant::Primary | Variant::Secondary => theme().foreground,
        })
        .focus_visible(tokens::focus_ring)
        .hover(|s| s.bg(|| tokens::named("secondary-hover")))
        .active(|s| s.opacity(0.7))
        .child(content)
        .child(view().text_color(tokens::muted).child(chevron_right()));
    motion::smooth(button, motion::INSTANT)
}

/// A small action that should not draw the eye.
pub(crate) fn quiet_button(label: &'static str, on_press: impl Fn() + 'static) -> ButtonElement {
    nsh_base::button()
        .on_press(felt(on_press))
        .self_center()
        .min_h(px(if is_desktop() { 28.0 } else { 44.0 }))
        .px_3()
        .items_center()
        .justify_center()
        .corners(move || theme().radius)
        .focus_visible(tokens::focus_ring)
        .hover(|s| s.bg(|| tokens::named("secondary-hover")))
        .active(|s| s.opacity(0.7))
        .child(text(label).text_sm().text_color(tokens::muted))
}

/// A square button with only an icon. `off` marks something that is switched off.
pub(crate) fn icon_button(
    label: impl IntoReactive<SharedString>,
    content: impl IntoElement,
    off: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let label = label.into_reactive();
    key(Variant::Secondary, 0.94, on_press)
        .size(px(44.0))
        .flex_shrink_0()
        .corners(move || theme().radius)
        .style_when(off, |s| s.bg(|| tokens::named("secondary-off")))
        .accessibility_label(label.clone().map(Some))
        .when(is_desktop(), |b| b.tooltip(text(label)))
        .child(content)
}

/// One of a board of keys, as wide as its share of the row. `live` lights it up.
pub(crate) fn pad(
    drawing: impl IntoElement,
    name: &'static str,
    live: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    key(Variant::Secondary, 0.94, on_press)
        .flex_1()
        .min_w(px(0.0))
        .py_3()
        .gap_1()
        .corners(px(14.0))
        .style_when(live, |s| s.outline(px(2.0)).outline_color(tokens::success))
        .child(drawing)
        .child(text(name).text_xs().number_of_lines(1))
}

/// One of a few things to choose from, with something `about` it. A ring marks the chosen
/// one.
pub(crate) fn option_pad(
    drawing: impl IntoElement,
    name: String,
    about: impl IntoElement,
    chosen: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    key(Variant::Secondary, 0.97, on_press)
        .min_w(px(0.0))
        .px_2()
        .py_3()
        .gap_1()
        .corners(px(14.0))
        .role(AccessibilityRole::Radio)
        .accessibility_state(move || AccessibilityState {
            checked: Some(if chosen() {
                Checked::True
            } else {
                Checked::False
            }),
            ..AccessibilityState::default()
        })
        .style_when(chosen, |s| {
            s.outline(px(2.0)).outline_color(move || theme().ring)
        })
        .child(drawing)
        .child(text(name).text_xs().text_center().number_of_lines(2))
        .child(about)
}

/// One of a board of emoji. A `held` one waits for whom it is thrown at.
pub(crate) fn emoji_key(
    emoji: Emoji,
    name: &'static str,
    shows_name: bool,
    held: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    key(Variant::Secondary, 0.9, on_press)
        .h(px(if shows_name { 62.0 } else { 45.0 }))
        .corners(px(12.0))
        .accessibility_label(name)
        .style_when(held, |s| s.bg(|| tokens::named("secondary-off")))
        .child(emoji_drawing(emoji, if shows_name { 32.0 } else { 28.0 }))
        .when(shows_name, |b| {
            b.child(text(name).text_xs().number_of_lines(1))
        })
        .when(is_desktop() && !shows_name, |b| b.tooltip(text(name)))
}

/// An icon beside a title, with no key around it. At an `edge`, it lines up with the
/// content below.
pub(crate) fn bare_button(
    edge: Edge,
    label: &'static str,
    content: impl IntoElement,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let side = if is_desktop() { 36.0 } else { 44.0 };
    // The drawing is about 20 wide.
    let overhang = px((20.0 - side) / 2.0);
    let button = nsh_base::button()
        .on_press(felt(on_press))
        .size(px(side))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .corners(move || theme().radius)
        .text_color(tokens::muted)
        .focus_visible(tokens::focus_ring)
        .hover(|s| {
            s.bg(|| tokens::named("secondary-hover"))
                .text_color(move || theme().foreground)
        })
        .active(|s| s.opacity(0.6))
        .accessibility_label(label)
        .when(is_desktop(), |b| b.tooltip(text(label)))
        .child(content);
    let button = match edge {
        Edge::None => button,
        Edge::Left => button.ml(overhang),
        Edge::Right => button.mr(overhang),
    };
    motion::smooth(button, motion::INSTANT)
}

/// Where a [`bare_button`] stands in its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    /// Between others.
    None,
    Left,
    Right,
}

/// The look and feel that all buttons share.
fn key(variant: Variant, scale: f32, on_press: impl Fn() + 'static) -> ButtonElement {
    let primary = variant == Variant::Primary;
    let name = move |state: &str| {
        let base = if primary { "primary" } else { "secondary" };
        tokens::named(&format!("{base}{state}"))
    };
    let button = nsh_base::button()
        .on_press(felt(on_press))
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

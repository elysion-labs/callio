//! Sizes, surfaces and the colors that `theme.json` adds to the usual ones.

use nsh_base::theme;
use nsh_core::{Color, element::StyleRefinement, prelude::*};

/// Height of buttons, fields and selects.
pub(super) fn control_height() -> Points {
    px(if is_desktop() { 36.0 } else { 44.0 })
}

/// The shape of everything that is not a circle.
pub(crate) trait Corners: Styled {
    /// Corners that ease into the edges, without the visible joint of a quarter circle.
    fn corners(self, radius: impl IntoReactive<Length>) -> Self {
        self.rounded(radius).border_curve(BorderCurve::Continuous)
    }
}

impl<S: Styled> Corners for S {}

/// Text of controls and rows.
pub(crate) fn body<S: Styled>(element: S) -> S {
    if is_desktop() {
        element.text_sm()
    } else {
        element.text_base()
    }
}

/// The title of a page or a dialog.
pub(crate) fn heading(title: impl IntoReactive<SharedString>) -> Text {
    as_heading(text(title)).text_xl()
}

/// Looks and reads like a heading, in the size of the text.
pub(super) fn as_heading(title: Text) -> Text {
    title
        .font_weight(FontWeight::SEMIBOLD)
        .role(AccessibilityRole::Header)
}

/// An explanation in quiet text.
pub(crate) fn hint(message: impl IntoReactive<SharedString>) -> Text {
    text(message)
        .text_sm()
        .text_color(move || theme().muted_foreground)
}

/// Marks the one line of a list where the user is.
pub(crate) fn tag(name: &'static str) -> View {
    view()
        .px_2()
        .py_0p5()
        .rounded_full()
        .border_1()
        .border_color(|| success().opacity(0.4))
        .bg(|| success().opacity(0.16))
        .child(
            text(name)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(success),
        )
}

/// Less important than the text around it.
pub(crate) fn muted() -> AdaptiveColor {
    theme().muted_foreground
}

/// Someone speaks, or this is where the user is.
pub(crate) fn success() -> AdaptiveColor {
    named("success")
}

/// Something works badly.
pub(crate) fn warning() -> AdaptiveColor {
    named("warning")
}

pub(super) fn named(name: &str) -> AdaptiveColor {
    let theme = theme();
    theme.color(name).unwrap_or(theme.foreground)
}

fn layer(name: &str, y: f32, blur: f32, spread: f32, inset: bool) -> BoxShadow {
    BoxShadow {
        offset_y: px(y),
        blur: px(blur),
        spread: px(spread),
        color: Color::from(color(named(name))),
        inset,
        ..BoxShadow::default()
    }
}

/// A key that stands out: light on its upper edge, dark on the lower one.
pub(super) fn raised() -> [BoxShadow; 4] {
    [
        layer("edge", 0.0, 0.0, 1.0, false),
        layer("gap", 0.0, 0.0, 3.0, false),
        layer("edge-light", 1.0, 0.4, 0.0, true),
        layer("edge-dark", -1.0, 0.4, 0.0, true),
    ]
}

/// The same key held down.
pub(super) fn pressed() -> [BoxShadow; 4] {
    [
        layer("edge", 0.0, 0.0, 1.0, false),
        layer("gap", 0.0, 0.0, 3.0, false),
        layer("sunken", 2.0, 4.0, 0.0, true),
        layer("edge-dark", -1.0, 0.4, 0.0, true),
    ]
}

/// The bright key of a page's main action.
pub(super) fn raised_primary() -> [BoxShadow; 4] {
    [
        layer("primary-glow", 0.0, 14.0, 0.0, false),
        layer("gap", 0.0, 0.0, 2.0, false),
        layer("primary-hover", 1.0, 0.4, 0.0, true),
        layer("edge-dark", -1.0, 0.4, 0.0, true),
    ]
}

/// The knob of a switch.
pub(super) fn raised_knob() -> [BoxShadow; 2] {
    [
        layer("sunken", 1.0, 2.0, 0.0, false),
        layer("edge-light", 1.0, 0.4, 0.0, true),
    ]
}

/// A groove that holds something.
pub(super) fn sunken() -> [BoxShadow; 2] {
    [
        layer("edge", 0.0, 0.0, 1.0, false),
        layer("sunken", 1.0, 2.0, 0.0, true),
    ]
}

/// The light on the upper edge of a tile or a dialog.
pub(super) fn lit() -> [BoxShadow; 1] {
    [layer("edge", 1.0, 0.4, 0.0, true)]
}

/// The ring around the focused control.
pub(super) fn focus_ring(style: StyleRefinement) -> StyleRefinement {
    style
        .outline(px(2.0))
        .outline_offset(px(2.0))
        .outline_color(move || theme().ring)
}

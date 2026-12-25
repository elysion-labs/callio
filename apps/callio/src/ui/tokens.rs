//! Sizes and the colors that `theme.json` adds to the usual ones.

use nsh_base::theme;
use nsh_core::prelude::*;

/// Height of buttons, fields and selects.
pub(super) fn control_height() -> Points {
    px(if is_desktop() { 36.0 } else { 48.0 })
}

/// Text of controls and rows.
pub(super) fn body<S: Styled>(element: S) -> S {
    if is_desktop() {
        element.text_sm()
    } else {
        element.text_base()
    }
}

/// Someone speaks.
pub(super) fn success() -> AdaptiveColor {
    named("success")
}

/// Something works badly.
pub(super) fn warning() -> AdaptiveColor {
    named("warning")
}

/// Text on the destructive color.
pub(super) fn destructive_foreground() -> AdaptiveColor {
    named("destructive-foreground")
}

fn named(name: &str) -> AdaptiveColor {
    let theme = theme();
    theme.color(name).unwrap_or(theme.foreground)
}

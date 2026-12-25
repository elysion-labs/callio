use nsh_base::{Input, input, theme};
use nsh_core::prelude::*;

use super::{motion, tokens};

/// A text field under its label.
pub(crate) fn field(
    label: &'static str,
    placeholder: &'static str,
    value: Signal<String>,
    adjust: impl FnOnce(Input) -> Input,
) -> impl IntoElement {
    let input = input()
        // The system keeps the text. Writing it back on every key mixes up fast typing.
        .default_value(value.get_untracked())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .placeholder(placeholder)
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().primary))
        .label(label)
        .auto_capitalize(AutoCapitalize::None)
        .auto_correct(false)
        .min_h(tokens::control_height())
        .px_3()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .bg(move || theme().card)
        .text_color(move || theme().foreground)
        .when(!reduce_motion(), |s| {
            s.transition_colors().duration(motion::INSTANT)
        })
        .focus(|s| {
            s.border_color(move || theme().ring)
                .outline(px(1.0))
                .outline_color(move || theme().ring)
        });
    view()
        .gap_1()
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .accessibility_elements_hidden(true),
        )
        .child(adjust(tokens::body(input)))
}

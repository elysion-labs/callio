use nsh_base::{Input, input, theme};
use nsh_core::{LiveRegion, prelude::*};

use super::tokens::Corners;

use super::{Icon, icon, motion, tokens};

/// A text field under its label, with what is wrong below it.
pub(crate) fn field(
    shape: Icon,
    label: &'static str,
    placeholder: &'static str,
    value: Signal<String>,
    problem: impl Fn() -> Option<SharedString> + Copy + 'static,
    adjust: impl FnOnce(Input) -> Input,
) -> View {
    let input = plain_field(label, placeholder, value, move || problem().is_some());
    view()
        .gap_1p5()
        .child(icon::label(shape, label))
        .child(adjust(input))
        .child(error(problem))
}

/// What is wrong, once something is.
pub(crate) fn error(
    problem: impl Fn() -> Option<SharedString> + Copy + 'static,
) -> impl IntoElement {
    when(
        move || problem().is_some(),
        move || {
            let row = view()
                .flex_row()
                .items_center()
                .gap_1()
                .accessibility_live_region(|| LiveRegion::Polite)
                .child(icon(Icon::Alert, 20.0))
                .child(
                    text(move || problem().unwrap_or_default())
                        .flex_1()
                        .min_w(px(0.0))
                        .text_sm()
                        .text_color(move || theme().destructive),
                );
            motion::rise(row, 4.0, motion::BASE)
        },
    )
}

/// A text field alone. `label` names it for screen readers.
pub(crate) fn plain_field(
    label: &'static str,
    placeholder: &'static str,
    value: Signal<String>,
    wrong: impl Fn() -> bool + 'static,
) -> Input {
    let input = input()
        // The system keeps the text. Writing it back on every key mixes up fast typing.
        .default_value(value.get_untracked())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .placeholder(placeholder)
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().ring))
        .label(label)
        .auto_capitalize(AutoCapitalize::None)
        .auto_correct(false)
        .min_h(tokens::control_height())
        .px_3()
        .corners(move || theme().radius)
        .border_1()
        .border_color(move || {
            if wrong() {
                theme().destructive
            } else {
                theme().input
            }
        })
        .bg(|| tokens::named("well"))
        .text_color(move || theme().foreground)
        .when(!reduce_motion(), |s| {
            s.transition_colors().duration(motion::INSTANT)
        })
        .focus(|s| {
            s.border_color(move || theme().ring)
                .outline(px(1.0))
                .outline_color(move || theme().ring)
        });
    tokens::body(input)
}

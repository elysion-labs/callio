use std::sync::atomic::{AtomicU64, Ordering};

use nsh_base::{Input, input, theme};
use nsh_core::{LiveRegion, prelude::*};

use super::tokens::Corners;

use super::{Icon, icon, icon::spinner, motion, tokens};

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
        .child(distinct(adjust(input)))
        .child(error(problem))
}

/// Keeps what `dynamic` makes again apart from what was there: NSH would go on with the
/// last input, which has its first text already and would show that in the next field.
fn distinct(input: Input) -> impl IntoElement {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let input = stored(Some(input.into_element()));
    each(
        move || vec![number],
        |number| *number,
        move |_, _| input.replace(None),
    )
}

/// A text made for the user to pass on, or a spinner until there is one.
pub(crate) fn copyable(content: impl Fn() -> Option<String> + 'static) -> View {
    view()
        .min_h(px(48.0))
        .px_3()
        .py_2()
        .justify_center()
        .corners(move || theme().radius)
        .bg(move || theme().muted)
        .child(dynamic(move || match content() {
            Some(content) => text(content).text_sm().selectable(true).into_element(),
            None => spinner().into_element(),
        }))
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

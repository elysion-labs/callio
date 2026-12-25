use nsh_base::{tab, tabs, theme};
use nsh_core::{geometry::Axis, prelude::*};

use super::tokens::Corners;

use super::{Feel, feel, motion, tokens};

/// A choice between a few options that all show. One raised key slides to the
/// chosen one.
pub(crate) fn segments<T: Copy + PartialEq + 'static>(
    label: &'static str,
    options: impl IntoIterator<Item = (T, &'static str)>,
    value: impl Fn() -> T + Copy + 'static,
    on_change: impl Fn(T) + Copy + 'static,
) -> impl IntoElement {
    let options = options.into_iter().map(move |(option, name)| {
        let selected = move || value() == option;
        tab()
            .selected(selected)
            .on_press(move |_: &()| {
                if value() != option {
                    on_change(option);
                    feel(Feel::Choice);
                }
            })
            .flex_1()
            // The whole height of the groove can be pressed.
            .min_h(tokens::control_height())
            .items_center()
            .justify_center()
            .px_1p5()
            .corners(px(9.0))
            .focus_visible(tokens::focus_ring)
            .child(
                text(name)
                    .text_sm()
                    .number_of_lines(1)
                    .font_weight(FontWeight::MEDIUM)
                    .when(!reduce_motion(), |t| {
                        t.transition_colors().duration(motion::FAST)
                    })
                    .text_color(move || {
                        if selected() {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    }),
            )
    });
    tabs()
        .orientation(Axis::Horizontal)
        .accessibility_label(label)
        .flex_row()
        .gap_0p5()
        .px(px(3.0))
        .corners(move || theme().radius)
        .bg(|| tokens::named("well"))
        .shadow(tokens::sunken())
        .indicator_style(|s| {
            s.top(px(3.0))
                .bottom(px(3.0))
                .corners(px(9.0))
                .bg(move || theme().secondary)
                .shadow(tokens::raised())
        })
        .children(options)
}

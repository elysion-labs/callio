use nsh_base::{MenuEvent, MenuPresentation, menu, menu_item, theme};
use nsh_core::prelude::*;

use super::tokens::Corners;

use super::{Feel, Icon, feel, icon, motion, tokens};

/// One thing to choose in a [`menu_key`].
pub(crate) struct Choice {
    pub(crate) icon: Icon,
    pub(crate) name: &'static str,
    pub(crate) on_choose: Box<dyn Fn()>,
}

/// An [`icon_button`](super::icon_button) that opens a short menu above itself, at a
/// `distance`.
pub(crate) fn menu_key(
    label: &'static str,
    content: impl IntoElement,
    side: impl Fn() -> Points + 'static,
    distance: impl Fn() -> Points + 'static,
    choices: impl IntoIterator<Item = Choice>,
) -> impl IntoElement {
    let animated = !reduce_motion();
    let trigger = view()
        .size(side)
        .items_center()
        .justify_center()
        .corners(move || theme().radius)
        .bg(move || theme().secondary)
        .shadow(tokens::raised())
        .hover(|s| s.bg(|| tokens::named("secondary-hover")))
        .active(move |s| {
            let s = s
                .bg(|| tokens::named("secondary-pressed"))
                .shadow(tokens::pressed());
            if animated { s.scale(0.94) } else { s }
        })
        .focus_visible(tokens::focus_ring)
        .label(label)
        .map(|v| motion::smooth(v, motion::FAST))
        .child(content);
    menu()
        .placement(Placement::Top)
        .align(Align::End)
        .offset(distance)
        .margin(px(8.0))
        // Beside its button on phones too, for so few choices.
        .presentation(MenuPresentation::Popover)
        .on_open_change(|event: &MenuEvent| {
            if let MenuEvent::OpenChange(true, _) = event {
                feel(Feel::Switch);
            }
        })
        .popup_style(move |s| {
            let s = s
                .min_w(px(if is_desktop() { 148.0 } else { 164.0 }))
                .p_1()
                .bg(move || theme().popover)
                .corners(px(14.0))
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg();
            if animated {
                s.transition().duration(motion::FAST).ease_out()
            } else {
                s
            }
        })
        .popup_starting_style(move |s| if animated { hidden(s) } else { s })
        .popup_ending_style(move |s| if animated { hidden(s) } else { s })
        .trigger(trigger)
        .children(choices.into_iter().map(item))
}

fn item(choice: Choice) -> impl IntoElement {
    let Choice {
        icon: shape,
        name,
        on_choose,
    } = choice;
    menu_item()
        .on_select(move || {
            feel(Feel::Switch);
            on_choose();
        })
        .flex_row()
        .items_center()
        .gap_2()
        .min_h(tokens::control_height())
        .px_2()
        .corners(px(10.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .active(|s| s.bg(move || theme().accent))
        .child(icon(shape, 24.0))
        .child(tokens::body(text(name)).font_weight(FontWeight::MEDIUM))
}

fn hidden<S: Styled>(style: S) -> S {
    style.opacity(0.0).translate_y(px(4.0))
}

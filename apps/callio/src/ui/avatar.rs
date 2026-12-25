use nsh_base::theme;
use nsh_core::{element::ImageSrc, prelude::*};

use super::{Icon, icon, motion, tokens};

/// Someone's picture, or the first letter of their name.
pub(crate) fn avatar(
    side: f32,
    name: impl Fn() -> String + Copy + 'static,
    picture: impl Fn() -> Option<ImageSrc> + 'static,
) -> View {
    view()
        .size(px(side))
        .flex_shrink_0()
        .rounded_full()
        .bg(move || theme().secondary)
        .shadow(tokens::raised())
        // The name stands beside it.
        .accessibility_elements_hidden(true)
        .child(
            nsh_base::avatar()
                .src(picture)
                .size_full()
                .rounded_full()
                .overflow_hidden()
                .image_style(|s| s.size_full().rounded_full())
                .fallback_style(|s| s.items_center().justify_center())
                .fallback(
                    text(move || initial(&name()))
                        .text_size(px(side * 0.4))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().secondary_foreground),
                ),
        )
}

/// The user's own picture. A press anywhere on it changes it.
pub(crate) fn editable_avatar(
    side: f32,
    name: impl Fn() -> String + Copy + 'static,
    picture: impl Fn() -> Option<ImageSrc> + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let (badge, shape) = if side < 80.0 {
        (26.0, 18.0)
    } else {
        (36.0, 24.0)
    };
    let button = nsh_base::button()
        .on_press(on_press)
        .accessibility_label("更换头像")
        .self_center()
        .size(px(side))
        .rounded_full()
        .focus_visible(tokens::focus_ring)
        .active(|s| {
            if reduce_motion() {
                s.opacity(0.8)
            } else {
                s.scale(0.96)
            }
        })
        .child(avatar(side, name, picture))
        .child(
            view()
                .absolute()
                .right(px(-4.0))
                .bottom(px(-4.0))
                .size(px(badge))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(move || theme().secondary)
                .shadow(tokens::raised())
                .child(icon(Icon::Picture, shape)),
        );
    motion::smooth(button, motion::FAST)
}

/// The first few of several people, overlapping.
pub(crate) fn avatars(
    people: impl Fn() -> Vec<(u32, String, Option<ImageSrc>)> + Copy + 'static,
) -> impl IntoElement {
    view().flex_row().h(px(28.0)).pr_2().child(each(
        people,
        |(id, _, _)| *id,
        |person, _| {
            avatar(
                28.0,
                move || person.with(|(_, name, _)| name.clone()),
                move || person.with(|(_, _, picture)| picture.clone()),
            )
            .mr(px(-7.0))
        },
    ))
}

fn initial(name: &str) -> String {
    name.chars().take(1).flat_map(char::to_uppercase).collect()
}

use nsh_base::{ButtonElement, theme};
use nsh_core::{element::ImageSrc, prelude::*};

use super::{Icon, felt, icon, motion, tokens};

/// Someone's picture over the first letter of their name.
///
/// `nsh_base::avatar` keeps a picture transparent until it has loaded and fades it in.
/// On Android a picture that was not in memory yet could stay invisible that way, so
/// this one is opaque from the start and covers the letter once it is there.
pub(crate) fn avatar(
    side: f32,
    name: impl Fn() -> String + Copy + 'static,
    picture: impl Fn() -> Option<ImageSrc> + 'static,
) -> View {
    let picture = computed(picture);
    view()
        .size(px(side))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(move || theme().secondary)
        .shadow(tokens::raised())
        // The name stands beside it.
        .accessibility_elements_hidden(true)
        .child(
            text(move || initial(&name()))
                .text_size(px(side * 0.4))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
        .child(dynamic(move || {
            picture.get().map(|source| {
                image(source)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded_full()
                    .fade_duration(0.0)
            })
        }))
}

/// Puts the green edge around an [`avatar`] while its person speaks. One that `dims` is
/// darker the rest of the time.
pub(crate) fn ring(avatar: View, speaks: impl Fn() -> bool + Copy + 'static, dims: bool) -> View {
    motion::smooth(avatar, motion::FAST)
        .outline(px(1.0))
        .outline_color(|| tokens::success().opacity(0.0))
        .style_when(speaks, |s| s.outline_color(tokens::success))
        .style_when(move || dims && !speaks(), |s| s.opacity(0.6))
}

/// Stands for the people whose [`avatar`] has no room.
pub(crate) fn more_people(side: f32, count: impl Fn() -> usize + 'static) -> View {
    view()
        .size(px(side))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(move || theme().secondary)
        .shadow(tokens::raised())
        .child(
            text(move || format!("+{}", count()))
                .text_xs()
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens::muted),
        )
}

/// The user's own picture. A press anywhere on it changes it.
pub(crate) fn avatar_button(
    side: f32,
    name: impl Fn() -> String + Copy + 'static,
    picture: impl Fn() -> Option<ImageSrc> + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let button = nsh_base::button()
        .on_press(felt(on_press))
        .accessibility_label("更换头像")
        .size(px(side))
        .flex_shrink_0()
        .rounded_full()
        .focus_visible(tokens::focus_ring)
        .active(|s| {
            if reduce_motion() {
                s.opacity(0.8)
            } else {
                s.scale(0.96)
            }
        })
        .child(avatar(side, name, picture));
    motion::smooth(button, motion::FAST)
}

/// The badge of a large [`avatar_button`], which says that it can be changed.
pub(crate) fn picture_badge() -> View {
    view()
        .absolute()
        .right(px(-4.0))
        .bottom(px(-4.0))
        .size(px(36.0))
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(move || theme().secondary)
        .shadow(tokens::raised())
        .child(icon(Icon::Picture, 24.0))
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

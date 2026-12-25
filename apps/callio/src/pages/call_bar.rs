//! The bar of the running call. It belongs to no page, so that it stays still while the
//! pages behind it change.

use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;

use super::emojis::{self, Dragged};
use crate::ui::Corners;

use crate::{
    session::{Dialog, Page, Session},
    ui::{self, Icon, motion},
};

const ICON: f32 = 24.0;
/// A button and the gap after it.
const STEP: f32 = 44.0 + GAP;
const GAP: f32 = 8.0;
/// The three buttons that always show, with what is around them.
const SHORT: f32 = 3.0 * STEP - GAP + 2.0 * PADDING + 2.0;
const LONG: f32 = 320.0;
const PADDING: f32 = 8.0;

/// Only buttons inside the room. Elsewhere it grows and says which room it is.
pub(crate) fn call_bar(session: Session, page: Memo<Page>) -> impl IntoElement {
    let inside = computed(move || page.get() == Page::Room);
    let shown = computed(move || {
        matches!(page.get(), Page::Rooms | Page::Room) && session.snapshot(|s| s.room.is_some())
    });
    when(shown, move || {
        let bar = element_ref();
        let last = stored(untracked(|| inside.get()));
        effect(move || {
            let inside = inside.get();
            if last.replace(inside) != inside {
                motion::stretch(bar);
            }
        });
        let long = move || {
            if is_desktop() {
                LONG
            } else {
                (window().width.0 - 32.0).min(400.0)
            }
        };
        let manages = computed(move || session.role().manages());
        let width = move || match (inside.get(), manages.get()) {
            (true, true) => SHORT + 3.0 * STEP,
            (true, false) => SHORT + 2.0 * STEP,
            (false, _) => long(),
        };
        let content = view()
            .element_ref(&bar)
            .flex_row()
            .items_center()
            .justify_end()
            .self_center()
            .overflow_hidden()
            .mb_4()
            .p(px(PADDING))
            .w(move || px(width()))
            .corners(px(18.0))
            .border_1()
            .border_color(move || theme().input)
            .bg(move || theme().popover)
            .when(!is_desktop(), |v| v.mb_safe_area_plus(px(12.0)))
            .child(about(session, inside, move || long() - SHORT))
            .child(mute(session))
            .child(deafen(session).ml(px(GAP)))
            .child(emojis(session, inside))
            .child(only_inside(inside, effects(session)))
            .child(leave(session).ml(px(GAP)))
            .child(when(manages, move || {
                only_inside(inside, room_settings(session))
            }));
        motion::rise(content, 8.0, motion::BASE)
    })
}

/// The room. A press goes there. It keeps its width while the bar closes over it, so
/// that its text does not wrap on the way.
fn about(
    session: Session,
    inside: Memo<bool>,
    width: impl Fn() -> f32 + Copy + 'static,
) -> impl IntoElement {
    let name = move || {
        let room = session.current_room();
        room.map(|room| room.settings.name).unwrap_or_default()
    };
    let joined = move || session.snapshot(|s| s.joined);
    let state = move || {
        if joined() {
            "通话中"
        } else {
            "正在连接"
        }
    };
    let button = nsh_base::button()
        .on_press(ui::felt(move || session.show(Page::Room)))
        .disabled(inside)
        .focusable(move || !inside.get())
        .accessibility_label(move || Some(format!("回到 {}", name()).into()))
        .min_h(px(44.0))
        .pl_1()
        .pr_2()
        .justify_center()
        .corners(move || theme().radius)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.7))
        .child(
            ui::body(text(name))
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1),
        )
        .child(text(state).text_xs().text_color(move || {
            if joined() {
                ui::success()
            } else {
                ui::warning()
            }
        }));
    let content = view()
        .flex_shrink_0()
        .w(move || px(width()))
        .accessibility_elements_hidden(inside)
        .style_when(inside, |s| s.opacity(0.0))
        .child(button);
    motion::smooth(content, motion::FAST)
}

/// A button that takes no room outside, where the bar shows the room instead.
fn only_inside(inside: Memo<bool>, button: ButtonElement) -> impl IntoElement {
    let place = view()
        .flex_shrink_0()
        .w(move || px(if inside.get() { STEP } else { 0.0 }))
        .accessibility_elements_hidden(move || !inside.get())
        .style_when(
            move || !inside.get(),
            |s| s.opacity(0.0).pointer_events(PointerEvents::None),
        )
        .child(button.ml(px(GAP)).focusable(inside));
    motion::smooth(place, motion::FAST)
}

fn mute(session: Session) -> ButtonElement {
    let muted = move || session.snapshot(|s| s.muted);
    ui::icon_button(
        move || if muted() { "取消静音" } else { "静音" },
        ui::swap(Icon::Mic, Icon::MicOff, ICON, muted),
        muted,
        move || session.toggle_muted(),
    )
}

fn deafen(session: Session) -> ButtonElement {
    let deafened = move || session.snapshot(|s| s.deafened);
    ui::icon_button(
        move || {
            if deafened() {
                "恢复声音"
            } else {
                "关闭声音"
            }
        },
        ui::swap(Icon::Hear, Icon::HearOff, ICON, deafened),
        deafened,
        move || session.toggle_deafened(),
    )
}

/// Holds what the user is about to throw, which can be dragged at someone from here. A
/// press puts it down.
fn emojis(session: Session, inside: Memo<bool>) -> impl IntoElement {
    let held = computed(move || session.in_hand());
    let button = ui::icon_button(
        move || match held.get() {
            Some(emoji) => format!("放下{}", emojis::name(emoji)),
            None => "表情".to_owned(),
        },
        dynamic(move || {
            let shown = held.get().map_or_else(
                || ui::icon(Icon::Emoji, ICON).into_element(),
                |emoji| ui::emoji(emoji, 30.0).into_element(),
            );
            motion::pop(view().child(shown))
        }),
        || false,
        move || match held.get_untracked() {
            Some(_) => session.put_down(),
            None => session.open(Dialog::Emojis),
        },
    );
    view()
        .drag_value(DragValue::new(Dragged))
        .drag_preview(dynamic(move || {
            held.get().map(|emoji| ui::emoji(emoji, 48.0))
        }))
        .child(only_inside(inside, button))
}

fn effects(session: Session) -> ButtonElement {
    ui::icon_button(
        "音效",
        ui::icon(Icon::Effects, ICON),
        || false,
        move || session.open(Dialog::Effects),
    )
}

fn leave(session: Session) -> ButtonElement {
    ui::icon_button(
        "离开房间",
        ui::icon(Icon::Leave, ICON),
        || false,
        move || session.leave(),
    )
}

fn room_settings(session: Session) -> ButtonElement {
    ui::icon_button(
        "房间设置",
        ui::icon(Icon::RoomSettings, ICON),
        || false,
        move || {
            if let Some(room) = untracked(|| session.current_room()) {
                session.open(Dialog::Room(room.id));
            }
        },
    )
}

//! The bar of the running call. It belongs to no page, so that it stays still while the
//! pages behind it change.

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::{
    session::{Dialog, Page, Session},
    ui::{self, Icon, motion},
};

const ICON: f32 = 24.0;

pub(crate) fn call_bar(session: Session, page: Memo<Page>) -> impl IntoElement {
    let inside = computed(move || page.get() == Page::Room);
    let shown = computed(move || {
        matches!(page.get(), Page::Rooms | Page::Room) && session.snapshot(|s| s.room.is_some())
    });
    when(shown, move || {
        let bar = view()
            .flex_row()
            .items_center()
            .gap_2()
            .mx_4()
            .mb_4()
            .p_2()
            .pl_3()
            .rounded(px(18.0))
            .border_1()
            .border_color(move || theme().input)
            .bg(move || theme().popover)
            .when(is_desktop(), |v| v.w(px(320.0)).self_center())
            .when(!is_desktop(), |v| v.mb_safe_area_plus(px(12.0)))
            .child(about(session, inside))
            .child(when(inside, move || {
                motion::pop(ui::icon_button(
                    "设置",
                    ui::icon(Icon::Settings, ICON),
                    || false,
                    move || session.open(Dialog::Settings),
                ))
            }))
            .children(buttons(session));
        motion::rise(bar, 8.0, motion::BASE)
    })
}

/// The room, which a press shows. Inside it, where its name is above, the user's own link.
fn about(session: Session, inside: Memo<bool>) -> impl IntoElement {
    let name = move || {
        let room = session.current_room();
        room.map(|room| room.settings.name).unwrap_or_default()
    };
    let delay = move || {
        let link = session.snapshot(|s| s.me.and_then(|me| s.links.get(&me).copied()));
        link.map_or_else(|| "测量中".to_owned(), |link| format!("{} ms", link.rtt_ms))
    };
    let joined = move || session.snapshot(|s| s.joined);
    let state = move || {
        if joined() {
            "通话中"
        } else {
            "正在连接"
        }
    };
    nsh_base::button()
        .on_press(move || session.show(Page::Room))
        .disabled(inside)
        .accessibility_label(move || {
            let label = if inside.get() {
                format!("{}，延迟 {}", state(), delay())
            } else {
                format!("回到 {}", name())
            };
            Some(label.into())
        })
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(44.0))
        .justify_center()
        .rounded(move || theme().radius)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.7))
        .child(dynamic(move || {
            let line = if inside.get() {
                text(delay).tabular_nums()
            } else {
                text(name)
            };
            motion::rise(
                view().child(
                    ui::body(line)
                        .font_weight(FontWeight::MEDIUM)
                        .number_of_lines(1),
                ),
                4.0,
                motion::BASE,
            )
        }))
        .child(text(state).text_xs().text_color(move || {
            if joined() {
                ui::success()
            } else {
                ui::warning()
            }
        }))
}

fn buttons(session: Session) -> [AnyElement; 3] {
    let muted = move || session.snapshot(|s| s.muted);
    let deafened = move || session.snapshot(|s| s.deafened);
    [
        ui::icon_button(
            move || if muted() { "取消静音" } else { "静音" },
            ui::swap(Icon::Mic, Icon::MicOff, ICON, muted),
            muted,
            move || session.toggle_muted(),
        )
        .into_element(),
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
        .into_element(),
        ui::icon_button(
            "离开房间",
            ui::icon(Icon::Leave, ICON),
            || false,
            move || session.leave(),
        )
        .into_element(),
    ]
}

//! Every room, who is there and who talks.

use callio_client::Room;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{call_buttons, grid, header, notices};
use crate::{
    session::{Dialog, Page, Session},
    ui::{self, ButtonSize, Icon, motion},
};

/// Pictures that fit on a card.
const SHOWN: usize = 4;

pub(crate) fn rooms(session: Session) -> AnyElement {
    let manages = computed(move || session.role().manages());
    // The first cards arrive as a wave. Later ones come alone.
    let settled = signal(false);
    set_timeout(std::time::Duration::from_secs(1), move || settled.set(true));
    let list = computed(move || session.snapshot(|s| s.rooms.clone()));
    let cards = grid()
        .child(each(
            list,
            |room| room.id,
            move |room, index| {
                let card = tile(session, room);
                if settled.get_untracked() {
                    card
                } else {
                    motion::wave(card, index.get_untracked())
                }
            },
        ))
        .child(when(manages, move || {
            ui::plain_tile(Icon::Create, "新建房间", move || {
                session.open(Dialog::Room(None));
            })
        }))
        .child(ui::plain_tile(Icon::Key, "加入私有房间", move || {
            session.open(Dialog::UseInvite);
        }));
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(top(session, manages))
        .child(notices(session))
        .child(
            scroll().flex_1().child(
                cards
                    .p_4()
                    .when(!is_desktop(), |v| v.pb_safe_area_plus(px(16.0))),
            ),
        )
        .child(when(
            move || session.snapshot(|s| s.room.is_some()),
            move || dock(session),
        ))
        .into_element()
}

fn top(session: Session, manages: Memo<bool>) -> impl IntoElement {
    let present =
        move || session.snapshot(|s| s.rooms.iter().map(|room| room.members.len()).sum::<usize>());
    header()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::heading(move || session.server_name()).number_of_lines(1))
                .child(ui::hint(move || format!("{} 人在房间里", present()))),
        )
        .child(when(manages, move || {
            ui::icon_button(
                ButtonSize::Small,
                "邀请朋友",
                ui::icon(Icon::Invite, 24.0),
                || false,
                move || session.invite(None),
            )
        }))
        .child(ui::icon_button(
            ButtonSize::Small,
            "设置",
            ui::icon(Icon::Settings, 24.0),
            || false,
            move || session.open(Dialog::Settings),
        ))
}

fn tile(session: Session, room: ReadSignal<Room>) -> nsh_base::ButtonElement {
    let id = room.with_untracked(|room| room.id);
    let here = move || session.snapshot(|s| s.room == Some(id));
    let private = move || room.with(|room| room.settings.private);
    let count =
        move || room.with(|room| format!("{} / {}", room.members.len(), room.settings.capacity));
    let speakers = computed(move || {
        room.with(|room| {
            session.snapshot(|s| {
                let members = room.members.iter();
                let speaking = members.filter(|member| s.speaking.contains(&member.sender));
                speaking
                    .map(|member| member.account.name.clone())
                    .collect::<Vec<_>>()
            })
        })
    });
    let activity = move || {
        speakers.with(|names| match names.as_slice() {
            [] if room.with(|room| room.members.is_empty()) => "没有人".to_owned(),
            [] => "安静中".to_owned(),
            [name] => name.clone(),
            [name, ..] => format!("{name} 等 {} 人", names.len()),
        })
    };
    let talks = move || speakers.with(|names| !names.is_empty());
    let people = move || {
        room.with(|room| {
            let members = room.members.iter().take(SHOWN);
            members
                .map(|member| {
                    let account = &member.account;
                    let picture = session.picture(account.avatar);
                    (member.sender, account.name.clone(), picture)
                })
                .collect()
        })
    };
    let label = move || {
        let lock = if private() { "，私有" } else { "" };
        let name = room.with(|room| room.settings.name.clone());
        format!("{name}{lock}，{} 人", count())
    };
    ui::tile(label, here, move || session.enter(id))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(ui::icon_of(
                    move || if private() { Icon::Lock } else { Icon::Room },
                    30.0,
                ))
                .child(text(count).text_xs().tabular_nums().text_color(ui::muted)),
        )
        .child(view().flex_1())
        .child(ui::avatars(people))
        .child(
            ui::body(text(move || room.with(|room| room.settings.name.clone())))
                .pt_1p5()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .min_h(px(22.0))
                .child(when(talks, || ui::icon(Icon::Speaking, 20.0)))
                .child(
                    text(activity)
                        .flex_shrink(1.0)
                        .text_xs()
                        .number_of_lines(1)
                        .text_color(move || if talks() { ui::success() } else { ui::muted() }),
                ),
        )
}

/// The running call, while the user looks at the other rooms.
fn dock(session: Session) -> impl IntoElement {
    let name = move || {
        session
            .current_room()
            .map(|room| room.settings.name)
            .unwrap_or_default()
    };
    let joined = move || session.snapshot(|s| s.joined);
    let state = move || {
        if joined() {
            "通话中"
        } else {
            "正在连接"
        }
    };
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
        .child(
            nsh_base::button()
                .on_press(move || session.show(Page::Room))
                .accessibility_label(move || Some(format!("回到 {}", name()).into()))
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(44.0))
                .justify_center()
                .rounded(move || theme().radius)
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
                })),
        )
        .children(call_buttons(session, ButtonSize::Small));
    motion::rise(bar, 8.0, motion::BASE)
}

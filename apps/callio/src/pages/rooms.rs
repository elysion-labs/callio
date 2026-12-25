//! Every room, who is there and who talks.

use callio_client::Room;
use nsh_core::prelude::*;

use super::{grid, header, notices};
use crate::{
    session::{Dialog, Session},
    ui::{self, Icon, motion},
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
        // Only those who manage rooms can make one. The others need an invite.
        .child(dynamic(move || {
            let (shape, name) = if manages.get() {
                (Icon::Create, "添加房间")
            } else {
                (Icon::Key, "加入私有房间")
            };
            ui::plain_tile(shape, name, move || session.open(Dialog::AddRoom))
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
        .into_element()
}

fn top(session: Session, manages: Memo<bool>) -> impl IntoElement {
    let present =
        move || session.snapshot(|s| s.rooms.iter().map(|room| room.members.len()).sum::<usize>());
    let actions = view()
        .child(when(manages, move || {
            view()
                .flex_row()
                .child(ui::bare_button(
                    ui::Edge::None,
                    "成员",
                    ui::icon(Icon::Members, 24.0),
                    move || session.show_people(),
                ))
                .child(ui::bare_button(
                    ui::Edge::None,
                    "邀请朋友",
                    ui::icon(Icon::Invite, 24.0),
                    move || session.invite(None),
                ))
        }))
        .child(ui::bare_button(
            ui::Edge::Right,
            "设置",
            ui::icon(Icon::Settings, 24.0),
            move || session.open(Dialog::Settings),
        ));
    header(
        None,
        move || session.server_name(),
        move || format!("{} 人", present()),
        actions,
    )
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

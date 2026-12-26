//! The running call: who is there and how good their link is.

use callio_client::{ConnectionState, Emoji, Member};
use nsh_core::prelude::*;

use super::{
    effects::face,
    emojis::{self, Dragged},
    grid, header, notices, role_icon, role_name,
    stage::stain,
};
use crate::{
    session::{Dialog, ON_AVATAR_MS, OnAvatar, Page, Session},
    ui::{self, Art, Icon, motion},
};

/// Round trips over this many milliseconds make a conversation awkward.
const SLOW_LINK: u32 = 200;
/// The side of an avatar in the room.
const AVATAR: f32 = 58.0;

/// How far what hits an avatar moves it, and how often.
fn force(emoji: Emoji) -> (f32, u8) {
    match emoji {
        Emoji::Bomb | Emoji::Lightning => (11.0, 3),
        Emoji::Hammer => (9.0, 2),
        Emoji::Firecracker => (4.0, 4),
        Emoji::Slipper | Emoji::Pie | Emoji::Splash => (8.0, 1),
        Emoji::Tomato | Emoji::Egg | Emoji::Poo | Emoji::Snow => (6.0, 1),
        _ => (2.0, 1),
    }
}

pub(crate) fn room(session: Session) -> AnyElement {
    let members = computed(move || {
        let mut members = session
            .current_room()
            .map(|r| r.members)
            .unwrap_or_default();
        let me = session.snapshot(|s| s.me);
        members.sort_by_key(|member| Some(member.sender) != me);
        members
    });
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(top(session))
        .child(notices(session))
        .child(
            scroll().flex_1().child(
                grid()
                    .p_4()
                    .child(each(
                        members,
                        |member| member.sender,
                        move |member, _| tile(session, member),
                    ))
                    .child(when(
                        move || session.role().manages(),
                        move || {
                            ui::plain_tile(Icon::Invite, "邀请朋友", move || {
                                if let Some(room) = untracked(|| session.current_room()) {
                                    session.invite(Some(room.id));
                                }
                            })
                        },
                    )),
            ),
        )
        .into_element()
}

fn top(session: Session) -> impl IntoElement {
    let settings = computed(move || session.current_room().map(|room| room.settings));
    let count = move || {
        session.current_room().map_or_else(String::new, |room| {
            format!("{} / {} 人", room.members.len(), room.settings.capacity)
        })
    };
    let back = ui::bare_button(
        ui::Edge::Left,
        "返回房间列表",
        ui::back(),
        move || {
            session.show(Page::Rooms);
        },
    );
    let room_settings = when(
        move || session.role().manages(),
        move || {
            ui::bare_button(
                ui::Edge::None,
                "房间设置",
                ui::icon(Icon::RoomSettings, 24.0),
                move || {
                    if let Some(room) = untracked(|| session.current_room()) {
                        session.open(Dialog::Room(room.id));
                    }
                },
            )
        },
    );
    let actions = view().child(ui::bare_button(
        ui::Edge::Right,
        "设置",
        ui::icon(Icon::Settings, 24.0),
        move || session.open(Dialog::Settings),
    ));
    header(
        Some(back.into_element()),
        move || settings.get().map(|s| s.name).unwrap_or_default(),
        count,
        Some(room_settings.into_element()),
        actions,
    )
}

fn tile(session: Session, member: ReadSignal<Member>) -> impl IntoElement {
    let (sender, user) = member.with_untracked(|m| (m.sender, m.account.user));
    let speaking = computed(move || session.snapshot(|s| s.speaking.contains(&sender)));
    let link = computed(move || session.snapshot(|s| s.links.get(&sender).copied()));
    let offline = move || session.snapshot(|s| s.connection != ConnectionState::Online);
    let muted = move || member.with(|m| m.presence.muted);
    let deafened = move || member.with(|m| m.presence.deafened);
    let silenced = move || session.hearing(user).silenced;
    let role = computed(move || member.with(|m| m.account.role));
    let slow = move || link.get().is_some_and(|link| link.rtt_ms > SLOW_LINK);
    let me = move || session.snapshot(|s| s.me == Some(sender));
    let name = move || {
        let me = me();
        let name = member.with(|m| m.account.name.clone());
        if me { format!("{name}（我）") } else { name }
    };
    let quality = move || match link.get() {
        _ if offline() => "—".to_owned(),
        Some(link) if link.loss_permille >= 10 => {
            format!("{} ms · 丢包 {}%", link.rtt_ms, link.loss_permille / 10)
        }
        Some(link) => format!("{} ms", link.rtt_ms),
        None => "测量中".to_owned(),
    };
    let shown = computed(move || session.on_avatar(sender));
    // What a press throws at them.
    let aim = move || session.in_hand().filter(|_| !me());
    let label = move || {
        let mut parts = vec![name()];
        if role_icon(role.get()).is_some() {
            parts.push(role_name(role.get()).to_owned());
        }
        for (applies, state) in [
            (speaking.get(), "正在说话"),
            (muted(), "已静音"),
            (deafened(), "已关闭声音"),
            (silenced(), "你听不到"),
        ] {
            if applies {
                parts.push(state.to_owned());
            }
        }
        match shown.get() {
            Some((_, OnAvatar::Effect(effect))) => {
                parts.push(format!("刚放了{}", face(effect).1));
            }
            Some((_, OnAvatar::Emoji(emoji))) => {
                parts.push(format!("刚发了{}", emojis::name(emoji)));
            }
            Some((_, OnAvatar::Hit(emoji))) => {
                let verb = if emoji.hits() { "中了" } else { "收到" };
                parts.push(format!("{verb}{}", emojis::name(emoji)));
            }
            Some((_, OnAvatar::HighFive)) => parts.push("刚击了掌".to_owned()),
            None => {}
        }
        parts.push(quality());
        if let Some(emoji) = aim() {
            parts.push(format!("按下扔{}", emojis::name(emoji)));
        }
        parts.join("，")
    };
    let states = view()
        .absolute()
        .top_2()
        .right_2()
        .flex_row()
        .child(when(silenced, || ui::icon(Icon::VolumeOff, 22.0)))
        .child(when(deafened, || ui::icon(Icon::HearOff, 22.0)))
        .child(when(muted, || ui::icon(Icon::MicOff, 22.0)))
        .child(when(
            move || speaking.get() && !muted(),
            || motion::pop(view().child(ui::icon(Icon::Speaking, 22.0))),
        ));
    let dragged_over = signal(false);
    let tile = ui::tile(
        label,
        move || speaking.get(),
        move || match untracked(aim) {
            Some(emoji) => session.throw(sender, emoji),
            None => session.open(Dialog::Person(sender)),
        },
    );
    let place = element_ref();
    session.set_avatar(sender, place);
    let body = motion();
    effect(move || match shown.get() {
        Some((_, OnAvatar::Hit(emoji))) => {
            let (distance, times) = force(emoji);
            motion::shake(&body, distance, times);
        }
        Some((_, OnAvatar::HighFive)) => motion::shake(&body, 3.0, 1),
        _ => {}
    });
    let tile = ui::aimed(tile, move || dragged_over.get())
        .items_center()
        .justify_center()
        .gap_1()
        .child(
            view()
                .element_ref(&place)
                .bind_motion(&body)
                .mb_1()
                .child(
                    ui::avatar(
                        AVATAR,
                        move || member.with(|m| m.account.name.clone()),
                        move || session.picture(member.with(|m| m.account.avatar)),
                    )
                    .style_when(silenced, |s| s.opacity(0.45)),
                )
                .child(dynamic(move || {
                    let badge = view().absolute();
                    // The stage shows what moves. Without it, the emoji stands here.
                    let still = |drawing| {
                        let badge = view().absolute().right(px(-22.0)).bottom(px(-8.0));
                        reduce_motion().then(|| badge.child(ui::art(drawing, 44.0)))
                    };
                    shown.get().and_then(|(_, shown)| match shown {
                        OnAvatar::Effect(effect) => Some(motion::pop(
                            badge
                                .right(px(-14.0))
                                .bottom(px(-6.0))
                                .child(ui::icon(face(effect).0, 34.0)),
                        )),
                        OnAvatar::Emoji(emoji) => still(Art::Emoji(emoji)),
                        OnAvatar::HighFive => still(Art::Hand),
                        OnAvatar::Hit(emoji) => match stain(emoji) {
                            Some((drawing, size)) => {
                                let inset = px((AVATAR - size) / 2.0);
                                let stain = badge.left(inset).top(inset);
                                let stain = stain.child(ui::art(drawing, size));
                                Some(motion::stick(stain, ON_AVATAR_MS))
                            }
                            None => still(Art::Emoji(emoji)),
                        },
                    })
                })),
        )
        .child(
            ui::body(text(name))
                .max_w(relative(1.0))
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .child(ui::icon_of(
                    move || match (offline(), slow()) {
                        (true, _) => Icon::SignalOff,
                        (false, true) => Icon::SignalSlow,
                        (false, false) => Icon::Signal,
                    },
                    20.0,
                ))
                .child(
                    text(quality)
                        .text_xs()
                        .tabular_nums()
                        .text_color(move || if slow() { ui::warning() } else { ui::muted() }),
                ),
        )
        .child(view().absolute().top_2().left_2().child(dynamic(move || {
            role_icon(role.get()).map(|shape| ui::icon(shape, 22.0))
        })))
        .child(states);
    view()
        .child(tile)
        .can_drop(move |value: &DragValue| {
            value.downcast_ref::<Dragged>().is_some() && untracked(aim).is_some()
        })
        .on_drag_enter(move |_: &DragEvent| dragged_over.set(true))
        .on_drag_leave(move |_: &DragEvent| dragged_over.set(false))
        .on_drop(move |_: &DragEvent| {
            dragged_over.set(false);
            if let Some(emoji) = untracked(aim) {
                session.throw(sender, emoji);
            }
        })
}

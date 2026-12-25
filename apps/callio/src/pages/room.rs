//! The running call: who is there and how good their link is.

use callio_client::{ConnectionState, Member};
use nsh_core::prelude::*;

use super::{call_buttons, grid, header, notices, role_icon, role_name};
use crate::{
    session::{Dialog, Page, Session},
    ui::{self, ButtonSize, Icon, motion},
};

/// Round trips over this many milliseconds make a conversation awkward.
const SLOW_LINK: u32 = 200;

pub(crate) fn room(session: Session) -> AnyElement {
    let [mute, deafen, leave] = call_buttons(session, ButtonSize::Large);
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
        .child(scroll().flex_1().child(grid().p_4().child(each(
            members,
            |member| member.sender,
            move |member, _| tile(session, member),
        ))))
        .child(
            view()
                .flex_row()
                .justify_center()
                .gap_3p5()
                .p_3p5()
                .when(!is_desktop(), |v| v.pb_safe_area_plus(px(14.0)))
                .child(mute)
                .child(deafen)
                .child(ui::icon_button(
                    ButtonSize::Large,
                    "设置",
                    ui::icon(Icon::Settings, 30.0),
                    || false,
                    move || session.open(Dialog::Settings),
                ))
                .child(leave),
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
    header()
        .child(ui::icon_button(
            ButtonSize::Small,
            "返回房间列表",
            ui::back(),
            || false,
            move || session.show(Page::Rooms),
        ))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    ui::heading(move || settings.get().map(|s| s.name).unwrap_or_default())
                        .number_of_lines(1),
                )
                .child(ui::hint(count)),
        )
        .child(when(
            move || session.role().manages(),
            move || {
                ui::icon_button(
                    ButtonSize::Small,
                    "房间设置",
                    ui::icon(Icon::Room, 24.0),
                    || false,
                    move || {
                        if let Some(room) = untracked(|| session.current_room()) {
                            session.open(Dialog::Room(Some(room.id)));
                        }
                    },
                )
            },
        ))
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
    let name = move || {
        let me = session.snapshot(|s| s.me == Some(sender));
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
        parts.push(quality());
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
    ui::tile(
        label,
        move || speaking.get(),
        move || session.open(Dialog::Person(sender)),
    )
    .items_center()
    .justify_center()
    .gap_1()
    .child(
        ui::avatar(
            58.0,
            move || member.with(|m| m.account.name.clone()),
            move || session.picture(member.with(|m| m.account.avatar)),
        )
        .mb_1()
        .style_when(silenced, |s| s.opacity(0.45)),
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
    .child(states)
}

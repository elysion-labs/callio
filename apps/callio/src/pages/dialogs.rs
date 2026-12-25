//! What opens over a page.

use callio_client::{MAX_ROOM_NAME, Role, RoomSettings};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{message, settings, who};
use crate::{
    session::{Dialog, Session},
    ui::{self, Icon, Variant, motion},
};

/// How many people a new room takes.
const CAPACITY: u8 = 16;

pub(crate) fn host(session: Session) -> AnyElement {
    let label = move || match session.dialog() {
        Some(Dialog::Settings) => "设置",
        Some(Dialog::Person(_)) => "成员",
        Some(Dialog::Room(None)) => "新建房间",
        Some(Dialog::Room(Some(_))) => "房间设置",
        Some(Dialog::DeleteRoom(_)) => "删除房间",
        Some(Dialog::Invite(_)) => "邀请朋友",
        Some(Dialog::UseInvite) => "加入私有房间",
        Some(Dialog::SignOut) => "退出登录",
        None => "",
    };
    ui::modal(
        move || session.dialog_open(),
        label,
        move || session.close(),
        move || {
            // The first content comes with the dialog itself.
            let opened = stored(false);
            view()
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .child(dynamic(move || {
                    let content = session.dialog().map(|dialog| match dialog {
                        Dialog::Settings => settings::settings(session),
                        Dialog::Person(sender) => person(session, sender),
                        Dialog::Room(room) => edit_room(session, room),
                        Dialog::DeleteRoom(room) => delete_room(session, room),
                        Dialog::Invite(after) => invite(session, after),
                        Dialog::UseInvite => use_invite(session),
                        Dialog::SignOut => sign_out(session),
                    });
                    let content = view().flex_shrink(1.0).min_h(px(0.0)).child(content);
                    if opened.replace(true) {
                        motion::rise(content, 4.0, motion::BASE)
                    } else {
                        content
                    }
                }))
        },
        move || message(session),
    )
}

fn person(session: Session, sender: u32) -> AnyElement {
    // Stays while the dialog closes after they left.
    let Some(first) = untracked(|| session.person(sender)) else {
        return view().into_element();
    };
    let user = first.account.user;
    let account = move || {
        let member = session.person(sender);
        member.map_or_else(|| first.account.clone(), |member| member.account)
    };
    let account = computed(account);
    let me = untracked(|| session.snapshot(|s| s.me == Some(sender)));
    let link = move || session.snapshot(|s| s.links.get(&sender).copied());
    let silenced = move || session.hearing(user).silenced;
    let is_admin = move || account.with(|account| account.role == Role::Admin);
    let measure = |value: Memo<String>, name: &'static str| {
        view()
            .flex_1()
            .items_center()
            .child(
                text(move || value.get())
                    .text_lg()
                    .font_weight(FontWeight::MEDIUM)
                    .tabular_nums(),
            )
            .child(text(name).text_xs().text_color(ui::muted))
    };
    let mine = move || ui::hint("延迟是你到服务器的往返时间。");
    let theirs = move || {
        view()
            .gap_4()
            .child(
                view()
                    .gap_1p5()
                    .child(ui::slider(
                        Icon::Speaking,
                        "音量",
                        (0, 200, 5),
                        "%",
                        move || session.hearing(user).volume,
                        move |volume| session.hear(user, |hearing| hearing.volume = volume),
                    ))
                    .child(ui::hint("只影响你听到的声音，下次还会记得。")),
            )
            .child(
                view()
                    .flex_row()
                    .gap_3()
                    .child(
                        ui::content_button(
                            Variant::Secondary,
                            [
                                ui::icon_of(
                                    move || {
                                        if silenced() {
                                            Icon::Speaking
                                        } else {
                                            Icon::VolumeOff
                                        }
                                    },
                                    24.0,
                                )
                                .into_element(),
                                text(move || {
                                    if silenced() {
                                        "恢复声音"
                                    } else {
                                        "只对我静音"
                                    }
                                })
                                .into_element(),
                            ],
                            move || {
                                session.hear(user, |hearing| hearing.silenced = !hearing.silenced)
                            },
                        )
                        .flex_1()
                        .min_w(px(0.0)),
                    )
                    .child(when(
                        move || {
                            session.role() == Role::Owner
                                && account.with(|account| account.role != Role::Owner)
                        },
                        move || {
                            ui::content_button(
                                Variant::Secondary,
                                [
                                    ui::icon(Icon::Admin, 24.0).into_element(),
                                    text(move || {
                                        if is_admin() {
                                            "取消管理员"
                                        } else {
                                            "设为管理员"
                                        }
                                    })
                                    .into_element(),
                                ],
                                move || {
                                    let role = if untracked(is_admin) {
                                        Role::Member
                                    } else {
                                        Role::Admin
                                    };
                                    session.set_role(user, role);
                                },
                            )
                            .flex_1()
                            .min_w(px(0.0))
                        },
                    )),
            )
    };
    view()
        .gap_4()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(who(session, move || account.get()))
                .child(ui::icon_button(
                    ui::ButtonSize::Small,
                    "关闭",
                    ui::close(),
                    || false,
                    move || session.close(),
                )),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(measure(
                    computed(move || {
                        link().map_or("—".to_owned(), |l| format!("{} ms", l.rtt_ms))
                    }),
                    "延迟",
                ))
                .child(measure(
                    computed(move || {
                        link().map_or("—".to_owned(), |l| format!("{}%", l.loss_permille / 10))
                    }),
                    "丢包",
                )),
        )
        .child(if me {
            mine().into_element()
        } else {
            theirs().into_element()
        })
        .into_element()
}

fn edit_room(session: Session, room: Option<u32>) -> AnyElement {
    let settings = untracked(|| {
        session.snapshot(|s| {
            let mut rooms = s.rooms.iter();
            let room = rooms.find(|entry| Some(entry.id) == room);
            room.map(|room| room.settings.clone())
        })
    });
    let settings = settings.unwrap_or(RoomSettings {
        name: String::new(),
        capacity: CAPACITY,
        private: false,
    });
    let name = signal(settings.name);
    let capacity = signal(settings.capacity);
    let private = signal(settings.private);
    let problem = signal(None::<SharedString>);
    let save = move || {
        let name = name.get_untracked().trim().to_owned();
        let taken = session.snapshot(|s| {
            let mut rooms = s.rooms.iter();
            rooms.any(|entry| entry.settings.name == name && Some(entry.id) != room)
        });
        if name.is_empty() || name.chars().count() > MAX_ROOM_NAME {
            let message = format!("房间名应为 1 到 {MAX_ROOM_NAME} 个字");
            return problem.set(Some(message.into()));
        }
        if taken {
            return problem.set(Some("已经有同名房间".into()));
        }
        dismiss_keyboard();
        let settings = RoomSettings {
            name,
            capacity: capacity.get_untracked(),
            private: private.get_untracked(),
        };
        session.save_room(room, settings);
    };
    let title = if room.is_some() {
        "房间设置"
    } else {
        "新建房间"
    };
    let done = if room.is_some() { "保存" } else { "创建" };
    view()
        .gap_4()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui::heading(title).flex_1().min_w(px(0.0)))
                // Away from the answers, where a slip would delete the room.
                .children(room.into_iter().flat_map(|room| {
                    [
                        ui::icon_button(
                            ui::ButtonSize::Small,
                            "邀请朋友",
                            ui::icon(Icon::Invite, 24.0),
                            || false,
                            move || session.invite(Some(room)),
                        ),
                        ui::icon_button(
                            ui::ButtonSize::Small,
                            "删除房间",
                            ui::icon(Icon::Delete, 24.0),
                            || false,
                            move || session.open(Dialog::DeleteRoom(room)),
                        ),
                    ]
                })),
        )
        .child(ui::field(
            Icon::Room,
            "房间名",
            "比如：周末开黑",
            name,
            move || problem.get(),
            move |input| {
                input
                    .return_key_type(ReturnKeyType::Done)
                    .on_submit(move |_: &str| untracked(save))
            },
        ))
        .child(ui::slider(
            Icon::Name,
            "人数上限",
            (2, 32, 1),
            " 人",
            move || capacity.get(),
            move |value| capacity.set(value),
        ))
        .child(ui::switch(
            Icon::Lock,
            "私有房间",
            "只有管理员和收到邀请的人看得到",
            move || private.get(),
            move |on| private.set(on),
        ))
        .child(answers(session, Variant::Primary, done, move || {
            untracked(save);
        }))
        .into_element()
}

fn delete_room(session: Session, room: u32) -> AnyElement {
    let name = untracked(|| {
        session.snapshot(|s| {
            let mut rooms = s.rooms.iter();
            let room = rooms.find(|entry| entry.id == room);
            room.map(|room| room.settings.name.clone())
        })
    });
    confirm(
        session,
        format!("删除“{}”？", name.unwrap_or_default()),
        "房间里的人会全部离开，无法恢复。",
        "删除房间",
        move || session.delete_room(room),
    )
}

fn sign_out(session: Session) -> AnyElement {
    confirm(
        session,
        "退出登录？".to_owned(),
        "你会离开当前房间，下次需要重新登录。",
        "退出登录",
        move || session.sign_out(),
    )
}

fn confirm(
    session: Session,
    title: String,
    explanation: &'static str,
    action: &'static str,
    act: impl Fn() + 'static,
) -> AnyElement {
    view()
        .gap_4()
        .child(
            view()
                .gap_1()
                .child(ui::heading(title))
                .child(ui::hint(explanation)),
        )
        .child(answers(session, Variant::Danger, action, act))
        .into_element()
}

fn invite(session: Session, after: u64) -> AnyElement {
    let link = computed(move || session.invite_after(after));
    view()
        .gap_4()
        .child(ui::modal_title("邀请朋友", move || session.close()))
        .child(ui::hint("朋友粘贴这个链接就能注册，不用输入地址和指纹。"))
        .child(
            view()
                .min_h(px(48.0))
                .px_3()
                .py_2()
                .justify_center()
                .rounded(move || theme().radius)
                .bg(move || theme().muted)
                .child(dynamic(move || match link.get() {
                    Some(link) => text(link).text_sm().selectable(true).into_element(),
                    None => ui::spinner().into_element(),
                })),
        )
        .child(ui::hint("7 天内有效，最多 10 人使用。"))
        .child(
            ui::button(Variant::Primary, "复制链接", move || {
                if let Some(link) = link.get_untracked() {
                    session.copy_invite(link);
                }
            })
            .disabled(move || link.with(Option::is_none)),
        )
        .into_element()
}

fn use_invite(session: Session) -> AnyElement {
    let link = signal(String::new());
    let problem = signal(None::<SharedString>);
    let submit = move || {
        dismiss_keyboard();
        let sent = session.use_invite(&link.get_untracked());
        problem.set(sent.err().map(Into::into));
    };
    view()
        .gap_4()
        .child(
            view()
                .gap_1()
                .child(ui::heading("加入私有房间"))
                .child(ui::hint("粘贴管理员发来的邀请链接，房间就会出现在列表里。")),
        )
        .child(ui::field(
            Icon::Key,
            "邀请链接",
            "callio://…",
            link,
            move || problem.get(),
            move |input| {
                input
                    .keyboard_type(KeyboardType::Url)
                    .return_key_type(ReturnKeyType::Go)
                    .on_submit(move |_: &str| submit())
            },
        ))
        .child(answers(session, Variant::Primary, "加入", move || {
            if !untracked(|| session.opening()) {
                submit();
            }
        }))
        .into_element()
}

/// Cancel and the action itself.
fn answers(
    session: Session,
    variant: Variant,
    action: &'static str,
    act: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .gap_3()
        .child(ui::button(Variant::Secondary, "取消", move || session.close()).flex_1())
        .child(ui::button(variant, action, act).flex_1())
}

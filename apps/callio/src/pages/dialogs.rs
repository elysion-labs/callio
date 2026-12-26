//! What opens over a page.

use callio_client::{MAX_ROOM_NAME, Role, RoomSettings};
use nsh_core::prelude::*;

use super::{effects, emojis, fact, listen, message, people, settings, version, who};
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
        Some(Dialog::Room(_)) => "房间设置",
        Some(Dialog::AddRoom) => "添加房间",
        Some(Dialog::DeleteRoom(_)) => "删除房间",
        Some(Dialog::Invite { .. }) => "邀请朋友",
        Some(Dialog::SignOut) => "退出登录",
        Some(Dialog::Effects) => "音效",
        Some(Dialog::Emojis) => "表情",
        Some(Dialog::Listen) => "一起听",
        Some(Dialog::Kick(_)) => "移出房间",
        Some(Dialog::People | Dialog::Account(_)) => "成员",
        Some(Dialog::RemoveAccount(_)) => "移除账号",
        Some(Dialog::ResetPassword(_)) => "重置密码",
        Some(Dialog::NewPassword { .. }) => "新密码",
        Some(Dialog::ChangePassword) => "修改密码",
        Some(Dialog::ExportLog) => "导出日志",
        Some(Dialog::Update) => "更新",
        Some(Dialog::Changelog) => "更新日志",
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
                        Dialog::AddRoom => add_room(session),
                        Dialog::DeleteRoom(room) => delete_room(session, room),
                        Dialog::Invite { room, after } => invite(session, room, after),
                        Dialog::SignOut => sign_out(session),
                        Dialog::Kick(sender) => kick(session, sender),
                        Dialog::People => people::people(session),
                        Dialog::Account(user) => people::account(session, user),
                        Dialog::RemoveAccount(user) => people::remove_account(session, user),
                        Dialog::ResetPassword(user) => people::reset_password(session, user),
                        Dialog::NewPassword { user, after } => {
                            people::new_password(session, user, after)
                        }
                        Dialog::ChangePassword => people::change_password(session),
                        Dialog::ExportLog => export_log(session),
                        Dialog::Update => version::update(session),
                        Dialog::Changelog => version::changelog(session),
                        Dialog::Effects => framed(
                            ui::modal_title("音效", move || session.close()),
                            effects::board(session),
                            None,
                        ),
                        Dialog::Listen => listen::listen(session),
                        Dialog::Emojis => emojis::emojis(session),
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

/// A title and answers that always show, with `body` between them, which scrolls in a
/// window too low for all of it.
pub(super) fn framed(top: impl IntoElement, body: View, bottom: Option<AnyElement>) -> AnyElement {
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(top)
        .child(fitted(body, bottom))
        .into_element()
}

/// The part of [`framed`] under the title.
pub(super) fn fitted(body: View, bottom: Option<AnyElement>) -> View {
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(ui::modal_scroll(body, false))
        .children(bottom)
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
    let volume = move || {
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
            .child(ui::hint("只影响你听到的声音，下次还会记得。"))
    };
    let actions = move || {
        view()
            .gap_1()
            .child(ui::list_action_of(
                move || {
                    if silenced() {
                        Icon::Speaking
                    } else {
                        Icon::VolumeOff
                    }
                },
                move || {
                    if silenced() {
                        "恢复声音"
                    } else {
                        "只对我静音"
                    }
                },
                move || session.hear(user, |hearing| hearing.silenced = !hearing.silenced),
            ))
            .child(when(
                move || {
                    session.role() == Role::Owner
                        && account.with(|account| account.role != Role::Owner)
                },
                move || {
                    ui::list_action_of(
                        || Icon::Admin,
                        move || {
                            if is_admin() {
                                "取消管理员"
                            } else {
                                "设为管理员"
                            }
                        },
                        move || {
                            let role = if untracked(is_admin) {
                                Role::Member
                            } else {
                                Role::Admin
                            };
                            session.set_role(user, role);
                        },
                    )
                },
            ))
            .child(when(
                move || session.outranks(account.with(|account| account.role)),
                move || {
                    ui::list_action(Icon::Kick, Variant::Danger, "移出房间", move || {
                        session.open(Dialog::Kick(sender));
                    })
                },
            ))
    };
    let top = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(who(session, move || account.get()))
        .child(ui::bare_button(
            ui::Edge::Right,
            "关闭",
            ui::close(),
            move || {
                session.close();
            },
        ));
    let body = view()
        .children((!me).then(volume))
        .child(
            view()
                .gap_1()
                .children((!me).then(|| {
                    fact(Icon::Hear, "声音延迟", move || {
                        session.snapshot(|s| match s.voice_delay(sender) {
                            Some(ms) => format!("约 {ms} ms"),
                            None if s.waits.contains_key(&sender) => "—".to_owned(),
                            None => "还没说话".to_owned(),
                        })
                    })
                }))
                .child(fact(Icon::Signal, "网络延迟", move || {
                    link().map_or("—".to_owned(), |l| format!("{} ms", l.rtt_ms))
                }))
                .child(fact(Icon::Limiter, "丢包", move || {
                    link().map_or("—".to_owned(), |l| format!("{}%", l.loss_permille / 10))
                }))
                // Only a newer server knows it.
                .child(when(
                    move || session.snapshot(|s| s.versions.is_some()),
                    move || {
                        fact(Icon::Version, "客户端版本", move || {
                            let version = session.snapshot(|s| {
                                let versions = s.versions.as_ref()?;
                                versions.get(&sender).cloned()
                            });
                            version.unwrap_or_else(|| "旧版本".to_owned())
                        })
                    },
                )),
        )
        .children((!me).then(actions));
    framed(top, body, None)
}

/// What was entered about a room so far.
#[derive(Clone, Copy)]
struct RoomDraft {
    name: Signal<String>,
    capacity: Signal<u8>,
    private: Signal<bool>,
}

impl RoomDraft {
    fn new(settings: RoomSettings) -> Self {
        Self {
            name: signal(settings.name),
            capacity: signal(settings.capacity),
            private: signal(settings.private),
        }
    }
}

fn edit_room(session: Session, room: u32) -> AnyElement {
    let settings = untracked(|| {
        session.snapshot(|s| {
            let mut rooms = s.rooms.iter();
            let room = rooms.find(|entry| entry.id == room);
            room.map(|room| room.settings.clone())
        })
    });
    // It was deleted meanwhile.
    let Some(settings) = settings else {
        return view().into_element();
    };
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(ui::modal_title("房间设置", move || session.close()))
        .child(room_form(session, Some(room), RoomDraft::new(settings)))
        .into_element()
}

/// The two ways to get another room. Those who cannot make one only see the other.
fn add_room(session: Session) -> AnyElement {
    let link = signal(String::new());
    if !untracked(|| session.role().manages()) {
        return view()
            .gap_4()
            .flex_shrink(1.0)
            .min_h(px(0.0))
            .child(ui::modal_title("加入私有房间", move || {
                session.close()
            }))
            .child(invite_form(session, link))
            .into_element();
    }
    let joins = signal(false);
    // Lives here, so that a look at the other tab loses nothing.
    let draft = RoomDraft::new(RoomSettings {
        name: String::new(),
        capacity: CAPACITY,
        private: false,
    });
    // A phone's panel grows from the lower edge: both tabs get the height of the
    // first, or the tabs would jump away from the finger.
    let steady = !is_desktop();
    let height = signal(0.0_f32);
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(ui::modal_title("添加房间", move || session.close()))
        .child(ui::segments(
            "添加方式",
            [(false, "新建"), (true, "加入私有房间")],
            move || joins.get(),
            move |join| {
                dismiss_keyboard();
                if !steady {
                    motion::glide();
                }
                joins.set(join);
            },
        ))
        .child(dynamic(move || {
            let form = if joins.get() {
                let form = invite_form(session, link);
                form.when(steady, |v| v.h(px(height.get_untracked())))
            } else {
                room_form(session, None, draft).when(steady, |v| {
                    v.on_layout(move |frame: &Bounds<Points>| {
                        // Lower while the keyboard shows.
                        let tallest = height.get_untracked().max(frame.size.height.0);
                        height.set(tallest);
                    })
                })
            };
            motion::rise(form, 4.0, motion::BASE)
        }))
        .into_element()
}

/// Changes `room`, or makes a new one.
fn room_form(session: Session, room: Option<u32>, draft: RoomDraft) -> View {
    let RoomDraft {
        name,
        capacity,
        private,
    } = draft;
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
    let done = if room.is_some() { "保存" } else { "创建" };
    // An open room that becomes private with people in it.
    let closes = move || {
        private.get()
            && session.snapshot(|s| {
                let mut rooms = s.rooms.iter();
                rooms.any(|entry| {
                    Some(entry.id) == room && !entry.settings.private && !entry.members.is_empty()
                })
            })
    };
    let body = view()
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
        .child(when(closes, || {
            ui::hint("现在在房间里的人，以后也能进来。")
        }))
        .children(room.map(|room| {
            view()
                .gap_1()
                .child(ui::list_action(
                    Icon::Invite,
                    Variant::Secondary,
                    "邀请朋友",
                    move || session.invite(Some(room)),
                ))
                .child(ui::list_action(
                    Icon::Delete,
                    Variant::Danger,
                    "删除房间",
                    move || session.open(Dialog::DeleteRoom(room)),
                ))
        }));
    let bottom = answers(session, Variant::Primary, done, move || untracked(save));
    fitted(body, Some(bottom.into_element()))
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

fn kick(session: Session, sender: u32) -> AnyElement {
    let member = untracked(|| session.person(sender));
    let name = member.map(|member| member.account.name).unwrap_or_default();
    confirm(
        session,
        format!("把“{name}”移出房间？"),
        "对方仍然可以再次进入。",
        "移出房间",
        move || session.kick(sender),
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

/// The log leaves the device only this way, so the user learns first what is in it.
fn export_log(session: Session) -> AnyElement {
    let point = |shape, name, explanation| {
        view()
            .gap_1()
            .child(ui::label(shape, name))
            .child(ui::hint(explanation))
    };
    let body = view()
        .gap_4()
        .child(point(
            Icon::Log,
            "日志里有",
            "设备型号、系统版本、网络、电量和屏幕状态，什么时候在通话，以及声音的延迟和卡顿情况。",
        ))
        .child(point(
            Icon::Lock,
            "日志里没有",
            "昵称、房间名、服务器和 IP 地址、Wi-Fi 名、密码，也没有任何人说的话。",
        ))
        .child(ui::hint("Callio 不会自动上传日志。请只发给你信任的人。"));
    let export = move || {
        session.close();
        session.export_log();
    };
    framed(
        ui::modal_title("导出日志？", move || session.close()),
        body,
        Some(answers(session, Variant::Primary, "继续导出", export).into_element()),
    )
}

pub(super) fn confirm(
    session: Session,
    title: String,
    explanation: &'static str,
    action: &'static str,
    act: impl Fn() + 'static,
) -> AnyElement {
    framed(
        ui::modal_title(title, move || session.close()),
        view().child(ui::hint(explanation)),
        Some(answers(session, Variant::Danger, action, act).into_element()),
    )
}

fn invite(session: Session, room: Option<u32>, after: u64) -> AnyElement {
    let link = computed(move || session.invite_after(room, after));
    let body = view()
        .child(ui::hint("朋友粘贴这个链接就能注册，不用输入地址和指纹。"))
        .child(ui::copyable(move || link.get()))
        .child(ui::hint("7 天内有效，最多 10 人使用。"));
    let copy = ui::button(Variant::Primary, "复制链接", move || {
        if let Some(link) = link.get_untracked() {
            session.copy_invite(link);
        }
    })
    .disabled(move || link.with(Option::is_none));
    framed(
        ui::modal_title("邀请朋友", move || session.close()),
        body,
        Some(copy.into_element()),
    )
}

/// Opens a private room.
fn invite_form(session: Session, link: Signal<String>) -> View {
    let problem = signal(None::<SharedString>);
    let submit = move || {
        dismiss_keyboard();
        let sent = session.use_invite(&link.get_untracked());
        problem.set(sent.err().map(Into::into));
    };
    let body = view()
        .child(ui::hint("粘贴管理员发来的邀请链接，房间就会出现在列表里。"))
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
        ));
    let bottom = answers(session, Variant::Primary, "加入", submit);
    fitted(body, Some(bottom.into_element()))
}

/// Cancel and the action itself.
pub(super) fn answers(
    session: Session,
    variant: Variant,
    action: &'static str,
    act: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .gap_3()
        // At the lower edge where the panel is taller than this.
        .mt(auto())
        .child(ui::button(Variant::Secondary, "取消", move || session.close()).flex_1())
        .child(ui::button(variant, action, act).flex_1())
}

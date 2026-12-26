//! Everyone with an account, passwords, and the invites that still work.

use callio_client::{MIN_PASSWORD, OpenInvite, Person, Role, Secret};
use nsh_core::prelude::*;

use super::{
    dialogs::{answers, confirm, fitted, framed},
    role_name, who,
};
use crate::{
    session::{Dialog, Session},
    ui::{self, Icon, Variant, motion},
};

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;

/// The members and the invites, in two tabs.
pub(super) fn people(session: Session) -> AnyElement {
    let count = computed(move || session.snapshot(|s| s.people.as_ref().map(Vec::len)));
    let title = move || match count.get() {
        Some(count) => format!("成员（{count}）"),
        None => "成员".to_owned(),
    };
    // A phone's panel grows from the lower edge: with a height that follows the tab,
    // the tabs would jump away from the finger.
    let steady = !is_desktop();
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .when(steady, |v| v.h(px(560.0)).max_h(relative(1.0)))
        .child(ui::modal_title(title, move || session.close()))
        .child(ui::segments(
            "成员和邀请",
            [(false, "全部成员"), (true, "邀请记录")],
            move || session.lists_invites.get(),
            move |invites| {
                if !steady {
                    motion::glide();
                }
                session.lists_invites.set(invites);
            },
        ))
        .child(dynamic(move || {
            let list = if session.lists_invites.get() {
                invites(session)
            } else {
                members(session)
            };
            let invite = ui::button(Variant::Primary, "邀请朋友", move || {
                session.invite(None);
            });
            let content = fitted(list, Some(invite.mt(auto()).into_element()));
            let content = content.when(steady, |v| v.flex_1());
            motion::rise(content, 4.0, motion::BASE)
        }))
        .into_element()
}

fn members(session: Session) -> View {
    let people = computed(move || session.snapshot(|s| s.people.clone()));
    view().child(dynamic(move || match people.get() {
        None => waiting(),
        Some(people) => view()
            .gap_1()
            .children(people.into_iter().map(|person| line(session, person)))
            .into_element(),
    }))
}

/// Someone in the list. Only those whom the user may manage can be opened.
fn line(session: Session, person: Person) -> AnyElement {
    let Person { account, online } = person;
    let user = account.user;
    let about = format!(
        "{} · {}",
        role_name(account.role),
        if online { "在线" } else { "离线" }
    );
    let avatar = account.avatar;
    let name = stored(account.name.clone());
    let picture = ui::avatar(36.0, move || name.get(), move || session.picture(avatar));
    if untracked(|| session.outranks(account.role)) {
        let open = move || session.open(Dialog::Account(user));
        ui::person_action(picture, account.name, about, open).into_element()
    } else {
        ui::person_line(picture, account.name, about).into_element()
    }
}

fn waiting() -> AnyElement {
    view()
        .min_h(px(48.0))
        .items_center()
        .justify_center()
        .child(ui::spinner())
        .into_element()
}

/// What a manager can do about an account.
pub(super) fn account(session: Session, user: u32) -> AnyElement {
    let Some(first) = untracked(|| session.account_of(user)) else {
        return view().into_element();
    };
    let account = computed(move || session.account_of(user).unwrap_or_else(|| first.clone()));
    let is_admin = computed(move || account.with(|account| account.role == Role::Admin));
    let top = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(who(session, move || account.get()))
        .child(ui::bare_button(
            ui::Edge::Right,
            "关闭",
            ui::close(),
            move || session.close(),
        ));
    let body = view().child(
        view()
            .gap_1()
            .child(when(
                move || session.role() == Role::Owner,
                move || {
                    ui::switch(
                        Icon::Admin,
                        "管理员",
                        "可以管理房间、成员和邀请",
                        move || is_admin.get(),
                        move |on| {
                            let role = if on { Role::Admin } else { Role::Member };
                            session.set_role_in_list(user, role);
                        },
                    )
                },
            ))
            .child(ui::list_action(
                Icon::Key,
                Variant::Secondary,
                "重置密码",
                move || session.open(Dialog::ResetPassword(user)),
            ))
            .child(ui::list_action(
                Icon::RemoveAccount,
                Variant::Danger,
                "移除账号",
                move || session.open(Dialog::RemoveAccount(user)),
            )),
    );
    framed(top, body, None)
}

fn name_of(session: Session, user: u32) -> String {
    let account = untracked(|| session.account_of(user));
    account.map(|account| account.name).unwrap_or_default()
}

pub(super) fn remove_account(session: Session, user: u32) -> AnyElement {
    confirm(
        session,
        format!("移除“{}”？", name_of(session, user)),
        "账号会被删除，无法恢复。对方要用新的邀请重新注册。",
        "移除账号",
        move || session.remove_account(user),
    )
}

pub(super) fn reset_password(session: Session, user: u32) -> AnyElement {
    confirm(
        session,
        format!("重置“{}”的密码？", name_of(session, user)),
        "对方会在所有设备上退出登录，要用新密码重新登录。",
        "重置密码",
        move || session.reset_password(user),
    )
}

/// Shows the password that a reset gave.
pub(super) fn new_password(session: Session, user: u32, after: u64) -> AnyElement {
    let password = computed(move || session.password_after(user, after));
    let body = view()
        .child(ui::hint("把新密码发给对方，登录后可以自己修改。"))
        .child(ui::copyable(move || password.get()))
        .child(ui::hint("关闭后就看不到了，忘记时只能再重置一次。"));
    let copy = ui::button(Variant::Primary, "复制密码", move || {
        if let Some(password) = password.get_untracked() {
            session.copy_password(password);
        }
    })
    .disabled(move || password.with(Option::is_none));
    framed(
        ui::modal_title("新密码", move || session.close()),
        body,
        Some(copy.into_element()),
    )
}

pub(super) fn change_password(session: Session) -> AnyElement {
    let old = signal(String::new());
    let new = signal(String::new());
    let old_problem = signal(None::<SharedString>);
    let new_problem = signal(None::<SharedString>);
    let submit = move || {
        let (current, wanted) = (old.get_untracked(), new.get_untracked());
        let missing = current.is_empty().then(|| "请输入当前密码".into());
        let short = wanted.chars().count() < MIN_PASSWORD;
        let short = short.then(|| format!("密码至少 {MIN_PASSWORD} 位").into());
        let ready = missing.is_none() && short.is_none();
        batch(|| {
            old_problem.set(missing);
            new_problem.set(short);
        });
        if ready {
            dismiss_keyboard();
            session.change_password(Secret(current), Secret(wanted));
        }
    };
    let body = view()
        .child(ui::field(
            Icon::Lock,
            "当前密码",
            "",
            old,
            move || old_problem.get(),
            |input| input.masked(true).return_key_type(ReturnKeyType::Next),
        ))
        .child(ui::field(
            Icon::Password,
            "新密码",
            "至少 8 位",
            new,
            move || new_problem.get(),
            move |input| {
                input
                    .masked(true)
                    .return_key_type(ReturnKeyType::Done)
                    .on_submit(move |_: &str| submit())
            },
        ))
        .child(ui::hint("修改后，你的其他设备会退出登录。"));
    let bottom = answers(session, Variant::Primary, "修改", submit);
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(ui::modal_title("修改密码", move || session.close()))
        .child(fitted(body, Some(bottom.into_element())))
        .into_element()
}

/// The invites that still work, to take them back.
fn invites(session: Session) -> View {
    let invites = computed(move || session.snapshot(|s| s.invites.clone()));
    view().child(dynamic(move || match invites.get() {
        None => waiting(),
        Some(invites) if invites.is_empty() => ui::hint("没有还能用的邀请。").into_element(),
        Some(invites) => {
            let invites = invites.into_iter();
            view()
                .gap_1()
                .children(invites.map(|invite| open_invite(session, invite)))
                .into_element()
        }
    }))
}

fn open_invite(session: Session, invite: OpenInvite) -> View {
    let OpenInvite {
        id,
        room,
        uses,
        seconds,
    } = invite;
    let (shape, name) = match room {
        None => (Icon::Invite, "注册邀请".to_owned()),
        Some(room) => {
            let name = untracked(|| session.room_name(room)).unwrap_or_default();
            (Icon::Lock, format!("私有房间“{name}”"))
        }
    };
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .min_h(px(48.0))
        .child(ui::icon(shape, 24.0))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    ui::body(text(name))
                        .font_weight(FontWeight::MEDIUM)
                        .number_of_lines(1),
                )
                .child(ui::hint(format!("还能用 {uses} 次 · {}", expiry(seconds))).text_xs()),
        )
        .child(
            ui::quiet_button("撤销", move || session.revoke_invite(id))
                // Its text ends where the rows of other lists end.
                .mr(px(-12.0)),
        )
}

fn expiry(seconds: u64) -> String {
    if seconds >= DAY {
        format!("{} 天后过期", seconds.div_ceil(DAY))
    } else {
        format!("{} 小时后过期", seconds.div_ceil(HOUR).max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_rounds_up() {
        assert_eq!(expiry(7 * DAY - 5), "7 天后过期");
        assert_eq!(expiry(DAY - 1), "24 小时后过期");
        assert_eq!(expiry(0), "1 小时后过期");
    }
}

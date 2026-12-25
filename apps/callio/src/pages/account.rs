//! The account's part of the settings.

use nsh_core::prelude::*;

use super::who;
use crate::{
    session::{Dialog, Session},
    ui::{self, Icon, Variant},
};

pub(crate) fn account(session: Session) -> View {
    let account = move || session.snapshot(|s| s.account.clone().unwrap_or_default());
    let has_picture = move || account().avatar.is_some();
    let invite = signal(String::new());
    // A new field starts empty again.
    let round = signal(0_u32);
    let use_invite = move || {
        dismiss_keyboard();
        if session.use_invite(&invite.get_untracked()) {
            invite.set(String::new());
            round.update(|round| *round += 1);
        }
    };
    view()
        .child(who(session, account))
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(
                    icon_text(
                        Icon::Picture,
                        "更换头像",
                        Variant::Secondary,
                        move || {
                            session.pick_avatar();
                        },
                    )
                    .flex_1(),
                )
                .child(when(has_picture, move || {
                    ui::button(Variant::Secondary, "移除头像", move || {
                        session.remove_avatar();
                    })
                    .flex_1()
                })),
        )
        .child(
            view()
                .gap_1()
                .child(ui::label(Icon::Server, "服务器"))
                .child(ui::hint(move || {
                    format!("{} · {}", session.server_name(), session.server_host())
                })),
        )
        .child(
            view()
                .gap_1p5()
                .child(ui::label(Icon::Key, "收到私有房间的邀请"))
                .child(
                    view()
                        .flex_row()
                        .gap_3()
                        .child(dynamic(move || {
                            round.get();
                            ui::plain_field("邀请链接", "粘贴邀请链接", invite, || false)
                                .flex_1()
                                .min_w(px(0.0))
                                .return_key_type(ReturnKeyType::Go)
                                .on_submit(move |_: &str| use_invite())
                        }))
                        .child(ui::button(Variant::Secondary, "使用", use_invite)),
                ),
        )
        .child(when(
            move || session.role().manages(),
            move || {
                icon_text(
                    Icon::Invite,
                    "邀请朋友",
                    Variant::Secondary,
                    move || {
                        session.invite(None);
                    },
                )
            },
        ))
        .child(icon_text(
            Icon::SignOut,
            "退出登录",
            Variant::Danger,
            move || session.open(Dialog::SignOut),
        ))
}

pub(super) fn icon_text(
    shape: Icon,
    label: &'static str,
    variant: Variant,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let content = [
        ui::icon(shape, 24.0).into_element(),
        text(label).into_element(),
    ];
    ui::content_button(variant, content, on_press)
}

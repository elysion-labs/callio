//! The account's part of the settings.

use nsh_core::prelude::*;

use super::{icon_text, role_icon, role_name};
use crate::{
    session::{Dialog, Session},
    ui::{self, Icon, Variant},
};

pub(crate) fn account(session: Session) -> View {
    let account = move || session.snapshot(|s| s.account.clone().unwrap_or_default());
    let has_picture = move || account().avatar.is_some();
    let role = move || account().role;
    view()
        .child(
            view()
                .items_center()
                .pt_2()
                .child(ui::editable_avatar(
                    96.0,
                    move || account().name,
                    move || session.picture(account().avatar),
                    move || session.pick_avatar(),
                ))
                .child(
                    ui::heading(move || account().name)
                        .pt_3()
                        .number_of_lines(1),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .child(dynamic(move || {
                            role_icon(role()).map(|shape| ui::icon(shape, 20.0))
                        }))
                        .child(ui::hint(move || role_name(role()))),
                )
                .child(when(has_picture, move || {
                    ui::quiet_button("移除头像", move || session.remove_avatar())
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
                .flex_row()
                .gap_3()
                // At the lower edge where the panel is taller than this.
                .mt(auto())
                .child(when(
                    move || session.role().manages(),
                    move || {
                        icon_text(
                            Icon::Invite,
                            "邀请朋友",
                            Variant::Secondary,
                            move || session.invite(None),
                        )
                        .flex_1()
                        .min_w(px(0.0))
                    },
                ))
                .child(
                    icon_text(Icon::SignOut, "退出登录", Variant::Danger, move || {
                        session.open(Dialog::SignOut)
                    })
                    .flex_1()
                    .min_w(px(0.0)),
                ),
        )
}

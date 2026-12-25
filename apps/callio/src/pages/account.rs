//! The account's part of the settings.

use nsh_core::prelude::*;

use super::{icon_text, role_line, titled};
use crate::{
    session::{Dialog, Session},
    ui::{self, Icon, Variant},
};

const PICTURE: f32 = 56.0;

pub(crate) fn account(session: Session) -> View {
    let account = move || session.snapshot(|s| s.account.clone().unwrap_or_default());
    let has_picture = move || account().avatar.is_some();
    let picture = ui::editable_avatar(
        PICTURE,
        move || account().name,
        move || session.picture(account().avatar),
        move || session.pick_avatar(),
    );
    // As wide as the picture, so that the names line up.
    let server = view()
        .size(px(PICTURE))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .child(ui::icon(Icon::Server, 36.0));
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(titled(
                    picture,
                    move || account().name,
                    role_line(move || account().role),
                ))
                .child(when(has_picture, move || {
                    ui::quiet_button("移除头像", move || session.remove_avatar())
                })),
        )
        .child(view().flex_row().child(titled(
            server,
            move || session.server_name(),
            ui::hint(move || session.server_host()),
        )))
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

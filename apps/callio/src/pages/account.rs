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
    let picture = ui::avatar_button(
        36.0,
        move || account().name,
        move || session.picture(account().avatar),
        move || session.pick_avatar(),
    );
    let role = computed(move || account().role);
    view()
        .child(
            view()
                .gap_1()
                .child(
                    row(ui::label(Icon::Picture, "头像"))
                        // The button is small. All of its row does the same.
                        .on_press(move || session.pick_avatar())
                        .focusable(false)
                        .child(when(has_picture, move || {
                            ui::quiet_button("移除头像", move || session.remove_avatar())
                        }))
                        .child(picture),
                )
                .child(fact(Icon::Name, "名字", move || account().name))
                .child(dynamic(move || {
                    let role = role.get();
                    let shape = role_icon(role).unwrap_or(Icon::Members);
                    fact(shape, "身份", move || role_name(role).to_owned())
                }))
                .child(fact(Icon::Server, "服务器", move || {
                    session.server_name()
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

/// A line of the list: what it is at the left, what it has at the right.
fn row(label: View) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .min_h(px(44.0))
        .child(label)
        .child(view().flex_1())
}

fn fact(shape: Icon, name: &'static str, value: impl Fn() -> String + 'static) -> View {
    // Nothing else says to a screen reader what the value is.
    row(ui::label(shape, name).accessibility_elements_hidden(false)).child(
        ui::hint(value)
            .flex_shrink(1.0)
            .min_w(px(0.0))
            .number_of_lines(1),
    )
}

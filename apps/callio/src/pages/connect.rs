//! Where to connect and as whom.

use nsh_base::theme;
use nsh_core::prelude::*;

use super::column;
use crate::{
    session::Session,
    ui::{self, Icon, Tone, Variant, motion},
};

pub(crate) fn connect(session: Session) -> impl IntoElement {
    let form = session.form;
    let content = column()
        .gap_4()
        .py_6()
        .child(
            view()
                .gap_1()
                .child(
                    text("加入语音房间")
                        .text_xl()
                        .font_weight(FontWeight::MEDIUM)
                        .role(AccessibilityRole::Header),
                )
                .child(
                    text("服务器启动时会显示地址和证书指纹。")
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(ui::field(
            Icon::Server,
            "服务器地址",
            "voice.example.com",
            form.server,
            |input| input.keyboard_type(KeyboardType::Url),
        ))
        .child(ui::field(
            Icon::Fingerprint,
            "证书指纹",
            "64 位十六进制",
            form.fingerprint,
            // Letters without the suggestions of a Chinese keyboard.
            |input| input.keyboard_type(KeyboardType::Url),
        ))
        .child(ui::field(
            Icon::Name,
            "名字",
            "别人看到的名字",
            form.name,
            |input| input,
        ))
        .child(ui::field(
            Icon::Room,
            "房间号",
            "1",
            form.room,
            move |input| {
                input
                    .keyboard_type(KeyboardType::Number)
                    .return_key_type(ReturnKeyType::Go)
                    .on_submit(move |_: &str| session.join())
            },
        ))
        .child(when(
            move || session.error().is_some(),
            move || ui::notice(Tone::Error, move || session.error().unwrap_or_default()),
        ))
        .child(
            ui::button(Variant::Primary, "加入", move || {
                dismiss_keyboard();
                session.join();
            })
            .disabled(move || session.joining()),
        );
    scroll()
        .flex_1()
        .keyboard_dismiss_mode(KeyboardDismissMode::OnDrag)
        .keyboard_taps(KeyboardTaps::Handled)
        .child(
            motion::rise(content, 8.0, motion::SLOW).when(!is_desktop(), |v| {
                v.pt_safe_area_plus(px(24.0)).pb_safe_area_plus(px(24.0))
            }),
        )
}

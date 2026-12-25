//! The running call: who is there, how well it works, and the devices.

use callio_client::{AecKind, ConnectionState};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::column;
use crate::{
    session::Session,
    ui::{self, Icon, Tone, Variant, motion},
};

pub(crate) fn call(session: Session) -> impl IntoElement {
    let page = view()
        .flex_1()
        .min_h(px(0.0))
        .child(header(session))
        .child(
            scroll()
                .flex_1()
                .child(column().py_2().child(members(session))),
        )
        .child(controls(session));
    motion::rise(page, 8.0, motion::SLOW)
}

fn header(session: Session) -> impl IntoElement {
    column()
        .gap_3()
        .py_3()
        .when(!is_desktop(), |v| v.pt_safe_area_plus(px(12.0)))
        .child(
            text(move || format!("房间 {}", session.room()))
                .text_xl()
                .font_weight(FontWeight::MEDIUM)
                .role(AccessibilityRole::Header),
        )
        .child(notices(session))
}

/// Everything that keeps the call from working well, one line each.
fn notices(session: Session) -> impl IntoElement {
    let lines = computed(move || {
        session.snapshot(|s| {
            let mut lines = Vec::new();
            match s.connection {
                ConnectionState::Connecting => lines.push((Tone::Progress, "正在连接…".to_owned())),
                ConnectionState::Reconnecting { attempt } => lines.push((
                    Tone::Progress,
                    format!("连接已断开，正在重连（第 {attempt} 次）"),
                )),
                ConnectionState::Online if s.room.is_none() => {
                    lines.push((Tone::Progress, "正在加入房间…".to_owned()));
                }
                ConnectionState::Online | ConnectionState::Failed(_) => {}
            }
            if s.held {
                let message = "通话已暂停，结束电话后自动恢复".to_owned();
                lines.push((Tone::Warning, message));
            }
            if let Some(error) = &s.audio.input_error {
                lines.push((Tone::Warning, format!("麦克风不可用，仍可收听：{error}")));
            }
            if let Some(error) = &s.audio.output_error {
                lines.push((Tone::Warning, format!("无法播放声音：{error}")));
            }
            lines
        })
    });
    view().gap_2().child(each(
        lines,
        |(tone, message)| (*tone as u8, message.clone()),
        |line, _| {
            let (tone, message) = line.get_untracked();
            ui::notice(tone, message)
        },
    ))
}

fn members(session: Session) -> impl IntoElement {
    view()
        .rounded(move || theme().radius)
        .bg(move || theme().card)
        .child(each(
            move || session.members(),
            |(id, _)| *id,
            move |member, _| {
                let id = member.with_untracked(|(id, _)| *id);
                ui::member_row(
                    move || member.with(|(_, member)| member.clone()),
                    move || session.snapshot(|s| s.me == Some(id)),
                )
            },
        ))
}

fn controls(session: Session) -> impl IntoElement {
    let muted = computed(move || session.snapshot(|s| s.muted));
    let output = ui::device_select(
        Icon::Speaker,
        "扬声器",
        move || session.snapshot(|s| s.audio.devices.outputs.clone()),
        move || session.selection().output,
        move || session.snapshot(|s| s.audio.output.clone()),
        move |device| session.select_output(device),
    );
    // A phone's microphone follows its output.
    let input = is_desktop().then(|| {
        ui::device_select(
            Icon::Mic,
            "麦克风",
            move || session.snapshot(|s| s.audio.devices.inputs.clone()),
            move || session.selection().input,
            move || session.snapshot(|s| s.audio.input.clone()),
            move |device| session.select_input(device),
        )
    });
    column()
        .gap_3()
        .py_4()
        .when(!is_desktop(), |v| v.pb_safe_area_plus(px(16.0)))
        .child(input)
        .child(output)
        .child(
            text(move || {
                session.snapshot(|s| match s.audio.aec {
                    Some(AecKind::System) => "回声消除：系统",
                    Some(AecKind::Software) => "回声消除：软件",
                    None => "麦克风未开启",
                })
            })
            .text_xs()
            .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(
                    ui::content_button(
                        Variant::Secondary,
                        [
                            ui::swap(Icon::Mic, Icon::MicOff, muted).into_element(),
                            text(move || {
                                if muted.get() {
                                    "取消静音"
                                } else {
                                    "静音"
                                }
                            })
                            .into_element(),
                        ],
                        move || session.toggle_muted(),
                    )
                    .flex_1()
                    .when(is_desktop(), |b| b.tooltip(text(key_label("mod+shift+m")))),
                )
                .child(
                    ui::content_button(
                        Variant::Danger,
                        [
                            ui::icon(Icon::Leave).into_element(),
                            text("离开").into_element(),
                        ],
                        move || session.leave(),
                    )
                    .flex_1(),
                ),
        )
}

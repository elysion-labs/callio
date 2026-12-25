//! One file per page, and what surrounds them.

mod account;
mod dialogs;
mod onboarding;
mod room;
mod rooms;
mod settings;

use callio_client::{Account, ConnectionState, Role};
use nsh_core::prelude::*;

use crate::{
    session::{Page, Session},
    ui::{self, ButtonSize, Icon, Tone, Variant, motion},
};

/// The current page with the dialogs and messages over it.
pub(crate) fn shell(session: Session) -> impl IntoElement {
    on_back_press(move || session.go_back());
    let page = computed(move || session.page());
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(dynamic(move || {
            let content = match page.get() {
                Page::Welcome => onboarding::welcome(session),
                Page::FindServer => onboarding::find_server(session),
                Page::SignIn => onboarding::sign_in(session),
                Page::ChoosePicture => onboarding::choose_picture(session),
                Page::CheckSound => onboarding::check_sound(session),
                Page::Rooms => rooms::rooms(session),
                Page::Room => room::room(session),
            };
            let content = view().flex_1().min_h(px(0.0)).child(content);
            motion::rise(content, 8.0, motion::SLOW)
        }))
        .child(dialogs::host(session))
        .child(when(
            move || !session.dialog_open(),
            move || message(session),
        ))
}

/// The short message, over the dialog while one is open.
fn message(session: Session) -> impl IntoElement {
    dynamic(move || {
        session
            .toast()
            .map(|toast| ui::toast(toast.icon, toast.message, move || session.toast_leaving()))
    })
}

/// The bar at the top of a page.
fn header() -> View {
    view()
        .flex_row()
        .items_center()
        .gap_2p5()
        .px_4()
        .py_3()
        .when(!is_desktop(), |v| v.pt_safe_area_plus(px(12.0)))
}

/// A square grid of cards.
fn grid() -> View {
    view()
        .grid()
        .grid_template_columns("repeat(auto-fill, minmax(150px, 1fr))")
        .gap_3()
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
                    format!("连接断开，正在重连（第 {attempt} 次）"),
                )),
                ConnectionState::Online if s.room.is_some() && !s.joined => {
                    lines.push((Tone::Progress, "正在进入房间…".to_owned()));
                }
                ConnectionState::Online | ConnectionState::Failed(_) => {}
            }
            if s.room.is_none() {
                return lines;
            }
            if s.held {
                let message = "正在接电话，通话结束后自动恢复".to_owned();
                lines.push((Tone::Warning, message));
            }
            if let Some(error) = &s.audio.input_error {
                let message = format!("麦克风不可用，你仍然可以听：{error}");
                lines.push((Tone::Warning, message));
            }
            if let Some(error) = &s.audio.output_error {
                lines.push((Tone::Warning, format!("无法播放声音：{error}")));
            }
            lines
        })
    });
    when(
        move || lines.with(|lines| !lines.is_empty()),
        move || {
            view().px_4().pb_2().gap_2().child(each(
                lines,
                |(tone, message)| (*tone as u8, message.clone()),
                |line, _| {
                    let (tone, message) = line.get_untracked();
                    ui::notice(tone, message)
                },
            ))
        },
    )
}

/// The buttons of a running call.
fn call_buttons(session: Session, size: ButtonSize) -> [AnyElement; 3] {
    let muted = move || session.snapshot(|s| s.muted);
    let deafened = move || session.snapshot(|s| s.deafened);
    let icon = match size {
        ButtonSize::Small => 24.0,
        ButtonSize::Large => 30.0,
    };
    [
        ui::icon_button(
            size,
            move || if muted() { "取消静音" } else { "静音" },
            ui::swap(Icon::Mic, Icon::MicOff, icon, muted),
            muted,
            move || session.toggle_muted(),
        )
        .into_element(),
        ui::icon_button(
            size,
            move || {
                if deafened() {
                    "恢复声音"
                } else {
                    "关闭声音"
                }
            },
            ui::swap(Icon::Hear, Icon::HearOff, icon, deafened),
            deafened,
            move || session.toggle_deafened(),
        )
        .into_element(),
        ui::icon_button(
            size,
            "离开房间",
            ui::icon(Icon::Leave, icon),
            || false,
            move || session.leave(),
        )
        .into_element(),
    ]
}

/// A button with an icon before its text.
fn icon_text(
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

/// The icon of people with a special role.
fn role_icon(role: Role) -> Option<Icon> {
    match role {
        Role::Owner => Some(Icon::Owner),
        Role::Admin => Some(Icon::Admin),
        Role::Member => None,
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Owner => "所有者",
        Role::Admin => "管理员",
        Role::Member => "成员",
    }
}

/// Someone's picture and name with their role.
fn who(session: Session, account: impl Fn() -> Account + Copy + 'static) -> View {
    let picture = ui::avatar(
        48.0,
        move || account().name,
        move || session.picture(account().avatar),
    );
    titled(
        picture,
        move || account().name,
        role_line(move || account().role),
    )
}

/// Something round with a name and a line about it at its right.
fn titled(
    picture: impl IntoElement,
    name: impl Fn() -> String + 'static,
    about: impl IntoElement,
) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .flex_1()
        .min_w(px(0.0))
        .child(picture)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::heading(name).text_lg().number_of_lines(1))
                .child(about),
        )
}

fn role_line(role: impl Fn() -> Role + Copy + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .child(dynamic(move || {
            role_icon(role()).map(|shape| ui::icon(shape, 20.0))
        }))
        .child(ui::hint(move || role_name(role())))
}

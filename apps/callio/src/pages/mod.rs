//! One file per page, and what surrounds them.

mod account;
pub(crate) mod acts;
mod call_bar;
mod dialogs;
pub(crate) mod effects;
pub(crate) mod emojis;
mod listen;
mod onboarding;
mod people;
mod room;
mod rooms;
mod settings;
mod stage;
mod version;

use callio_client::{Account, ConnectionState, Role};
use nsh_core::prelude::*;

use crate::{
    session::{Page, Session},
    ui::{self, Icon, Tone, motion},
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
        .child(when(
            move || is_desktop() && !matches!(page.get(), Page::Rooms | Page::Room),
            ui::drag_strip,
        ))
        .child(call_bar::call_bar(session, page))
        .child(stage::stage(session))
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

/// The top of a page in one row: a title, something about it, and icons at the ends.
/// The window buttons of the desktops stand in the same row. What stands `beside` the title
/// belongs to it.
fn header(
    back: Option<AnyElement>,
    title: impl IntoReactive<SharedString>,
    about: impl IntoReactive<SharedString>,
    beside: Option<AnyElement>,
    actions: View,
) -> View {
    let names = view()
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .flex_row()
        .items_baseline()
        .gap_2()
        .child(
            ui::heading(title)
                .text_base()
                .flex_shrink(1.0)
                .number_of_lines(1),
        )
        // Where there is little room, the title stays whole for longer.
        .child(
            ui::hint(about)
                .text_xs()
                .flex_shrink(100.0)
                .min_w(px(0.0))
                .number_of_lines(1),
        );
    let bar = view().flex_row().items_center().gap_2();
    let bar = if is_desktop() {
        ui::beside_window_buttons(bar)
    } else {
        bar.px_4().pt_safe_area_plus(px(4.0))
    };
    let names = view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_1()
        .child(names)
        .children(beside);
    bar.children(back).child(names).child(actions.flex_row())
}

/// Below this width of the window, the cards are narrower than elsewhere.
const TWO_COLUMNS: f32 = 400.0;

/// A square grid of cards.
fn grid() -> View {
    view()
        .grid()
        .grid_template_columns(move || {
            // The smallest windows and phones have two columns too.
            if window().width < px(TWO_COLUMNS) {
                "repeat(2, minmax(0px, 1fr))"
            } else {
                "repeat(auto-fill, minmax(150px, 1fr))"
            }
        })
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
fn who(session: Session, account: impl Fn() -> Account + Copy + 'static) -> impl IntoElement {
    let role = move || account().role;
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .flex_1()
        .min_w(px(0.0))
        .child(ui::avatar(
            48.0,
            move || account().name,
            move || session.picture(account().avatar),
        ))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    ui::heading(move || account().name)
                        .text_lg()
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
                ),
        )
}

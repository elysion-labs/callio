//! The bar of the running call. It belongs to no page, so that it stays still while the
//! pages behind it change.

use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;

use super::emojis::{self, Dragged};
use crate::ui::Corners;

use crate::{
    session::{Dialog, Page, Session},
    ui::{self, Choice, Icon, motion},
};

/// The most buttons that the bar holds.
const MOST: f32 = 6.0;
/// The bar never gets wider than this while it says which room it is.
const LONG: f32 = 400.0;

/// Sizes of the bar. A thumb needs larger buttons than a pointer.
#[derive(Clone, Copy)]
struct Sizes {
    button: f32,
    icon: f32,
    held: f32,
    gap: f32,
    padding: f32,
    /// The row that says who plays, and its icon.
    row: f32,
    disc: f32,
    /// Of the text in that row, however long it is, so that the waves always have the
    /// same room.
    who: f32,
}

impl Sizes {
    /// What fits in the window. On a phone, the buttons get as large as [`MOST`] of
    /// them allow, so that they are as large for everyone.
    fn now() -> Self {
        if is_desktop() {
            Self {
                button: 44.0,
                icon: 24.0,
                held: 30.0,
                gap: 8.0,
                padding: 8.0,
                row: 26.0,
                disc: 24.0,
                who: 132.0,
            }
        } else {
            Self::on_phone(window().width.0)
        }
    }

    fn on_phone(window: f32) -> Self {
        let (gap, padding) = (6.0, 6.0);
        let inside = window - 2.0 * SIDES - 2.0 * padding - BORDERS;
        Self {
            button: ((inside + gap) / MOST - gap).clamp(44.0, 58.0).floor(),
            icon: 28.0,
            held: 36.0,
            gap,
            padding,
            row: 30.0,
            disc: 26.0,
            who: 144.0,
        }
    }

    /// A button and the gap before it.
    fn step(self) -> f32 {
        self.button + self.gap
    }

    /// The width of the bar around this many buttons.
    fn around(self, buttons: f32) -> f32 {
        buttons * self.step() - self.gap + 2.0 * self.padding + BORDERS
    }

    /// The width of the bar that says which room it is.
    fn long() -> f32 {
        if is_desktop() {
            320.0
        } else {
            (window().width.0 - 2.0 * SIDES).min(LONG)
        }
    }
}

/// What stays free beside the bar on a phone.
const SIDES: f32 = 12.0;
const BORDERS: f32 = 2.0;
/// Between the row that says who plays and the buttons.
const UNDER_ROW: f32 = 4.0;

/// What the last button does. Everyone has the first five.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sixth {
    Listen,
    RoomSettings,
    /// Both, in a menu.
    More,
}

impl Sixth {
    fn of(can_play: bool, manages: bool) -> Option<Self> {
        match (can_play, manages) {
            (true, true) => Some(Self::More),
            (true, false) => Some(Self::Listen),
            (false, true) => Some(Self::RoomSettings),
            (false, false) => None,
        }
    }
}

/// Only buttons inside the room, and above them who plays music. Elsewhere it grows and
/// says which room it is.
pub(crate) fn call_bar(session: Session, page: Memo<Page>) -> impl IntoElement {
    let inside = computed(move || page.get() == Page::Room);
    let shown = computed(move || {
        matches!(page.get(), Page::Rooms | Page::Room) && session.snapshot(|s| s.room.is_some())
    });
    when(shown, move || {
        let bar = element_ref();
        let last = stored(untracked(|| inside.get()));
        effect(move || {
            let inside = inside.get();
            if last.replace(inside) != inside {
                motion::stretch(bar);
            }
        });
        let sixth = computed(move || Sixth::of(session.can_play(), session.role().manages()));
        let width = move || match (inside.get(), sixth.get()) {
            (true, Some(_)) => Sizes::now().around(6.0),
            (true, None) => Sizes::now().around(5.0),
            (false, _) => Sizes::long(),
        };
        let buttons = view()
            .flex_row()
            .items_center()
            .justify_end()
            .child(about(session, inside))
            .child(mute(session))
            .child(deafen(session).ml(gap))
            .child(emojis(session, inside))
            .child(only_inside(inside, effects(session)))
            .child(leave(session).ml(gap))
            .child(dynamic(move || {
                sixth.get().map(|sixth| match sixth {
                    Sixth::Listen => only_inside(inside, listen(session)).into_element(),
                    Sixth::RoomSettings => {
                        only_inside(inside, room_settings(session)).into_element()
                    }
                    Sixth::More => place_inside(inside, more(session)).into_element(),
                })
            }));
        let content = view()
            .element_ref(&bar)
            .self_center()
            .overflow_hidden()
            .mb_4()
            .p(move || px(Sizes::now().padding))
            .w(move || px(width()))
            .corners(px(if is_desktop() { 18.0 } else { 20.0 }))
            .border_1()
            .border_color(move || theme().input)
            .bg(move || theme().popover)
            .when(!is_desktop(), |v| v.mb_safe_area_plus(px(12.0)))
            .child(playing(session, inside))
            .child(buttons);
        motion::rise(content, 8.0, motion::BASE)
    })
}

/// Who plays music to the room. It grows out of the bar, and a press sets the volume.
fn playing(session: Session, inside: Memo<bool>) -> impl IntoElement {
    let shown = computed(move || inside.get() && session.player().is_some());
    let row = when(shown, move || {
        let sizes = Sizes::now();
        let who = computed(move || SharedString::from(session.who_plays().unwrap_or_default()));
        let button = nsh_base::button()
            .on_press(ui::felt(move || session.open(Dialog::Listen)))
            .accessibility_label(move || {
                let does = if session.plays_to_room() {
                    "切换或停止"
                } else {
                    "调节音量"
                };
                Some(format!("{}，{does}", who.get()).into())
            })
            .h(px(sizes.row))
            .flex_row()
            .items_center()
            .gap_1()
            .pl(px(2.0))
            .pr_1p5()
            .corners(px(9.0))
            .map(|b| motion::smooth(b, motion::INSTANT))
            .hover(|s| s.bg(move || theme().secondary))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .active(|s| s.bg(move || theme().secondary).opacity(0.7))
            .child(motion::revolve(ui::icon(Icon::Disc, sizes.disc)))
            .child(
                ui::marquee(who, |who| {
                    who.text_size(px(if is_desktop() { 12.0 } else { 13.0 }))
                })
                .flex_shrink_0()
                .w(px(sizes.who))
                .mr_1(),
            );
        let waves = view().flex_1().min_w(px(0.0));
        let waves = if reduce_motion() {
            waves
        } else {
            waves.child(ui::spectrum(move || session.bands()))
        };
        button.child(waves).child(ui::opens())
    });
    let place = view()
        .overflow_hidden()
        .h(move || {
            px(if shown.get() {
                Sizes::now().row + UNDER_ROW
            } else {
                0.0
            })
        })
        .style_when(move || !shown.get(), |s| s.opacity(0.0))
        .child(row);
    motion::smooth(place, motion::BASE)
}

/// The room. A press goes there. It keeps its width while the bar closes over it, so
/// that its text does not wrap on the way.
fn about(session: Session, inside: Memo<bool>) -> impl IntoElement {
    let name = move || {
        let room = session.current_room();
        room.map(|room| room.settings.name).unwrap_or_default()
    };
    let joined = move || session.snapshot(|s| s.joined);
    let state = move || {
        if joined() {
            "通话中"
        } else {
            "正在连接"
        }
    };
    let button = nsh_base::button()
        .on_press(ui::felt(move || session.show(Page::Room)))
        .disabled(inside)
        .focusable(move || !inside.get())
        .accessibility_label(move || Some(format!("回到 {}", name()).into()))
        .min_h(px(44.0))
        .pl_1()
        .pr_2()
        .justify_center()
        .corners(move || theme().radius)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.7))
        .child(
            ui::body(text(name))
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1),
        )
        .child(text(state).text_xs().text_color(move || {
            if joined() {
                ui::success()
            } else {
                ui::warning()
            }
        }));
    let content = view()
        .flex_shrink_0()
        // Beside it are the three buttons that always show.
        .w(move || px(Sizes::long() - Sizes::now().around(3.0)))
        .accessibility_elements_hidden(inside)
        .style_when(inside, |s| s.opacity(0.0))
        .child(button);
    motion::smooth(content, motion::FAST)
}

/// A button that takes no room outside, where the bar shows the room instead.
fn only_inside(inside: Memo<bool>, button: ButtonElement) -> impl IntoElement {
    place_inside(inside, button.focusable(inside))
}

/// The place of something that takes no room outside.
fn place_inside(inside: Memo<bool>, content: impl IntoElement) -> impl IntoElement {
    let place = view()
        .flex_shrink_0()
        .w(move || {
            px(if inside.get() {
                Sizes::now().step()
            } else {
                0.0
            })
        })
        .accessibility_elements_hidden(move || !inside.get())
        .style_when(
            move || !inside.get(),
            |s| s.opacity(0.0).pointer_events(PointerEvents::None),
        )
        .child(view().ml(gap).child(content));
    motion::smooth(place, motion::FAST)
}

/// From a button to what shows above the whole bar.
fn over_bar(session: Session) -> Points {
    let sizes = Sizes::now();
    let row = if session.player().is_some() {
        sizes.row + UNDER_ROW
    } else {
        0.0
    };
    px(sizes.padding + row + 8.0)
}

/// One of the bar's buttons.
fn key(
    session: Session,
    label: impl IntoReactive<SharedString>,
    content: impl IntoElement,
    off: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    ui::icon_button(label, move || over_bar(session), content, off, on_press)
        .size(|| px(Sizes::now().button))
}

fn gap() -> Points {
    px(Sizes::now().gap)
}

fn mute(session: Session) -> ButtonElement {
    let muted = move || session.snapshot(|s| s.muted);
    key(
        session,
        move || if muted() { "取消静音" } else { "静音" },
        ui::swap(Icon::Mic, Icon::MicOff, Sizes::now().icon, muted),
        muted,
        move || session.toggle_muted(),
    )
}

fn deafen(session: Session) -> ButtonElement {
    let deafened = move || session.snapshot(|s| s.deafened);
    key(
        session,
        move || {
            if deafened() {
                "恢复声音"
            } else {
                "关闭声音"
            }
        },
        ui::swap(Icon::Hear, Icon::HearOff, Sizes::now().icon, deafened),
        deafened,
        move || session.toggle_deafened(),
    )
}

/// Holds what the user is about to throw, which can be dragged at someone from here. A
/// press puts it down.
fn emojis(session: Session, inside: Memo<bool>) -> impl IntoElement {
    let held = computed(move || session.in_hand());
    let button = key(
        session,
        move || match held.get() {
            Some(emoji) => format!("放下{}", emojis::name(emoji)),
            None => "表情".to_owned(),
        },
        dynamic(move || {
            let shown = held.get().map_or_else(
                || ui::icon(Icon::Emoji, Sizes::now().icon).into_element(),
                |emoji| ui::emoji(emoji, Sizes::now().held).into_element(),
            );
            motion::pop(view().child(shown))
        }),
        || false,
        move || match held.get_untracked() {
            Some(_) => session.put_down(),
            None => session.open(Dialog::Emojis),
        },
    );
    view()
        .drag_value(DragValue::new(Dragged))
        .drag_preview(dynamic(move || {
            held.get().map(|emoji| ui::emoji(emoji, 48.0))
        }))
        .child(only_inside(inside, button))
}

fn effects(session: Session) -> ButtonElement {
    key(
        session,
        "音效",
        ui::icon(Icon::Effects, Sizes::now().icon),
        || false,
        move || session.open(Dialog::Effects),
    )
}

fn leave(session: Session) -> ButtonElement {
    key(
        session,
        "离开房间",
        ui::icon(Icon::Leave, Sizes::now().icon),
        || false,
        move || session.leave(),
    )
}

fn listen(session: Session) -> ButtonElement {
    key(
        session,
        "一起听",
        ui::icon(Icon::Listen, Sizes::now().icon),
        || false,
        move || session.listen(),
    )
}

/// Listening together and the settings of the room.
fn more(session: Session) -> impl IntoElement {
    ui::menu_key(
        "更多",
        ui::icon(Icon::More, Sizes::now().icon),
        || px(Sizes::now().button),
        move || over_bar(session),
        [
            Choice {
                icon: Icon::Listen,
                name: "一起听",
                on_choose: Box::new(move || session.listen()),
            },
            Choice {
                icon: Icon::RoomSettings,
                name: "房间设置",
                on_choose: Box::new(move || open_settings(session)),
            },
        ],
    )
}

fn open_settings(session: Session) {
    if let Some(room) = untracked(|| session.current_room()) {
        session.open(Dialog::Room(room.id));
    }
}

fn room_settings(session: Session) -> ButtonElement {
    key(
        session,
        "房间设置",
        ui::icon(Icon::RoomSettings, Sizes::now().icon),
        || false,
        move || open_settings(session),
    )
}

#[cfg(test)]
mod tests {
    use super::Sizes;

    #[test]
    fn six_buttons_fit_on_every_phone() {
        for window in [336.0, 360.0, 393.0, 412.0, 430.0, 800.0] {
            let sizes = Sizes::on_phone(window);
            assert!(sizes.around(6.0) <= window, "{window}");
            assert!((44.0..=58.0).contains(&sizes.button), "{window}");
        }
        assert!(Sizes::on_phone(360.0).button >= 48.0);
    }
}

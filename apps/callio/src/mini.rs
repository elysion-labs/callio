//! A small bar on the desktop that shows who speaks while the app's window is closed.

use callio_client::Member;
use nsh_core::{
    desktop::{WindowAttributes, WindowFrame, WindowFrameStyle, WindowKind, WindowPosition},
    element::desktop::{current_window, display, displays, window as app_window},
    geometry::{point, size},
    prelude::*,
};

use crate::{
    session::Session,
    ui::{self, Icon},
};

/// More people than this become a number.
const SHOWN: usize = 6;
const AVATAR: f32 = 28.0;
/// Leaves room for the green edges.
const GAP: f32 = 6.0;
const PADDING: f32 = 10.0;
/// The number of people.
const COUNT: f32 = 48.0;
const HEIGHT: f32 = 48.0;
/// Between the bar and the edges of the screen, at first.
const MARGIN: f32 = 16.0;

/// How wide the bar is for so many people.
fn width(people: usize) -> Points {
    let places = if people > SHOWN { SHOWN + 1 } else { people };
    #[expect(clippy::cast_precision_loss, reason = "at most the places")]
    let places = places as f32;
    px(2.0 * PADDING + places * (AVATAR + GAP) + COUNT)
}

/// Stands on the desktop during a call while only the icon beside the clock is left.
pub(crate) fn window(session: Session) -> impl IntoElement {
    let wanted = computed(move || {
        session.window_hidden.get()
            && session.preferences(|p| p.mini_window)
            && session.current_room().is_some()
    });
    // Made anew each time, for the displays there are then.
    when(move || wanted.get(), move || bar_window(session))
}

fn bar_window(session: Session) -> impl IntoElement {
    let width = width(untracked(|| session.members().len()));
    let screen = untracked(displays).into_iter().find(|d| d.primary);
    let place = screen.map_or_else(Default::default, |screen| {
        let area = screen.visible_bounds;
        let right = area.origin.x + area.size.width;
        point(right - width - px(MARGIN), area.origin.y + px(MARGIN))
    });
    let mut attributes = WindowAttributes::default();
    attributes.frame = Some(WindowFrameStyle::None);
    attributes.resizable = Some(false);
    attributes.closable = Some(false);
    attributes.focusable = Some(false);
    attributes.transparent = Some(true);
    attributes.shadow = Some(false);
    // A panel is a tool window over all others. It has no parent, which could hide it.
    app_window()
        .id("mini")
        .kind(WindowKind::Panel)
        .title("Callio 悬浮窗")
        .default_size(size(width, px(HEIGHT)))
        .default_position(WindowPosition::At(place))
        .restore_bounds(true)
        .attributes(attributes)
        .content(move || {
            let members = computed(move || session.members());
            fit(members);
            ui::preview(bar(session, members), move || people(session, members))
        })
}

/// Keeps the window as wide as its people need. On the right half of the screen its right
/// edge stays where it is, so that it never grows out of the screen.
fn fit(members: Memo<Vec<Member>>) {
    let window = current_window();
    let wanted = computed(move || width(members.with(Vec::len)));
    effect(move || {
        let wanted = wanted.get();
        let Some(state) = window.state() else {
            return;
        };
        let (left, now) = (state.bounds.origin.x, state.bounds.size.width);
        // The system rounds to whole pixels.
        if (now.0 - wanted.0).abs() <= 1.0 {
            return;
        }
        let screen = untracked(|| display(state.display?)).map(|d| d.visible_bounds);
        let on_the_right = screen
            .is_some_and(|area| left.0 + now.0 / 2.0 > area.origin.x.0 + area.size.width.0 / 2.0);
        window.set_bounds(WindowFrame {
            x: on_the_right.then(|| left + now - wanted),
            width: Some(wanted),
            ..WindowFrame::default()
        });
    });
}

fn bar(session: Session, members: Memo<Vec<Member>>) -> View {
    let shown =
        computed(move || members.with(|m| m.iter().take(SHOWN).cloned().collect::<Vec<_>>()));
    let more = move || members.with(|m| m.len().saturating_sub(SHOWN));
    let more_speak = move || {
        members.with(|m| {
            let mut others = m.iter().skip(SHOWN);
            others.any(|member| session.snapshot(|s| s.speaking.contains(&member.sender)))
        })
    };
    ui::bar()
        .px(px(PADDING))
        .gap(px(GAP))
        .child(each(
            shown,
            |member| member.sender,
            move |member, _| face(session, member, AVATAR, true),
        ))
        .child(when(
            move || more() > 0,
            move || ui::ring(ui::more_people(AVATAR, more), more_speak, true),
        ))
        .child(
            ui::hint(move || format!("{} 人", members.with(Vec::len)))
                .text_xs()
                .tabular_nums()
                .flex_1()
                .text_center()
                .number_of_lines(1),
        )
}

fn face(session: Session, member: ReadSignal<Member>, side: f32, dims: bool) -> View {
    let sender = member.with_untracked(|m| m.sender);
    let avatar = ui::avatar(
        side,
        move || member.with(|m| m.account.name.clone()),
        move || session.picture(member.with(|m| m.account.avatar)),
    );
    let speaks = move || session.snapshot(|s| s.speaking.contains(&sender));
    ui::ring(avatar, speaks, dims)
}

/// Everyone in the room, one line each.
fn people(session: Session, members: Memo<Vec<Member>>) -> impl IntoElement {
    let room = move || {
        let room = session.current_room();
        room.map(|room| room.settings.name).unwrap_or_default()
    };
    view()
        .test_id("mini-people")
        .overflow_hidden()
        .w(px(220.0))
        .py_3()
        .gap_2()
        .child(
            ui::body(text(room))
                .px_3()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1),
        )
        .child(
            scroll()
                .max_h(px(320.0))
                .child(view().px_3().py_1().gap_3().child(each(
                    members,
                    |member| member.sender,
                    move |member, _| person(session, member),
                ))),
        )
}

fn person(session: Session, member: ReadSignal<Member>) -> impl IntoElement {
    let sender = member.with_untracked(|m| m.sender);
    let muted = move || member.with(|m| m.presence.muted);
    let deafened = move || member.with(|m| m.presence.deafened);
    let speaks = move || session.snapshot(|s| s.speaking.contains(&sender));
    let name = move || {
        let name = member.with(|m| m.account.name.clone());
        if session.snapshot(|s| s.me == Some(sender)) {
            format!("{name}（我）")
        } else {
            name
        }
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(face(session, member, 24.0, false))
        .child(
            ui::body(text(name))
                .flex_1()
                .min_w(px(0.0))
                .number_of_lines(1),
        )
        .child(when(deafened, || ui::icon(Icon::HearOff, 18.0)))
        .child(when(muted, || ui::icon(Icon::MicOff, 18.0)))
        .child(when(
            move || speaks() && !muted(),
            || ui::icon(Icon::Speaking, 18.0),
        ))
}

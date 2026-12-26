//! The app's icon beside the clock. It keeps a call going after the window was closed.

use nsh_core::{
    element::desktop::{MenuItem, WindowRef, on_reopen, quit, set_tray, tray},
    prelude::*,
};

use crate::session::Session;

/// What the icon tells about the call.
#[derive(Clone, PartialEq)]
struct Call {
    room: String,
    muted: bool,
    deafened: bool,
}

/// Shows the icon while the user wants it, and the window when the app is opened again.
pub(crate) fn follow(session: Session, window: &WindowRef) {
    let window = window.clone();
    let show = move || {
        session.window_hidden.set(false);
        window.focus();
    };
    on_reopen(show.clone());

    // The snapshot changes far more often than this.
    let call = computed(move || {
        let room = session.current_room()?;
        let (muted, deafened) = session.snapshot(|s| (s.muted, s.deafened));
        Some(Call {
            room: room.settings.name,
            muted,
            deafened,
        })
    });
    let wanted = computed(move || session.preferences(|p| p.tray));
    effect(move || {
        set_tray(wanted.get().then(|| {
            let call = call.get();
            let show = show.clone();
            tray()
                .tooltip(tooltip(call.as_ref()))
                .menu(menu(session, call.as_ref(), show.clone()))
                .on_click(move |_| show())
        }));
    });
}

fn tooltip(call: Option<&Call>) -> String {
    match call {
        None => "Callio".to_owned(),
        Some(call) if call.deafened => format!("Callio · {} · 声音已关", call.room),
        Some(call) if call.muted => format!("Callio · {} · 麦克风已关", call.room),
        Some(call) => format!("Callio · {}", call.room),
    }
}

fn menu(session: Session, call: Option<&Call>, show: impl Fn() + 'static) -> Vec<MenuItem> {
    let mut items = vec![MenuItem::new("打开 Callio").on_select(show)];
    if let Some(call) = call {
        items.extend([
            MenuItem::separator(),
            MenuItem::new("麦克风")
                .checked(!call.muted)
                .on_select(move || session.toggle_muted()),
            MenuItem::new("声音")
                .checked(!call.deafened)
                .on_select(move || session.toggle_deafened()),
            MenuItem::new(format!("离开“{}”", call.room)).on_select(move || session.leave()),
        ]);
    }
    items.extend([MenuItem::separator(), MenuItem::new("退出").on_select(quit)]);
    items
}

//! The board of sound effects that everyone in the room hears.

use callio_client::Effect;
use nsh_core::prelude::*;

use crate::{
    session::Session,
    ui::{self, Icon},
};

const COLUMNS: usize = 4;

/// How an effect shows, and its name.
pub(crate) fn face(effect: Effect) -> (Icon, &'static str) {
    match effect {
        Effect::Applause => (Icon::Applause, "掌声"),
        Effect::DrumRoll => (Icon::DrumRoll, "军鼓"),
        Effect::Rimshot => (Icon::Rimshot, "冷笑话"),
        Effect::Gong => (Icon::Gong, "铜锣"),
        Effect::Fanfare => (Icon::Fanfare, "胜利"),
        Effect::SadTrombone => (Icon::SadTrombone, "遗憾"),
        Effect::AirHorn => (Icon::AirHorn, "气笛"),
        Effect::Suspense => (Icon::Suspense, "悬疑"),
        Effect::Correct => (Icon::Correct, "答对"),
        Effect::Wrong => (Icon::Wrong, "答错"),
        Effect::Coins => (Icon::Coins, "金币"),
        Effect::Laser => (Icon::Laser, "激光"),
        Effect::Spring => (Icon::Spring, "弹簧"),
        Effect::Duck => (Icon::Duck, "鸭子"),
        Effect::Fart => (Icon::Fart, "放屁"),
        Effect::Crickets => (Icon::Crickets, "冷场"),
    }
}

/// It stays open, so that one effect can follow another.
pub(super) fn board(session: Session) -> View {
    let rows = Effect::ALL.chunks(COLUMNS).map(|row| {
        let pads = row.iter().map(|&effect| {
            let (shape, name) = face(effect);
            ui::pad(
                ui::icon(shape, 32.0),
                name,
                move || session.plays(effect),
                move || session.play_effect(effect),
            )
        });
        view().flex_row().gap_2().children(pads)
    });
    view().child(view().gap_2().children(rows))
}

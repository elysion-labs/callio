//! The emoji that people in a room show each other.

use callio_client::Emoji;
use nsh_core::prelude::*;

use crate::{session::Session, ui};

const COLUMNS: usize = 4;

pub(crate) fn name(emoji: Emoji) -> &'static str {
    match emoji {
        Emoji::ThumbsUp => "赞",
        Emoji::Heart => "爱心",
        Emoji::Joy => "笑哭",
        Emoji::Love => "喜欢",
        Emoji::Cry => "大哭",
        Emoji::Wow => "惊讶",
        Emoji::Angry => "生气",
        Emoji::Think => "思考",
        Emoji::Sleep => "困了",
        Emoji::Cool => "酷",
        Emoji::Plead => "求求",
        Emoji::Eyes => "围观",
        Emoji::Wave => "挥手",
        Emoji::Clap => "鼓掌",
        Emoji::Party => "庆祝",
        Emoji::Poo => "便便",
    }
}

/// It closes with the choice, so that nothing covers the avatar where the emoji shows.
pub(super) fn board(session: Session) -> View {
    let rows = Emoji::ALL.chunks(COLUMNS).map(|row| {
        let pads = row.iter().map(|&emoji| {
            ui::pad(
                ui::emoji(emoji, 36.0),
                name(emoji),
                || false,
                move || session.send_emoji(emoji),
            )
        });
        view().flex_row().gap_2().children(pads)
    });
    view().child(view().gap_2().children(rows))
}

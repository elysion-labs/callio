//! The emoji that people in a room show each other and throw at each other.

use callio_client::Emoji;
use nsh_core::prelude::*;

use crate::{
    session::{Session, Shelf},
    ui,
};

/// Marks a drag of the emoji that the user holds.
#[derive(Debug, Clone, Copy)]
pub(super) struct Dragged;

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
        Emoji::Rofl => "笑翻",
        Emoji::Sweat => "尴尬",
        Emoji::Kiss => "飞吻",
        Emoji::PartyFace => "派对",
        Emoji::Clown => "小丑",
        Emoji::Skull => "笑死",
        Emoji::MindBlown => "炸裂",
        Emoji::Salute => "敬礼",
        Emoji::Vomit => "吐了",
        Emoji::Fire => "火",
        Emoji::Hundred => "满分",
        Emoji::Pray => "拜托",
        Emoji::BrokenHeart => "心碎",
        Emoji::Watermelon => "吃瓜",
        Emoji::Bomb => "炸弹",
        Emoji::Tomato => "番茄",
        Emoji::Egg => "鸡蛋",
        Emoji::Pie => "奶油派",
        Emoji::Splash => "泼水",
        Emoji::Slipper => "拖鞋",
        Emoji::Hammer => "锤子",
        Emoji::Lightning => "闪电",
        Emoji::Snow => "雪球",
        Emoji::Rose => "玫瑰",
        Emoji::KissMark => "亲亲",
        Emoji::Money => "撒钱",
        Emoji::Firecracker => "鞭炮",
    }
}

/// It closes with the choice, so that nothing covers the avatars where the emoji go.
pub(super) fn board(session: Session) -> View {
    let shelf = move || session.shelf.get();
    view()
        .child(ui::segments(
            "表情的种类",
            [(Shelf::Show, "表情"), (Shelf::Throw, "互动")],
            shelf,
            move |chosen| session.shelf.set(chosen),
        ))
        .child(dynamic(move || match shelf() {
            Shelf::Show => rows(session, false, 7),
            Shelf::Throw => rows(session, true, 5),
        }))
}

/// Those that hit have their names, and are taken in hand. The others go up from the
/// user's own avatar.
fn rows(session: Session, hits: bool, columns: usize) -> View {
    // Seven keys in a row need the room on a phone.
    let gap = move || {
        px(if window().width < px(440.0) {
            8.0
        } else {
            12.0
        })
    };
    let emojis = Emoji::ALL.into_iter().filter(|emoji| emoji.hits() == hits);
    let emojis: Vec<_> = emojis.collect();
    let rows = emojis.chunks(columns).map(|row| {
        let keys = row.iter().map(|&emoji| {
            let key = ui::emoji_key(
                emoji,
                name(emoji),
                hits,
                move || session.in_hand() == Some(emoji),
                move || {
                    if hits {
                        session.take(emoji);
                    } else {
                        session.send_emoji(emoji);
                    }
                },
            );
            view().flex_1().min_w(px(0.0)).child(key)
        });
        view().flex_row().gap(gap).children(keys)
    });
    view().gap(gap).children(rows)
}

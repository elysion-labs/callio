//! The emoji that people in a room show each other and throw at each other.

use std::cell::Cell;

use callio_client::Emoji;
use nsh_core::{PointerEvents, prelude::*};

use crate::{
    session::{Session, Shelf},
    ui::{self, motion},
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

/// Between two emoji, which lie flat.
const GAP: f32 = 2.0;
/// Both kinds are as tall, so that nothing moves when the other one shows.
const BOARD: f32 = 210.0;
/// How far the other kind comes from the side of its tab.
const WAY: f32 = 32.0;

/// It closes with the choice, so that nothing covers the avatars where the emoji go.
pub(super) fn emojis(session: Session) -> AnyElement {
    let shelf = move || session.shelf.get();
    let shown = Cell::new(None);
    let board = dynamic(move || {
        let now = shelf();
        let board = rows(now, move |emoji| option(session, emoji).into_element());
        let before = shown.replace(Some(now)).filter(|&before| before != now);
        // The dialog brings the first one.
        let Some(before) = before.filter(|_| !reduce_motion()) else {
            return view().child(board);
        };
        let way = if now == Shelf::Throw { WAY } else { -WAY };
        let leaving = rows(before, |emoji| {
            ui::tray_emoji_still(emoji, name(emoji), emoji.hits()).into_element()
        });
        let leaving = leaving
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .pointer_events(PointerEvents::None)
            .accessibility_elements_hidden(true);
        view()
            .child(motion::slide_away(leaving, -way))
            .child(motion::slide(board, way))
    });
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(ui::modal_title("表情", move || session.close()))
        .child(ui::segments(
            "表情的种类",
            [(Shelf::Show, "表情"), (Shelf::Throw, "互动")],
            shelf,
            move |chosen| session.shelf.set(chosen),
        ))
        .child(ui::tray(view().child(board)))
        .into_element()
}

/// Those that hit have their names, and are taken in hand. The others go up from the
/// user's own avatar.
fn option(session: Session, emoji: Emoji) -> impl IntoElement {
    ui::tray_emoji(
        emoji,
        name(emoji),
        emoji.hits(),
        move || session.in_hand() == Some(emoji),
        move || {
            if emoji.hits() {
                session.take(emoji);
            } else {
                session.send_emoji(emoji);
            }
        },
    )
}

fn rows(shelf: Shelf, cell: impl Fn(Emoji) -> AnyElement) -> View {
    let (hits, columns) = match shelf {
        Shelf::Show => (false, 7),
        Shelf::Throw => (true, 5),
    };
    let emojis = Emoji::ALL.into_iter().filter(|emoji| emoji.hits() == hits);
    let emojis: Vec<_> = emojis.collect();
    let rows = emojis.chunks(columns).map(|row| {
        let cells = row.iter().map(|&emoji| cell(emoji));
        view().flex_row().flex_1().gap(px(GAP)).children(cells)
    });
    view().h(px(BOARD)).gap(px(GAP)).children(rows)
}

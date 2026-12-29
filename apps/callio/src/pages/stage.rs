//! Where emoji float and fly, over the page and under the dialogs. Nothing on it can be
//! pressed.

use callio_client::Emoji;
use nsh_core::prelude::*;

use super::acts::{Actor, Look, Scene};
use crate::{
    session::Session,
    ui::{self, Art, motion},
};

pub(super) fn stage(session: Session) -> impl IntoElement {
    let corner = element_ref();
    session.set_stage(corner);
    view()
        .element_ref(&corner)
        .absolute()
        .inset_0()
        .overflow_hidden()
        .pointer_events(PointerEvents::None)
        .accessibility_elements_hidden(true)
        .child(each(
            move || session.scenes(),
            |scene: &Scene| scene.number,
            |scene, _| {
                let actors = scene.get_untracked().actors();
                view()
                    .absolute()
                    .inset_0()
                    .children(actors.into_iter().map(actor))
            },
        ))
}

fn actor(actor: Actor) -> View {
    let Actor {
        look,
        size,
        at: (x, y),
        delay,
        time,
        moves,
    } = actor;
    // Words are wider than high.
    let width = match look {
        Look::Art(_) => size,
        Look::Word(_) => 6.0 * size,
    };
    let place = view()
        .absolute()
        .left(px(x - width / 2.0))
        .top(px(y - size / 2.0))
        .w(px(width))
        .items_center()
        .child(match look {
            Look::Art(art) => ui::art(art, size).into_element(),
            Look::Word(word) => ui::cheer(word, size).into_element(),
        });
    motion::act(place, delay, time, moves)
}

/// What it leaves on the avatar for a while, and how large that is on an avatar of 58.
pub(super) fn stain(emoji: Emoji) -> Option<(Art, f32)> {
    Some(match emoji {
        Emoji::Bomb | Emoji::Lightning => (Art::Scorch, 88.0),
        Emoji::Tomato => (Art::TomatoSplat, 78.0),
        Emoji::Egg => (Art::EggSplat, 78.0),
        Emoji::Poo => (Art::PooSplat, 78.0),
        Emoji::Pie => (Art::CreamSplat, 82.0),
        Emoji::Splash => (Art::WaterSplat, 92.0),
        Emoji::Snow => (Art::SnowSplat, 78.0),
        Emoji::CatPaw => (Art::PawPrint, 46.0),
        Emoji::KissMark => (Art::Emoji(emoji), 38.0),
        _ => return None,
    })
}

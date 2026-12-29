//! The show for the new year. Its times are those of its sound.

use std::f32::consts::{PI, TAU};

use callio_client::party::{BEAT, LAST_CALL, LEAP, LENGTH, RUN, SCROLLS};
use nsh_core::{animation::MotionChannel, prelude::*};

use crate::{
    session::Session,
    ui::{self, Art, Unrolls, motion},
};

/// How many values a second describe a motion.
const RATE: f32 = 30.0;
/// The last part, in which all of it fades, in seconds.
const FADE: f32 = 1.0;
const TITLE: f32 = SCROLLS[2] + 0.9;
/// The dance begins with the tune.
const DANCE: f32 = SCROLLS[2] + 0.3;
/// From one step of the run to the next, as the hooves sound.
const STEP: f32 = 0.3;

type Value = Box<dyn Fn(f32) -> f32>;

pub(super) fn festival(session: Session) -> impl IntoElement {
    when(
        move || session.celebrates(),
        move || ui::celebration("新年快乐", move || session.end_celebration(), show()),
    )
}

/// Moves `element` from one time of the show to another. Each value depends on the
/// seconds since then.
fn play<E: Element>(element: E, from: f32, to: f32, moves: Vec<(MotionChannel, Value)>) -> E {
    if reduce_motion() {
        return element;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the show is short"
    )]
    let steps = ((to - from) * RATE) as u16;
    let moves = moves.into_iter().map(|(channel, value)| {
        let at = |step| (to - from) * f32::from(step) / f32::from(steps);
        (channel, (0..=steps).map(|step| value(at(step))).collect())
    });
    motion::act(
        element,
        1_000.0 * from,
        1_000.0 * (to - from),
        moves.collect(),
    )
}

fn show() -> View {
    let size = untracked(window);
    // Everything fits the smallest window and grows with larger ones.
    let unit = (size.width.0 / 350.0)
        .min(size.height.0 / 560.0)
        .clamp(0.7, 1.7);
    let still = reduce_motion();
    let middle = view()
        .w(px(168.0 * unit))
        .items_center()
        .justify_end()
        .child(sheep(unit, size.width.0));
    let paper = |words, unrolls, from| unroll(words, 25.0 * unit, unrolls, from);
    let stage = view()
        .absolute()
        .inset_0()
        .items_center()
        .justify_center()
        .gap(px(14.0 * unit))
        .child(paper("羊羊得意", Unrolls::Right, SCROLLS[0]))
        .child(
            view()
                .flex_row()
                .items_stretch()
                .child(paper("金羊跃岁千门喜", Unrolls::Down, SCROLLS[1]))
                .child(middle)
                .child(paper("烟火迎春万户欢", Unrolls::Down, SCROLLS[2])),
        )
        .child(title(unit));
    let sky = (!still).then(ui::fireworks).flatten();
    let all = view()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .accessibility_elements_hidden(true)
        .child(ui::night())
        .children(sky.map(|sky| view().absolute().inset_0().child(sky)))
        .child(stage);
    let shown = |t: f32| (t / 0.6).min((LENGTH - t) / FADE).clamp(0.0, 1.0);
    play(
        all,
        0.0,
        LENGTH,
        vec![(MotionChannel::Opacity, Box::new(shown))],
    )
}

/// A paper that opens from its first word on. What shows moves one way and what is on it
/// the other, so that the words stay where they are.
fn unroll(words: &'static str, size: f32, unrolls: Unrolls, from: f32) -> View {
    const TIME: f32 = 0.9;
    let paper = ui::paper(words, size, unrolls);
    let (channel, long) = match unrolls {
        Unrolls::Down => (MotionChannel::TranslateY, paper.height),
        Unrolls::Right => (MotionChannel::TranslateX, paper.width),
    };
    let left = |t: f32| (1.0 - (t / TIME).min(1.0)).powi(3);
    let to = from + TIME;
    let sheet = play(
        paper.sheet,
        from,
        to,
        vec![(channel, Box::new(move |t| long * left(t)))],
    );
    let opening = play(
        view().overflow_hidden().child(sheet),
        from,
        to,
        vec![(channel, Box::new(move |t| -long * left(t)))],
    );
    let end = if reduce_motion() { long } else { 0.0 };
    let rod = view().absolute().inset_0().child(paper.rod);
    let rod = match unrolls {
        Unrolls::Down => rod.top(px(end)),
        Unrolls::Right => rod.left(px(end)),
    };
    let rod = play(
        rod,
        from - 0.2,
        to,
        vec![
            (
                channel,
                Box::new(move |t| long * (1.0 - left((t - 0.2).max(0.0)))),
            ),
            (MotionChannel::Opacity, Box::new(|t| (t / 0.2).min(1.0))),
        ],
    );
    view()
        .w(px(paper.width))
        .h(px(paper.height))
        .flex_shrink_0()
        .child(view().absolute().inset_0().overflow_hidden().child(opening))
        .child(rod)
}

/// The year between two fine lines, and the wish in the hand of the papers below it.
fn title(unit: f32) -> View {
    let year = view()
        .flex_row()
        .items_center()
        .gap(px(10.0 * unit))
        .child(ui::golden_line(44.0 * unit))
        .child(ui::golden("2027", 14.0 * unit))
        .child(ui::golden_line(44.0 * unit));
    let year = play(
        year,
        TITLE,
        TITLE + 0.6,
        vec![
            (MotionChannel::Opacity, Box::new(|t| t / 0.6)),
            (
                MotionChannel::ScaleX,
                Box::new(|t| 1.0 - 0.6 * (1.0 - t / 0.6).powi(3)),
            ),
        ],
    );
    let words = ["新", "年", "快", "乐"];
    let words = words.into_iter().zip(0_u8..).map(|(word, at)| {
        let from = TITLE + 0.3 + 0.16 * f32::from(at);
        // Set down like a stamp.
        play(
            view().child(ui::brushed(word, 40.0 * unit)),
            from,
            from + 0.5,
            vec![
                (MotionChannel::Opacity, Box::new(|t| (t / 0.25).min(1.0))),
                (
                    MotionChannel::Scale,
                    Box::new(|t| 1.0 + 0.7 * (1.0 - t / 0.5).powi(3)),
                ),
            ],
        )
    });
    view()
        .items_center()
        .gap(px(4.0 * unit))
        .child(year)
        .child(view().flex_row().gap(px(12.0 * unit)).children(words))
}

/// It runs in, leaps, and dances in its party clothes.
fn sheep(unit: f32, width: f32) -> View {
    let side = 176.0 * unit;
    let ground = view().w(px(side)).h(px(side)).items_center().justify_end();
    if reduce_motion() {
        return ground.child(ui::art(Art::SheepParty, side));
    }
    let place = || view().absolute().inset_0().items_center().justify_end();
    let high = 95.0 * unit;

    let start = -(width / 2.0 + side);
    let time = LEAP - RUN;
    let hop = move |t: f32| (PI * t / STEP).sin().abs();
    // Up it goes at the end.
    let leap = move |t: f32| ((t - time + 0.3) / 0.3).clamp(0.0, 1.0);
    let runner = play(
        place().child(ui::art(Art::SheepLarge, 0.8 * side)),
        RUN,
        LEAP + 0.05,
        vec![
            (
                MotionChannel::Opacity,
                Box::new(move |t| if t < 0.01 || t > time { 0.0 } else { 1.0 }),
            ),
            (
                MotionChannel::TranslateX,
                Box::new(move |t| start * (1.0 - (t / time).min(1.0)).powf(1.25)),
            ),
            (
                MotionChannel::TranslateY,
                Box::new(move |t| {
                    let up = leap(t);
                    -16.0 * unit * hop(t) * (1.0 - up) - high * up * (2.0 - up)
                }),
            ),
            (
                MotionChannel::Rotate,
                Box::new(move |t| 8.0 * (TAU * t / STEP).sin() * (1.0 - leap(t)) - 18.0 * leap(t)),
            ),
        ],
    );

    let (dance, end) = (DANCE - LEAP, LAST_CALL - LEAP);
    // From 0 on the ground to 1 at the top of a hop.
    let height = move |t: f32| {
        let beat = if t < dance {
            return 0.0;
        } else if t < end {
            ((t - dance) / BEAT).fract()
        } else {
            ((t - end) / 0.8).fract()
        };
        4.0 * beat * (1.0 - beat)
    };
    let dancer = play(
        place().child(ui::art(Art::SheepParty, side)),
        LEAP,
        LENGTH,
        vec![
            (
                MotionChannel::Opacity,
                Box::new(|t| if t < 0.01 { 0.0 } else { 1.0 }),
            ),
            (
                MotionChannel::Scale,
                Box::new(|t| {
                    let t = (t / 0.35).min(1.0);
                    0.55 + 0.45 * t + 0.35 * (PI * t).sin() * t
                }),
            ),
            (
                MotionChannel::TranslateY,
                Box::new(move |t| {
                    let fall = (t / 0.45).min(1.0);
                    -high * (1.0 - fall * fall) - 34.0 * unit * height(t)
                }),
            ),
            (
                MotionChannel::ScaleY,
                Box::new(move |t| {
                    // It lands softly.
                    let landing = (1.0 - (t - 0.52).abs() / 0.12).max(0.0);
                    let dances = if t > dance {
                        (1.0 - 3.0 * height(t)).max(0.0)
                    } else {
                        0.0
                    };
                    1.0 - 0.16 * landing - 0.1 * dances
                }),
            ),
            (
                MotionChannel::Rotate,
                Box::new(move |t| {
                    if t < dance {
                        3.0 * (TAU * t / 1.7).sin()
                    } else {
                        8.0 * (PI * (t - dance) / BEAT).sin()
                    }
                }),
            ),
        ],
    );

    let puffs = (0..9_u8).map(|puff| {
        let angle = TAU * f32::from(puff) / 9.0;
        let size = unit * (18.0 + 5.0 * f32::from(puff % 3));
        let (x, y) = (100.0 * unit * angle.cos(), 80.0 * unit * angle.sin());
        play(
            place().justify_center().child(ui::art(Art::Wool, size)),
            LEAP - 0.05,
            LEAP + 0.9,
            vec![
                (
                    MotionChannel::Opacity,
                    Box::new(|t| {
                        if t <= 0.0 {
                            0.0
                        } else {
                            (2.0 - 2.1 * t).clamp(0.0, 1.0)
                        }
                    }),
                ),
                (
                    MotionChannel::TranslateX,
                    Box::new(move |t| x * (1.0 - (-4.0 * t).exp())),
                ),
                (
                    MotionChannel::TranslateY,
                    Box::new(move |t| y * (1.0 - (-4.0 * t).exp()) - high + 70.0 * unit * t * t),
                ),
                (
                    MotionChannel::Rotate,
                    Box::new(move |t| 90.0 * t * angle.cos()),
                ),
            ],
        )
    });
    let calls = [
        (LEAP + 0.15, 1.0),
        (LAST_CALL, -1.0),
        (LAST_CALL + 0.8, 1.0),
    ];
    let calls = calls.map(|(from, side)| {
        play(
            place()
                .justify_start()
                .child(ui::cheer("咩～", 27.0 * unit)),
            from,
            from + 1.2,
            vec![
                (
                    MotionChannel::Opacity,
                    Box::new(|t| (t / 0.1).min((1.2 - t) / 0.4).clamp(0.0, 1.0)),
                ),
                (
                    MotionChannel::Scale,
                    Box::new(|t| {
                        let t = (t / 0.3).min(1.0);
                        0.4 + 0.6 * t + 0.5 * (PI * t).sin() * t
                    }),
                ),
                (
                    MotionChannel::TranslateX,
                    Box::new(move |_| side * 48.0 * unit),
                ),
                (
                    MotionChannel::TranslateY,
                    Box::new(move |t| -20.0 * unit - 22.0 * unit * t),
                ),
                (MotionChannel::Rotate, Box::new(move |_| 10.0 * side)),
            ],
        )
    });
    ground
        .child(runner)
        .children(puffs)
        .child(dancer)
        .children(calls)
}

//! What happens on the [stage](super::stage) for each emoji, as plain data.

use std::f32::consts::{PI, TAU};

use callio_client::Emoji;
use fastrand::Rng;
use nsh_core::animation::MotionChannel;

use crate::ui::Art;

/// When something thrown hits, in milliseconds.
#[expect(clippy::cast_precision_loss, reason = "under a second")]
const HIT: f32 = Emoji::FLIGHT.as_millis() as f32;
/// Enough values that the straight lines between them look like curves.
const STEPS: u8 = 24;

/// The middle of an avatar, in points from the corner of the stage.
pub(crate) type Place = (f32, f32);

/// What happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    /// It leaves the avatar and floats away.
    Rise(Emoji),
    /// It flies from one to the other and does what it does.
    Throw(Emoji),
    /// Two hands meet between them.
    HighFive,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Scene {
    /// The number of its event.
    pub(crate) number: u64,
    pub(crate) act: Act,
    pub(crate) from: Place,
    pub(crate) to: Place,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Look {
    Art(Art),
    Word(&'static str),
}

/// One picture that moves and is gone at its end.
#[derive(Debug, Clone)]
pub(crate) struct Actor {
    pub(crate) look: Look,
    pub(crate) size: f32,
    /// Where its middle is while nothing moves it.
    pub(crate) at: Place,
    pub(crate) delay: f32,
    pub(crate) time: f32,
    pub(crate) moves: Vec<(MotionChannel, Vec<f32>)>,
}

impl Actor {
    /// Shows from `delay` for `time` milliseconds and fades out at the end.
    fn new(art: Art, size: f32, at: Place, delay: f32, time: f32) -> Self {
        let actor = Self {
            look: Look::Art(art),
            size,
            at,
            delay,
            time,
            moves: Vec::new(),
        };
        actor.fading(0.7)
    }

    /// Fades from `start` on, a share of its time.
    fn fading(self, start: f32) -> Self {
        self.moving(MotionChannel::Opacity, move |t| {
            if t <= 0.0 {
                0.0
            } else {
                ((1.0 - t) / (1.0 - start)).min(1.0)
            }
        })
    }

    /// Lets `channel` follow `value` for shares of its time from 0 to 1.
    fn moving(mut self, channel: MotionChannel, value: impl Fn(f32) -> f32) -> Self {
        self.moves.retain(|(moved, _)| *moved != channel);
        let steps = 0..=STEPS;
        let values = steps.map(|step| value(f32::from(step) / f32::from(STEPS)));
        self.moves.push((channel, values.collect()));
        self
    }

    /// Follows `x` and `y`, in points from where it is.
    fn along(self, x: impl Fn(f32) -> f32, y: impl Fn(f32) -> f32) -> Self {
        self.moving(MotionChannel::TranslateX, x)
            .moving(MotionChannel::TranslateY, y)
    }

    fn turning(self, degrees: f32) -> Self {
        self.moving(MotionChannel::Rotate, |t| degrees * t)
    }

    /// Grows past its size and settles, in the first `share` of its time.
    fn popping(self, share: f32) -> Self {
        self.moving(MotionChannel::Scale, move |t| pop(t / share))
    }
}

/// From small past the full size to it, for `t` from 0 to 1.
fn pop(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    0.2 + 0.8 * t + 0.45 * (PI * t).sin() * t
}

impl Scene {
    /// How long all of it takes, in milliseconds.
    pub(crate) fn time(&self) -> f32 {
        let actors = self.actors();
        actors.iter().map(|a| a.delay + a.time).fold(0.0, f32::max)
    }

    pub(crate) fn actors(&self) -> Vec<Actor> {
        let rng = &mut Rng::with_seed(self.number);
        match self.act {
            Act::Rise(emoji) => vec![rise(rng, emoji, self.from, 0.0)],
            Act::Throw(emoji) => throw(rng, emoji, self.from, self.to),
            Act::HighFive => high_five(rng, self.from, self.to),
        }
    }
}

/// A number between `from` and `to`.
fn between(rng: &mut Rng, from: f32, to: f32) -> f32 {
    from + (to - from) * rng.f32()
}

fn rise(rng: &mut Rng, emoji: Emoji, at: Place, delay: f32) -> Actor {
    let drift = between(rng, -14.0, 14.0);
    let side = if rng.bool() { 1.0 } else { -1.0 };
    // It fades before it would leave the window over the first row.
    let height = (at.1 - 34.0).clamp(44.0, 150.0);
    let sway = move |t: f32| side * (TAU * 1.3 * t).sin();
    Actor::new(Art::Emoji(emoji), 46.0, at, delay, 2_800.0)
        .fading(0.6)
        .popping(0.16)
        .along(
            move |t| drift * t + 9.0 * t.sqrt() * sway(t),
            move |t| -height * t,
        )
        .moving(MotionChannel::Rotate, move |t| 9.0 * sway(t))
}

/// Something flies in an arc and is gone where it arrives.
fn flight(art: Art, from: Place, to: Place, spin: f32, time: f32) -> Actor {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    // As high as the window lets it, over the middle of the way.
    let room = f32::midpoint(from.1, to.1) - 28.0;
    let arc = (50.0 + 0.2 * dx.hypot(dy)).min(room.max(24.0));
    let spin = if dx < 0.0 { -spin } else { spin };
    Actor::new(art, 46.0, from, 0.0, time)
        .fading(0.97)
        .popping(0.3)
        .along(move |t| dx * t, move |t| dy * t - 4.0 * arc * t * (1.0 - t))
        .turning(spin)
}

/// A flash at one place that is over soon.
fn flash(art: Art, size: f32, at: Place, delay: f32, time: f32) -> Actor {
    Actor::new(art, size, at, delay, time)
        .fading(0.5)
        .popping(0.35)
}

/// `count` pieces fly out in all directions and fall.
fn spray(
    rng: &mut Rng,
    art: Art,
    count: u8,
    sizes: (f32, f32),
    reach: f32,
    at: Place,
) -> Vec<Actor> {
    let pieces = (0..count).map(|piece| {
        let angle = TAU * (f32::from(piece) + between(rng, -0.3, 0.3)) / f32::from(count);
        let reach = reach * between(rng, 0.6, 1.1);
        let (x, y) = (reach * angle.cos(), reach * angle.sin() - 0.45 * reach);
        let time = between(rng, 550.0, 800.0);
        Actor::new(art, between(rng, sizes.0, sizes.1), at, HIT, time)
            .along(
                move |t| x * (2.0 - t) * t,
                move |t| y * (2.0 - t) * t + 0.9 * reach * t * t,
            )
            .turning(between(rng, -200.0, 200.0))
    });
    pieces.collect()
}

/// `count` pieces come down slowly from above someone.
fn rain(rng: &mut Rng, arts: &[Art], count: u8, sizes: (f32, f32), at: Place) -> Vec<Actor> {
    let pieces = (0..count).map(|piece| {
        let art = arts[usize::from(piece) % arts.len()];
        let top = (at.0 + between(rng, -58.0, 58.0), at.1 - 95.0);
        let delay = HIT + 80.0 * f32::from(piece);
        let (swing, turn) = (between(rng, 6.0, 13.0), between(rng, 0.0, TAU));
        let time = between(rng, 1_100.0, 1_500.0);
        Actor::new(art, between(rng, sizes.0, sizes.1), top, delay, time)
            .along(move |t| swing * (turn + 1.6 * TAU * t).sin(), |t| 165.0 * t)
            .moving(MotionChannel::Rotate, move |t| {
                2.2 * swing * (turn + 1.6 * TAU * t).cos()
            })
    });
    pieces.collect()
}

/// Stars that circle over a head that was hit.
fn stars(at: Place, delay: f32) -> Vec<Actor> {
    let stars = (0..3_u8).map(|star| {
        let start = f32::from(star) / 3.0;
        let angle = move |t: f32| TAU * (start + 2.0 * t);
        let over = (at.0, at.1 - 30.0);
        Actor::new(Art::Star, 20.0, over, delay, 1_900.0)
            .fading(0.8)
            .along(
                move |t| 30.0 * angle(t).cos(),
                move |t| 8.0 * angle(t).sin(),
            )
            .moving(MotionChannel::Scale, move |t| 1.0 + 0.25 * angle(t).sin())
    });
    stars.collect()
}

/// Someone runs along the ground, faster and faster, and hops `hops` times. It looks to
/// the right, or to the left if `side` is -1.
fn run(art: Art, size: f32, from: Place, to: Place, side: f32, hops: f32) -> Actor {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    // Takes a small step back first.
    let way = |t: f32| t * t * (1.35 * t - 0.35);
    Actor::new(art, size, from, 0.0, HIT)
        .fading(0.97)
        .along(
            move |t| dx * way(t),
            move |t| dy * way(t) - 13.0 * (hops * PI * t).sin().abs(),
        )
        .moving(MotionChannel::ScaleX, move |_| side)
        .moving(MotionChannel::Rotate, move |t| {
            side * 9.0 * (2.0 * hops * PI * t).sin()
        })
}

/// How far a second actor begins before the first one is gone, so that neither blinks.
const OVERLAP: f32 = 40.0;

fn throw(rng: &mut Rng, emoji: Emoji, from: Place, to: Place) -> Vec<Actor> {
    let art = Art::Emoji(emoji);
    let flying = |spin| flight(art, from, to, spin, HIT);
    let mut actors = Vec::new();
    match emoji {
        Emoji::Clap => {
            actors.push(flying(0.0));
            // Three claps, as they are heard.
            let clapping = Actor::new(art, 58.0, to, HIT, 1_000.0).fading(0.75).moving(
                MotionChannel::Scale,
                |t| {
                    if t < 0.6 {
                        1.18 - 0.36 * (5.0 * PI * t).sin().abs()
                    } else {
                        1.0
                    }
                },
            );
            actors.push(clapping);
            actors.extend(spray(rng, Art::Sparkles, 6, (14.0, 22.0), 62.0, to));
        }
        Emoji::Bomb => {
            actors.push(flying(300.0));
            actors.extend(spray(
                rng,
                Art::Emoji(Emoji::Fire),
                11,
                (16.0, 30.0),
                88.0,
                to,
            ));
            actors.push(flash(Art::Blast, 138.0, to, HIT, 520.0));
        }
        Emoji::Tomato => {
            actors.push(flying(420.0));
            actors.extend(spray(rng, Art::TomatoDrop, 11, (7.0, 18.0), 66.0, to));
        }
        Emoji::Egg => {
            actors.push(flying(540.0));
            actors.extend(spray(rng, Art::Shell, 6, (12.0, 19.0), 62.0, to));
            actors.extend(spray(rng, Art::CreamDrop, 6, (6.0, 12.0), 54.0, to));
        }
        Emoji::Poo => {
            actors.push(flying(180.0));
            actors.extend(spray(rng, Art::PooDrop, 10, (8.0, 18.0), 58.0, to));
        }
        Emoji::Pie => {
            actors.push(flying(360.0));
            actors.extend(spray(rng, Art::CreamDrop, 11, (8.0, 18.0), 60.0, to));
        }
        Emoji::Splash => {
            actors.push(flying(0.0));
            actors.extend(spray(rng, Art::WaterDrop, 14, (10.0, 24.0), 84.0, to));
        }
        Emoji::Slipper => {
            actors.push(flying(720.0));
            let side = if to.0 < from.0 { 1.0 } else { -1.0 };
            let bounced = Actor::new(art, 46.0, to, HIT, 800.0)
                .along(move |t| side * 80.0 * t, |t| -150.0 * t + 260.0 * t * t)
                .turning(side * 540.0);
            actors.push(bounced);
            actors.extend(stars(to, HIT + 100.0));
        }
        Emoji::Hammer => {
            // It strikes from the upper right.
            let raised = (to.0 + 27.0, to.1 - 22.0);
            actors.push(flight(art, from, raised, 360.0, HIT - 90.0));
            let swinging = Actor::new(art, 58.0, raised, HIT - 90.0, 760.0)
                .fading(0.85)
                .moving(MotionChannel::Rotate, |t| {
                    // Down at 90, 310 and 530 ms.
                    let since = (760.0 * t - 90.0) / 220.0;
                    if since < 2.0 {
                        62.0 * (PI * since).sin().abs() - 44.0
                    } else {
                        -44.0
                    }
                });
            actors.push(swinging);
            actors.extend(stars(to, HIT + 440.0));
        }
        Emoji::Lightning => {
            let above = (to.0, (to.1 - 105.0).max(26.0));
            actors.push(flight(art, from, above, 0.0, HIT - 90.0));
            let strike = Actor::new(art, 124.0, (to.0, to.1 - 42.0), HIT - 90.0, 620.0)
                .moving(MotionChannel::Opacity, |t| match t {
                    t if t <= 0.0 || (0.3..0.38).contains(&t) => 0.0,
                    t if t < 0.6 => 1.0,
                    t => (1.0 - t) / 0.4,
                })
                .moving(MotionChannel::TranslateY, |t| {
                    -60.0 * (1.0 - t / 0.145).max(0.0)
                });
            actors.push(strike);
            actors.extend(spray(rng, art, 7, (12.0, 20.0), 70.0, to));
        }
        Emoji::Snow => {
            actors.push(flying(300.0));
            actors.extend(spray(rng, art, 12, (5.0, 13.0), 62.0, to));
        }
        Emoji::Rose => {
            actors.push(flying(0.0));
            actors.push(flash(art, 62.0, to, HIT, 1_300.0).fading(0.7));
            actors.extend(rain(rng, &[Art::PinkHeart, art], 12, (14.0, 24.0), to));
        }
        Emoji::KissMark => {
            actors.push(flying(0.0));
            for heart in 0..7_u8 {
                let delay = HIT + 110.0 * f32::from(heart);
                let (x, swing) = (between(rng, -34.0, 34.0), between(rng, 4.0, 9.0));
                let size = between(rng, 14.0, 26.0);
                let floating = Actor::new(Art::PinkHeart, size, to, delay, 1_200.0)
                    .fading(0.5)
                    .popping(0.2)
                    .along(
                        move |t| x * t.sqrt() + swing * (TAU * t).sin(),
                        |t| -85.0 * t,
                    );
                actors.push(floating);
            }
        }
        Emoji::Money => {
            actors.push(flying(360.0));
            actors.extend(rain(rng, &[art], 13, (24.0, 34.0), to));
        }
        Emoji::Firecracker => {
            actors.push(flying(360.0));
            let jumping = Actor::new(art, 46.0, to, HIT, 1_000.0).along(
                |t| 9.0 * (41.0 * t).sin(),
                |t| -12.0 * (29.0 * t).sin().abs(),
            );
            actors.push(jumping);
            for bang in 0..13_u8 {
                let at = (
                    to.0 + between(rng, -40.0, 40.0),
                    to.1 + between(rng, -40.0, 40.0),
                );
                let size = if bang == 12 {
                    92.0
                } else {
                    between(rng, 26.0, 46.0)
                };
                let delay = HIT + 75.0 * f32::from(bang);
                actors.push(flash(Art::Impact, size, at, delay, 280.0));
            }
        }
        Emoji::Sheep => {
            let side = if to.0 < from.0 { -1.0 } else { 1.0 };
            // Its horns touch the avatar.
            let there = (to.0 - side * 46.0, to.1 + 4.0);
            actors.push(run(art, 84.0, from, there, side, 3.0));
            let thrown_back = Actor::new(art, 84.0, there, HIT - OVERLAP, 1_300.0)
                .along(
                    move |t| -side * 34.0 * (2.0 - t) * t,
                    |t| {
                        let hop = (t / 0.35).min(1.0);
                        -26.0 * (PI * hop).sin()
                    },
                )
                .moving(MotionChannel::ScaleX, move |_| side)
                .moving(MotionChannel::Rotate, move |t| {
                    -side * 16.0 * (PI * (t / 0.35).min(1.0)).sin()
                });
            actors.push(thrown_back);
            let touch = (to.0 - side * 14.0, to.1);
            actors.push(flash(Art::Impact, 112.0, touch, HIT, 420.0));
            actors.extend(spray(rng, Art::Wool, 10, (10.0, 24.0), 78.0, touch));
            actors.extend(stars(to, HIT + 220.0));
        }
        Emoji::CatPaw => {
            let over = (to.0, to.1 - 46.0);
            actors.push(flight(art, from, over, 0.0, HIT - 90.0));
            let patting = Actor::new(art, 74.0, over, HIT - 90.0 - OVERLAP, 960.0).moving(
                MotionChannel::TranslateY,
                |t| {
                    // Down as each pat is heard, 220 ms apart.
                    let since = (960.0 * t - 90.0 - OVERLAP) / 220.0;
                    if since < 2.5 {
                        34.0 * (PI * since).cos().abs() - 6.0
                    } else {
                        -6.0 - 24.0 * (since - 2.5)
                    }
                },
            );
            actors.push(patting);
        }
        Emoji::Fish => {
            actors.push(flight(art, from, to, 360.0, HIT));
            // Past the face each time it is heard, 200 ms apart.
            let swing = |t: f32| (PI * (1_000.0 * t - OVERLAP).max(0.0) / 200.0).sin();
            let slapping = Actor::new(art, 70.0, to, HIT - OVERLAP, 1_000.0)
                .fading(0.8)
                .along(move |t| 38.0 * swing(t), move |t| -8.0 * swing(t).abs())
                .moving(MotionChannel::Rotate, move |t| 40.0 * swing(t));
            actors.push(slapping);
            actors.extend(spray(rng, Art::WaterDrop, 9, (8.0, 16.0), 70.0, to));
            actors.extend(stars(to, HIT + 650.0));
        }
        Emoji::Duck => {
            const TIME: f32 = 1_440.0;
            let side = if to.0 < from.0 { -1.0 } else { 1.0 };
            let head = (to.0, to.1 - 34.0);
            actors.push(flight(art, from, head, 0.0, HIT));
            // On the head again after 420 and 740 ms, then down at its side.
            let up = |ms: f32| match ms {
                ms if ms < 420.0 => 4.0 * 46.0 * (ms / 420.0) * (1.0 - ms / 420.0),
                ms if ms < 740.0 => {
                    let t = (ms - 420.0) / 320.0;
                    4.0 * 28.0 * t * (1.0 - t)
                }
                ms => {
                    let t = (ms - 740.0) / 700.0;
                    90.0 * t - 200.0 * t * t
                }
            };
            let bouncing = Actor::new(art, 46.0, head, HIT, TIME)
                .along(
                    move |t| side * 80.0 * (t * TIME / 740.0 - 1.0).max(0.0),
                    move |t| -up(t * TIME),
                )
                .moving(MotionChannel::ScaleY, move |t| {
                    if t * TIME < 800.0 {
                        0.72 + 0.28 * (up(t * TIME) / 12.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    }
                })
                .moving(MotionChannel::Rotate, move |t| {
                    side * 200.0 * (t * TIME / 740.0 - 1.0).max(0.0)
                });
            actors.push(bouncing);
        }
        Emoji::Bubble => {
            const TIME: f32 = 1_500.0;
            actors.push(flying(0.0));
            let wobble = |t: f32| 0.07 * (TAU * 4.0 * t).sin() * (1.0 - 0.6 * t);
            let around = Actor::new(art, 104.0, to, HIT - OVERLAP, TIME + OVERLAP)
                .fading(0.97)
                .moving(MotionChannel::TranslateY, |t| -5.0 * (PI * 2.0 * t).sin())
                .moving(MotionChannel::ScaleX, move |t| {
                    pop(t / 0.16) * (1.0 + wobble(t))
                })
                .moving(MotionChannel::ScaleY, move |t| {
                    pop(t / 0.16) * (1.0 - wobble(t))
                });
            actors.push(around);
            let mut burst = spray(rng, art, 9, (9.0, 20.0), 82.0, to);
            burst.extend(spray(rng, Art::WaterDrop, 7, (7.0, 13.0), 64.0, to));
            for drop in &mut burst {
                drop.delay += TIME;
            }
            actors.extend(burst);
        }
        Emoji::Corgi => {
            const TIME: f32 = 1_500.0;
            let side = if to.0 < from.0 { -1.0 } else { 1.0 };
            let there = (to.0 - side * 58.0, to.1 + 4.0);
            actors.push(run(art, 72.0, from, there, side, 4.0));
            // It has turned round, and bumps twice, 260 ms apart.
            let bump = |t: f32| {
                let since = (t * TIME - OVERLAP) / 260.0;
                if since < 1.5 {
                    (PI * since).cos().abs()
                } else {
                    0.0
                }
            };
            let wag = |t: f32| (TAU * 6.0 * t).sin();
            let bumping = Actor::new(Art::CorgiBack, 80.0, there, HIT - OVERLAP, TIME)
                .fading(0.85)
                .moving(MotionChannel::TranslateX, move |t| side * 20.0 * bump(t))
                .moving(MotionChannel::ScaleX, move |_| -side)
                .moving(MotionChannel::Rotate, move |t| 5.0 * wag(t));
            actors.push(bumping);
            actors.extend(spray(rng, Art::PinkHeart, 7, (12.0, 20.0), 66.0, to));
        }
        // The others arrive and float away from there.
        _ => {
            actors.push(flying(0.0));
            actors.push(rise(rng, emoji, to, HIT));
        }
    }
    actors
}

fn high_five(rng: &mut Rng, from: Place, to: Place) -> Vec<Actor> {
    const TIME: f32 = 1_500.0;
    const SIZE: f32 = 58.0;
    let (left, right) = if from.0 <= to.0 {
        (from, to)
    } else {
        (to, from)
    };
    let middle = (
        f32::midpoint(left.0, right.0),
        f32::midpoint(left.1, right.1) - 6.0,
    );
    let hand = |start: Place, side: f32| {
        // Where it touches the other one.
        let end = (middle.0 - side * 0.27 * SIZE, middle.1);
        let (dx, dy) = (start.0 - end.0, start.1 - end.1);
        // Reaches back first, then strikes, then comes off a little.
        let away = |t: f32| {
            let way = (t * TIME / HIT).min(1.0);
            1.0 - (2.4 * way.powi(3) - 1.4 * way.powi(2))
        };
        let off = |t: f32| {
            let since = ((t * TIME - HIT) / 260.0).max(0.0);
            -side * 13.0 * since.min(1.0)
        };
        Actor::new(Art::Hand, SIZE, end, 0.0, TIME)
            .fading(0.75)
            .along(
                move |t| dx * away(t) + off(t),
                move |t| dy * away(t) - 26.0 * (PI * (t * TIME / HIT).min(1.0)).sin(),
            )
            .moving(MotionChannel::ScaleX, move |_| side)
            .moving(MotionChannel::Rotate, move |t| {
                side * (14.0 - 34.0 * away(t).clamp(0.0, 1.0))
            })
    };
    let mut actors = vec![
        flash(Art::Impact, 104.0, middle, HIT, 420.0),
        hand(left, 1.0),
        hand(right, -1.0),
    ];
    actors.extend(spray(rng, Art::Sparkles, 10, (14.0, 28.0), 92.0, middle));
    let mut word = flash(
        Art::Sparkles,
        26.0,
        (middle.0, middle.1 - 58.0),
        HIT,
        1_300.0,
    )
    .fading(0.75)
    .popping(0.2);
    word.look = Look::Word("击掌！");
    actors.push(word);
    actors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_ends_unseen_and_soon() {
        let throws = Emoji::ALL.map(Act::Throw);
        let rises = Emoji::ALL.map(Act::Rise);
        for act in throws.into_iter().chain(rises).chain([Act::HighFive]) {
            for (from, to) in [
                ((60.0, 90.0), (400.0, 260.0)),
                ((300.0, 90.0), (60.0, 90.0)),
            ] {
                let scene = Scene {
                    number: 7,
                    act,
                    from,
                    to,
                };
                assert!(scene.time() <= 4_000.0, "{act:?}: {} ms", scene.time());
                for actor in scene.actors() {
                    let opacity = actor.moves.iter().find(|m| m.0 == MotionChannel::Opacity);
                    let opacity = &opacity.unwrap().1;
                    assert!(opacity[0].abs() < 0.001, "{act:?} waits unseen");
                    assert!(opacity.last().unwrap().abs() < 0.001, "{act:?} ends unseen");
                    let mut values = actor.moves.iter().flat_map(|(_, values)| values);
                    assert!(values.all(|value| value.is_finite()), "{act:?}");
                }
            }
        }
    }

    #[test]
    fn what_is_thrown_arrives_when_its_sound_hits() {
        let (from, to) = ((60.0, 90.0), (400.0, 260.0));
        let flying = flight(Art::Emoji(Emoji::Tomato), from, to, 90.0, HIT);
        let end = |channel| {
            let moved = flying.moves.iter().find(|(c, _)| *c == channel).unwrap();
            *moved.1.last().unwrap()
        };
        assert!((from.0 + end(MotionChannel::TranslateX) - to.0).abs() < 0.01);
        assert!((from.1 + end(MotionChannel::TranslateY) - to.1).abs() < 0.01);
        assert!((flying.delay + flying.time - HIT).abs() < 0.01);
    }
}

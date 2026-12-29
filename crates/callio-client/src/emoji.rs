//! Emoji that people show each other for a moment, or throw at each other.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// The first number of an emoji. Those below belong to sound effects, with which they
/// share the message, because servers pass any number on.
const FIRST: u8 = 128;

/// An emoji.
///
/// Clients send its position in [`ALL`](Self::ALL), so new ones go to the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Emoji {
    /// A thumb that points up.
    ThumbsUp,
    /// A red heart.
    Heart,
    /// Laughs until tears come.
    Joy,
    /// Hearts for eyes.
    Love,
    /// Tears run down.
    Cry,
    /// The mouth stands open.
    Wow,
    /// Red with anger.
    Angry,
    /// A hand at the chin.
    Think,
    /// Fast asleep.
    Sleep,
    /// Wears sunglasses.
    Cool,
    /// Big eyes that ask for something.
    Plead,
    /// Two eyes that watch.
    Eyes,
    /// A hand that waves.
    Wave,
    /// Two hands that clap.
    Clap,
    /// A party popper.
    Party,
    /// Smells.
    Poo,
    /// Rolls on the floor laughing.
    Rofl,
    /// Laughs in a cold sweat.
    Sweat,
    /// Blows a kiss.
    Kiss,
    /// Wears a party hat.
    PartyFace,
    /// A clown.
    Clown,
    /// Laughed to death.
    Skull,
    /// The head explodes.
    MindBlown,
    /// Salutes.
    Salute,
    /// Is sick.
    Vomit,
    /// A flame.
    Fire,
    /// The full score.
    Hundred,
    /// Hands that ask.
    Pray,
    /// A heart in two halves.
    BrokenHeart,
    /// A slice to eat while others quarrel.
    Watermelon,
    /// Explodes.
    Bomb,
    /// Splashes red.
    Tomato,
    /// Breaks.
    Egg,
    /// Full of cream.
    Pie,
    /// A bucket of water.
    Splash,
    /// Slaps.
    Slipper,
    /// Hits three times.
    Hammer,
    /// Strikes from above.
    Lightning,
    /// A snowball.
    Snow,
    /// Loses its petals.
    Rose,
    /// Leaves lipstick.
    KissMark,
    /// Banknotes rain down.
    Money,
    /// Goes off many times.
    Firecracker,
    /// Charges with its horns first.
    Sheep,
    /// Pats three times and leaves its print.
    CatPaw,
    /// Slaps from both sides.
    Fish,
    /// A rubber duck that bounces on the head.
    Duck,
    /// Wraps someone up until it bursts.
    Bubble,
    /// Bumps with its bottom.
    Corgi,
}

impl Emoji {
    /// Every emoji.
    pub const ALL: [Self; 49] = [
        Self::ThumbsUp,
        Self::Heart,
        Self::Joy,
        Self::Love,
        Self::Cry,
        Self::Wow,
        Self::Angry,
        Self::Think,
        Self::Sleep,
        Self::Cool,
        Self::Plead,
        Self::Eyes,
        Self::Wave,
        Self::Clap,
        Self::Party,
        Self::Poo,
        Self::Rofl,
        Self::Sweat,
        Self::Kiss,
        Self::PartyFace,
        Self::Clown,
        Self::Skull,
        Self::MindBlown,
        Self::Salute,
        Self::Vomit,
        Self::Fire,
        Self::Hundred,
        Self::Pray,
        Self::BrokenHeart,
        Self::Watermelon,
        Self::Bomb,
        Self::Tomato,
        Self::Egg,
        Self::Pie,
        Self::Splash,
        Self::Slipper,
        Self::Hammer,
        Self::Lightning,
        Self::Snow,
        Self::Rose,
        Self::KissMark,
        Self::Money,
        Self::Firecracker,
        Self::Sheep,
        Self::CatPaw,
        Self::Fish,
        Self::Duck,
        Self::Bubble,
        Self::Corgi,
    ];

    /// How long one flies when thrown. Its sound begins with the flight.
    pub const FLIGHT: Duration = Duration::from_millis(650);

    /// Whether it does something of its own to whom it is thrown at.
    #[must_use]
    pub fn hits(self) -> bool {
        matches!(self, Self::Clap | Self::Poo) || self as u8 >= Self::Bomb as u8
    }

    pub(crate) fn number(self) -> u8 {
        FIRST + self as u8
    }

    pub(crate) fn numbered(number: u8) -> Option<Self> {
        let position = number.checked_sub(FIRST)?;
        Self::ALL.get(usize::from(position)).copied()
    }
}

/// How long an applause waits for its answer.
const ANSWER_TIME: Duration = Duration::from_secs(5);

/// Who applauded whom, and when.
#[derive(Debug, Default)]
pub(crate) struct Applause(HashMap<(u32, u32), Instant>);

impl Applause {
    /// Whether applause of `from` for `to` answers one the other way in time. Then both
    /// are used up.
    pub(crate) fn answers(&mut self, from: u32, to: u32, now: Instant) -> bool {
        self.0
            .retain(|_, at| now.duration_since(*at) <= ANSWER_TIME);
        let answers = self.0.remove(&(to, from)).is_some();
        if !answers {
            self.0.insert((from, to), now);
        }
        answers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Effect;

    #[test]
    fn numbers_name_the_same_emoji_everywhere_and_no_effect() {
        for (position, emoji) in (FIRST..).zip(Emoji::ALL) {
            assert_eq!(emoji.number(), position);
            assert_eq!(Emoji::numbered(position), Some(emoji));
            assert_eq!(Effect::numbered(position), None);
        }
        for effect in Effect::ALL {
            assert_eq!(Emoji::numbered(effect.number()), None);
        }
        assert_eq!(Emoji::numbered(u8::MAX), None);
    }

    #[test]
    fn applause_answered_within_five_seconds_is_a_high_five() {
        let mut applause = Applause::default();
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        assert!(!applause.answers(1, 2, start));
        assert!(!applause.answers(1, 2, after(100)), "not by oneself");
        assert!(!applause.answers(3, 1, after(200)), "not by another");
        assert!(applause.answers(2, 1, after(5_000)));
        assert!(!applause.answers(1, 2, after(5_100)), "used up");
        assert!(!applause.answers(2, 1, after(10_200)), "too late");
        assert!(applause.answers(1, 2, after(10_300)));
    }
}

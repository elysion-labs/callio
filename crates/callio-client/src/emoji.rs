//! Emoji that people show each other for a moment.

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
}

impl Emoji {
    /// Every emoji.
    pub const ALL: [Self; 16] = [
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
    ];

    pub(crate) fn number(self) -> u8 {
        FIRST + self as u8
    }

    pub(crate) fn numbered(number: u8) -> Option<Self> {
        let position = number.checked_sub(FIRST)?;
        Self::ALL.get(usize::from(position)).copied()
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
}

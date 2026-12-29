//! The emoji that people send, and what flies around with them. They are drawings of
//! our own, the same on every system.

use std::{cell::RefCell, collections::HashMap};

use callio_client::Emoji;
use nsh_core::{
    element::{Image, ImageSrc},
    prelude::*,
};

use super::tokens;

/// One drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Art {
    Emoji(Emoji),
    Blast,
    CorgiBack,
    CreamDrop,
    CreamSplat,
    EggSplat,
    Hand,
    Impact,
    PawPrint,
    PinkHeart,
    PooDrop,
    PooSplat,
    Scorch,
    SheepLarge,
    SheepParty,
    Shell,
    SnowSplat,
    Sparkles,
    Star,
    TomatoDrop,
    TomatoSplat,
    WaterDrop,
    WaterSplat,
    Wool,
}

macro_rules! drawing {
    ($file:literal) => {
        (
            $file,
            include_bytes!(concat!("../../assets/emoji/", $file, ".webp")),
        )
    };
}

impl Art {
    /// Its name and its file.
    fn file(self) -> (&'static str, &'static [u8]) {
        match self {
            Self::Emoji(emoji) => file(emoji),
            Self::Blast => drawing!("blast"),
            Self::CorgiBack => drawing!("corgi-back"),
            Self::CreamDrop => drawing!("cream-drop"),
            Self::CreamSplat => drawing!("cream-splat"),
            Self::EggSplat => drawing!("egg-splat"),
            Self::Hand => drawing!("hand"),
            Self::Impact => drawing!("impact"),
            Self::PawPrint => drawing!("paw-print"),
            Self::PinkHeart => drawing!("pink-heart"),
            Self::PooDrop => drawing!("poo-drop"),
            Self::PooSplat => drawing!("poo-splat"),
            Self::Scorch => drawing!("scorch"),
            Self::SheepLarge => drawing!("sheep-large"),
            Self::SheepParty => drawing!("sheep-party"),
            Self::Shell => drawing!("shell"),
            Self::SnowSplat => drawing!("snow-splat"),
            Self::Sparkles => drawing!("sparkles"),
            Self::Star => drawing!("star"),
            Self::TomatoDrop => drawing!("tomato-drop"),
            Self::TomatoSplat => drawing!("tomato-splat"),
            Self::WaterDrop => drawing!("water-drop"),
            Self::WaterSplat => drawing!("water-splat"),
            Self::Wool => drawing!("wool"),
        }
    }

    fn source(self) -> ImageSrc {
        thread_local! {
            static SOURCES: RefCell<HashMap<&'static str, ImageSrc>> = RefCell::default();
        }
        let (name, bytes) = self.file();
        SOURCES.with_borrow_mut(|sources| {
            let source = sources.entry(name).or_insert_with(|| {
                #[expect(clippy::expect_used, reason = "a test decodes every one")]
                let pixels = image::load_from_memory(bytes).expect("it is a picture");
                let pixels = pixels.into_rgba8();
                ImageSrc::rgba(pixels.width(), pixels.height(), pixels.into_raw())
            });
            source.clone()
        })
    }
}

fn file(emoji: Emoji) -> (&'static str, &'static [u8]) {
    match emoji {
        Emoji::ThumbsUp => drawing!("thumbs-up"),
        Emoji::Heart => drawing!("heart"),
        Emoji::Joy => drawing!("joy"),
        Emoji::Love => drawing!("love"),
        Emoji::Cry => drawing!("cry"),
        Emoji::Wow => drawing!("wow"),
        Emoji::Angry => drawing!("angry"),
        Emoji::Think => drawing!("think"),
        Emoji::Sleep => drawing!("sleep"),
        Emoji::Cool => drawing!("cool"),
        Emoji::Plead => drawing!("plead"),
        Emoji::Eyes => drawing!("eyes"),
        Emoji::Wave => drawing!("wave"),
        Emoji::Clap => drawing!("clap"),
        Emoji::Party => drawing!("party"),
        Emoji::Poo => drawing!("poo"),
        Emoji::Rofl => drawing!("rofl"),
        Emoji::Sweat => drawing!("sweat"),
        Emoji::Kiss => drawing!("kiss"),
        Emoji::PartyFace => drawing!("party-face"),
        Emoji::Clown => drawing!("clown"),
        Emoji::Skull => drawing!("skull"),
        Emoji::MindBlown => drawing!("mind-blown"),
        Emoji::Salute => drawing!("salute"),
        Emoji::Vomit => drawing!("vomit"),
        Emoji::Fire => drawing!("fire"),
        Emoji::Hundred => drawing!("hundred"),
        Emoji::Pray => drawing!("pray"),
        Emoji::BrokenHeart => drawing!("broken-heart"),
        Emoji::Watermelon => drawing!("watermelon"),
        Emoji::Bomb => drawing!("bomb"),
        Emoji::Tomato => drawing!("tomato"),
        Emoji::Egg => drawing!("egg"),
        Emoji::Pie => drawing!("pie"),
        Emoji::Splash => drawing!("splash"),
        Emoji::Slipper => drawing!("slipper"),
        Emoji::Hammer => drawing!("hammer"),
        Emoji::Lightning => drawing!("lightning"),
        Emoji::Rose => drawing!("rose"),
        Emoji::KissMark => drawing!("kiss-mark"),
        Emoji::Money => drawing!("money"),
        Emoji::Firecracker => drawing!("firecracker"),
        Emoji::Snow => drawing!("snowball"),
        Emoji::Sheep => drawing!("sheep"),
        Emoji::CatPaw => drawing!("cat-paw"),
        Emoji::Fish => drawing!("fish"),
        Emoji::Duck => drawing!("duck"),
        Emoji::Bubble => drawing!("bubble"),
        Emoji::Corgi => drawing!("corgi"),
    }
}

/// A drawing, for something that a text or a control's name says.
pub(crate) fn art(art: Art, size: f32) -> Image {
    nsh_core::prelude::image(art.source())
        .size(px(size))
        .flex_shrink_0()
        .fade_duration(0.0)
        .accessibility_elements_hidden(true)
}

pub(crate) fn emoji(emoji: Emoji, size: f32) -> Image {
    art(Art::Emoji(emoji), size)
}

/// A word that is called out over the page.
pub(crate) fn cheer(word: &'static str, size: f32) -> Text {
    text(word)
        .text_size(px(size))
        .font_weight(FontWeight::BOLD)
        .text_color(tokens::warning)
        .number_of_lines(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_emoji_is_a_transparent_picture_of_its_own() {
        let mut names = Vec::new();
        for emoji in Emoji::ALL {
            let (name, bytes) = file(emoji);
            let picture = image::load_from_memory(bytes).unwrap().into_rgba8();
            assert_eq!(picture.get_pixel(0, 0).0[3], 0, "{name}");
            names.push(name);
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Emoji::ALL.len());
    }

    #[test]
    fn every_effect_is_a_picture() {
        for art in [
            Art::Blast,
            Art::CorgiBack,
            Art::CreamDrop,
            Art::CreamSplat,
            Art::EggSplat,
            Art::Hand,
            Art::Impact,
            Art::PawPrint,
            Art::PinkHeart,
            Art::PooDrop,
            Art::PooSplat,
            Art::Scorch,
            Art::SheepLarge,
            Art::SheepParty,
            Art::Shell,
            Art::SnowSplat,
            Art::Sparkles,
            Art::Star,
            Art::TomatoDrop,
            Art::TomatoSplat,
            Art::WaterDrop,
            Art::WaterSplat,
            Art::Wool,
        ] {
            let (name, bytes) = art.file();
            assert!(image::load_from_memory(bytes).is_ok(), "{name}");
        }
    }
}

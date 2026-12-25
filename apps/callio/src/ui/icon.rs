//! Colored Kubai icons for things and states, plain Lucide glyphs for the parts of
//! controls, and the emoji that people send.

use callio_client::Emoji;
use nsh_core::{
    element::{Image, ImageSrc},
    prelude::*,
};

use super::motion;

macro_rules! icons {
    ($($name:ident = $file:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Icon {
            $($name,)*
        }

        impl Icon {
            fn markup(self) -> &'static str {
                match self {
                    $(Self::$name => include_str!(concat!(
                        "../../assets/icons/kubai/",
                        $file,
                        ".svg"
                    )),)*
                }
            }
        }
    };
}

icons! {
    Admin = "admin",
    AirHorn = "effect-air-horn",
    Alert = "alert",
    Applause = "effect-applause",
    AutomaticGain = "automatic-gain",
    Background = "background",
    Coins = "effect-coins",
    Copy = "copy",
    Correct = "effect-correct",
    Create = "create",
    Crickets = "effect-crickets",
    Delete = "delete",
    DrumRoll = "effect-drum-roll",
    Duck = "effect-duck",
    Echo = "echo",
    Effects = "effects",
    Emoji = "emoji",
    Exclusive = "exclusive",
    Fanfare = "effect-fanfare",
    Fart = "effect-fart",
    Fingerprint = "fingerprint",
    Gong = "effect-gong",
    Haptics = "haptics",
    Hear = "hear",
    HearOff = "hear-off",
    Hello = "hello",
    Invite = "invite",
    Key = "key",
    Kick = "kick",
    Laser = "effect-laser",
    Leave = "leave",
    Limiter = "limiter",
    Lock = "lock",
    Members = "members",
    Mic = "mic",
    MicOff = "mic-off",
    Name = "name",
    Noise = "noise",
    Owner = "owner",
    Password = "password",
    Picture = "picture",
    Project = "project",
    Quality = "quality",
    RemoveAccount = "remove-account",
    Rimshot = "effect-rimshot",
    Room = "room",
    RoomSettings = "room-settings",
    SadTrombone = "effect-sad-trombone",
    Server = "server",
    Settings = "settings",
    SignOut = "sign-out",
    Signal = "signal",
    SignalOff = "signal-off",
    SignalSlow = "signal-slow",
    Sounds = "sounds",
    Speaker = "speaker",
    Speaking = "speaking",
    Spring = "effect-spring",
    Suspense = "effect-suspense",
    Version = "version",
    VolumeOff = "volume-off",
    Warning = "warning",
    Wrong = "effect-wrong",
}

/// An icon for something that a text beside it or the control's name says. The
/// drawing fills three quarters of `size`. The rest is room for its shadow.
pub(crate) fn icon(icon: Icon, size: f32) -> Image {
    drawing(icon.markup(), size)
}

/// An emoji, the same on every system.
pub(crate) fn emoji(emoji: Emoji, size: f32) -> Image {
    macro_rules! markup {
        ($file:literal) => {
            include_str!(concat!("../../assets/icons/fluent-emoji/", $file, ".svg"))
        };
    }
    let markup = match emoji {
        Emoji::ThumbsUp => markup!("thumbs-up"),
        Emoji::Heart => markup!("heart"),
        Emoji::Joy => markup!("joy"),
        Emoji::Love => markup!("love"),
        Emoji::Cry => markup!("cry"),
        Emoji::Wow => markup!("wow"),
        Emoji::Angry => markup!("angry"),
        Emoji::Think => markup!("think"),
        Emoji::Sleep => markup!("sleep"),
        Emoji::Cool => markup!("cool"),
        Emoji::Plead => markup!("plead"),
        Emoji::Eyes => markup!("eyes"),
        Emoji::Wave => markup!("wave"),
        Emoji::Clap => markup!("clap"),
        Emoji::Party => markup!("party"),
        Emoji::Poo => markup!("poo"),
    };
    drawing(markup, size)
}

fn drawing(markup: &'static str, size: f32) -> Image {
    // `svg()` would leave out the filters and masks that these drawings are made of.
    image(ImageSrc::svg_markup(markup))
        .size(px(size))
        .flex_shrink_0()
        .accessibility_elements_hidden(true)
}

/// An icon that changes with the state.
pub(crate) fn icon_of(shape: impl Fn() -> Icon + 'static, size: f32) -> impl IntoElement {
    let shape = computed(shape);
    dynamic(move || icon(shape.get(), size))
}

/// The arrow back to the last page.
pub(crate) fn back() -> impl IntoElement {
    glyph(include_str!("../../assets/icons/lucide/arrow-left.svg"))
}

/// The cross of a dialog.
pub(crate) fn close() -> impl IntoElement {
    glyph(include_str!("../../assets/icons/lucide/x.svg"))
}

/// The arrow of a control that opens a list, in the color of the text around it.
pub(super) fn chevron_down() -> impl IntoElement {
    glyph(include_str!("../../assets/icons/lucide/chevron-down.svg"))
}

/// The arrow at the end of a line that opens something.
pub(super) fn chevron_right() -> impl IntoElement {
    glyph(include_str!("../../assets/icons/lucide/chevron-right.svg"))
}

fn glyph(markup: &str) -> Svg {
    svg(ImageSrc::svg_markup(markup))
        .size(px(18.0))
        .flex_shrink_0()
        .accessibility_elements_hidden(true)
}

/// The icon and the name of a control below them, which must carry the name itself.
pub(crate) fn label(shape: Icon, name: &'static str) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .accessibility_elements_hidden(true)
        .child(icon(shape, 24.0))
        .child(text(name).text_sm().font_weight(FontWeight::MEDIUM))
}

/// Shows that something goes on.
pub(crate) fn spinner() -> impl IntoElement {
    glyph(include_str!("../../assets/icons/lucide/loader-circle.svg")).map(|icon| {
        if reduce_motion() {
            icon
        } else {
            icon.animate_spin()
        }
    })
}

/// One of two icons, which trade places when `second` changes.
pub(crate) fn swap(
    first: Icon,
    second: Icon,
    size: f32,
    showing_second: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let layer = move |shape: Icon, shown_when: bool| {
        motion::smooth(view().absolute().inset_0(), motion::BASE)
            .style_when(
                move || showing_second() != shown_when,
                |s| s.opacity(0.0).scale(0.5),
            )
            .child(icon(shape, size))
    };
    view()
        .size(px(size))
        .child(layer(first, false))
        .child(layer(second, true))
}

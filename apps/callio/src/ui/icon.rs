//! Kubai icons, in their own colors.

use nsh_core::{
    element::{Image, ImageSrc},
    prelude::*,
};

use super::motion;

/// The drawing fills three quarters of this. The rest is room for its shadow.
const SIZE: Points = px(24.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icon {
    Alert,
    ChevronDown,
    Fingerprint,
    Leave,
    Loading,
    Mic,
    MicOff,
    Name,
    Room,
    Server,
    Speaker,
    Speaking,
    Warning,
}

impl Icon {
    fn source(self) -> ImageSrc {
        ImageSrc::svg_markup(match self {
            Self::Alert => include_str!("../../assets/icons/alert.svg"),
            Self::ChevronDown => include_str!("../../assets/icons/chevron-down.svg"),
            Self::Fingerprint => include_str!("../../assets/icons/fingerprint.svg"),
            Self::Leave => include_str!("../../assets/icons/leave.svg"),
            Self::Loading => include_str!("../../assets/icons/loading.svg"),
            Self::Mic => include_str!("../../assets/icons/mic.svg"),
            Self::MicOff => include_str!("../../assets/icons/mic-off.svg"),
            Self::Name => include_str!("../../assets/icons/name.svg"),
            Self::Room => include_str!("../../assets/icons/room.svg"),
            Self::Server => include_str!("../../assets/icons/server.svg"),
            Self::Speaker => include_str!("../../assets/icons/speaker.svg"),
            Self::Speaking => include_str!("../../assets/icons/speaking.svg"),
            Self::Warning => include_str!("../../assets/icons/warning.svg"),
        })
    }
}

/// An icon for something that a text beside it says.
pub(crate) fn icon(icon: Icon) -> Image {
    // `svg()` would leave out the filters and masks that these icons are made of.
    image(icon.source())
        .size(SIZE)
        .flex_shrink_0()
        .accessibility_elements_hidden(true)
}

/// The icon and the name of a control below them, which must carry the name itself.
pub(crate) fn label(shape: Icon, name: &'static str) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .accessibility_elements_hidden(true)
        .child(icon(shape))
        .child(text(name).text_sm().font_weight(FontWeight::MEDIUM))
}

/// Shows that something goes on.
pub(crate) fn spinner() -> impl IntoElement {
    icon(Icon::Loading).map(|icon| {
        if reduce_motion() {
            icon
        } else {
            icon.animate_spin()
        }
    })
}

/// One of two icons, which trade places when `second` changes.
pub(crate) fn swap(first: Icon, second: Icon, showing_second: Memo<bool>) -> impl IntoElement {
    let layer = move |shape: Icon, shown_when: bool| {
        view()
            .absolute()
            .inset_0()
            .when(!reduce_motion(), |v| {
                v.transition().duration(motion::BASE).ease_in_out()
            })
            .style_when(
                move || showing_second.get() != shown_when,
                |s| s.opacity(0.0).scale(0.5),
            )
            .child(icon(shape))
    };
    view()
        .size(SIZE)
        .child(layer(first, false))
        .child(layer(second, true))
}

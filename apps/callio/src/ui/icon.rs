//! Colored Kubai icons for things and states, and plain Lucide glyphs for the parts
//! of controls.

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
    Fingerprint,
    Leave,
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
            Self::Alert => include_str!("../../assets/icons/kubai/alert.svg"),
            Self::Fingerprint => include_str!("../../assets/icons/kubai/fingerprint.svg"),
            Self::Leave => include_str!("../../assets/icons/kubai/leave.svg"),
            Self::Mic => include_str!("../../assets/icons/kubai/mic.svg"),
            Self::MicOff => include_str!("../../assets/icons/kubai/mic-off.svg"),
            Self::Name => include_str!("../../assets/icons/kubai/name.svg"),
            Self::Room => include_str!("../../assets/icons/kubai/room.svg"),
            Self::Server => include_str!("../../assets/icons/kubai/server.svg"),
            Self::Speaker => include_str!("../../assets/icons/kubai/speaker.svg"),
            Self::Speaking => include_str!("../../assets/icons/kubai/speaking.svg"),
            Self::Warning => include_str!("../../assets/icons/kubai/warning.svg"),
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

/// The arrow of a control that opens a list, in the color of the text around it.
pub(crate) fn chevron_down() -> impl IntoElement {
    glyph(include_str!("../../assets/icons/lucide/chevron-down.svg"))
}

fn glyph(markup: &str) -> Svg {
    svg(ImageSrc::svg_markup(markup))
        .size(px(18.0))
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
    glyph(include_str!("../../assets/icons/lucide/loader-circle.svg")).map(|icon| {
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

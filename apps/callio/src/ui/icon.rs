//! Lucide icons in the color of the text around them.

use nsh_core::{element::ImageSrc, prelude::*};

use super::motion;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icon {
    Alert,
    ChevronDown,
    Leave,
    Loading,
    Mic,
    MicOff,
    Speaking,
}

impl Icon {
    fn source(self) -> ImageSrc {
        ImageSrc::svg_markup(match self {
            Self::Alert => include_str!("../../assets/icons/circle-alert.svg"),
            Self::ChevronDown => include_str!("../../assets/icons/chevron-down.svg"),
            Self::Leave => include_str!("../../assets/icons/phone-off.svg"),
            Self::Loading => include_str!("../../assets/icons/loader-circle.svg"),
            Self::Mic => include_str!("../../assets/icons/mic.svg"),
            Self::MicOff => include_str!("../../assets/icons/mic-off.svg"),
            Self::Speaking => include_str!("../../assets/icons/volume-2.svg"),
        })
    }
}

/// An icon for something that a text beside it says.
pub(crate) fn icon(icon: Icon) -> Svg {
    svg(icon.source())
        .size(px(18.0))
        .flex_shrink_0()
        .accessibility_elements_hidden(true)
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
        .size(px(18.0))
        .child(layer(first, false))
        .child(layer(second, true))
}

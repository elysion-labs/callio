//! Callio's styled controls. Pages use only these.

mod art;
mod avatar;
mod button;
mod drawer;
mod festive;
mod field;
mod haptics;
mod icon;
mod marquee;
mod menu;
mod meter;
mod modal;
pub(crate) mod motion;
mod notice;
mod preview;
mod segments;
mod select;
mod slider;
mod spectrum;
mod switch;
mod tile;
mod tip;
mod title_bar;
mod toast;
mod tokens;
mod tray;

pub(crate) use art::{Art, art, cheer, emoji};
pub(crate) use avatar::{avatar, avatar_button, avatars, more_people, picture_badge, ring};
pub(crate) use button::{
    Edge, Variant, bare_button, button, content_button, icon_button, list_action, list_action_of,
    pad, person_action, person_line, quiet_button,
};
pub(crate) use festive::{
    Unrolls, brushed, celebration, fireworks, golden, golden_line, night, paper,
};
pub(crate) use field::{copyable, error, field};
pub(crate) use haptics::{Feel, enable_haptics, feel, felt};
pub(crate) use icon::{Icon, back, close, icon, icon_of, label, opens, spinner, swap};
pub(crate) use marquee::marquee;
pub(crate) use menu::{Choice, menu_key};
pub(crate) use meter::{meter, progress};
pub(crate) use modal::{modal, modal_scroll, modal_title};
pub(crate) use notice::{Tone, notice};
pub(crate) use preview::{bar, preview};
pub(crate) use segments::segments;
pub(crate) use select::{device_select, select_field};
pub(crate) use slider::slider;
pub(crate) use spectrum::spectrum;
pub(crate) use switch::switch;
pub(crate) use tile::{aimed, plain_tile, tile};
pub(crate) use title_bar::{WINDOW_BUTTONS, beside_window_buttons, drag_strip};
pub(crate) use toast::toast;
pub(crate) use tokens::{Corners, body, heading, hint, muted, success, tag, warning};
pub(crate) use tray::{tray, tray_emoji, tray_emoji_still, tray_option};

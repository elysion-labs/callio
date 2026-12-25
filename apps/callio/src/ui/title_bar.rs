use nsh_core::{element::desktop, prelude::*};

/// How tall the system's window buttons are, which lie over the page.
pub(crate) const WINDOW_BUTTONS: f32 = 40.0;

/// The empty upper edge of a page without a header, to move the window by.
pub(crate) fn drag_strip() -> View {
    view()
        .absolute()
        .top_0()
        .left_0()
        .right(move || desktop::title_bar().right)
        .h(px(WINDOW_BUTTONS))
        .window_drag(true)
}

/// Keeps the ends of a page's header clear of the window buttons.
pub(crate) fn beside_window_buttons(header: View) -> View {
    header
        .h(px(WINDOW_BUTTONS))
        .pl(move || px(16.0) + desktop::title_bar().left)
        .pr(move || px(16.0) + desktop::title_bar().right)
        .window_drag(true)
}

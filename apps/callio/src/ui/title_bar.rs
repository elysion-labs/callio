use nsh_base::theme;
use nsh_core::{element::desktop, prelude::*};

/// The window's own title bar on the desktops. Phones have none.
pub(crate) fn title_bar() -> impl IntoElement {
    when(is_desktop(), || {
        view()
            .h(move || desktop::title_bar().top)
            .pl(move || desktop::title_bar().left)
            .pr(move || desktop::title_bar().right)
            .justify_center()
            .window_drag(true)
            .child(
                text("Callio")
                    .px_4()
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
    })
}

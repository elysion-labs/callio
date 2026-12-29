//! Callio's user interface.

mod journal;
mod mini;
mod new_year;
mod pages;
mod picture;
mod platform;
mod preferences;
mod session;
mod setup;
mod tray;
mod ui;
mod updates;

use std::sync::Arc;

use callio_client::AudioBackend;
use nsh_base::theme;
use nsh_core::{
    desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::{current_window, window as app_window},
    geometry::size,
    prelude::*,
};

use crate::session::Session;

/// The app's components.
#[native_module("callio/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// The application's root component.
#[component]
pub fn App() -> impl IntoElement {
    if let Some(data) = nsh_core::data_dir() {
        journal::start(&data);
    }
    app_with(platform::audio_backend())
}

/// For tests: lets the clock of the app reach the new year this soon.
#[doc(hidden)]
pub fn pretend_new_year_in(ahead: std::time::Duration) {
    new_year::pretend(ahead);
}

/// The whole app on the given audio devices.
pub fn app_with(audio: Arc<dyn AudioBackend>) -> impl IntoElement {
    // Also a build without `nsh.json`, such as `cargo run`, gets Callio's look.
    match nsh_base::tokens_of(Some(include_str!("../theme.json"))) {
        Ok(tokens) => set_tokens(tokens),
        Err(error) => tracing::error!("the theme does not load: {error}"),
    }
    set_color_scheme(Appearance::Dark);
    let session = Session::new(audio);
    on_key("mod+shift+m", move |_| session.toggle_muted());

    let mut title_bar = TitleBarOptions::default();
    title_bar.style = TitleBarStyle::Hidden;
    title_bar.height = Some(px(ui::WINDOW_BUTTONS));
    let attributes = move || {
        let mut attributes = WindowAttributes::default();
        attributes.min_size = Some(Some(size(px(340.0), px(480.0))));
        attributes.title_bar = Some(title_bar);
        attributes.close_on_press = Some(!session.preferences(|p| p.tray));
        attributes
    };

    let main = app_window()
        .id("main")
        .title("Callio")
        .default_size(size(px(760.0), px(640.0)))
        .attributes(attributes)
        .content(move || {
            let window = current_window();
            tray::follow(session, &window);
            window.clone().on_close_press(move |_| {
                if session.preferences.with_untracked(|p| p.tray) {
                    session.window_hidden.set(true);
                    window.hide();
                }
            });
            view()
                .flex_1()
                .bg(move || theme().background)
                .text_color(move || theme().foreground)
                .child(pages::shell(session))
        });
    if !is_desktop() {
        // There a second window would show in the place of the first.
        return main.into_element();
    }
    view()
        .child(main)
        .child(mini::window(session))
        .into_element()
}

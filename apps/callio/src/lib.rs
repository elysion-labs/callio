//! Callio's user interface.

mod pages;
mod platform;
mod session;
mod ui;

use std::sync::Arc;

use callio_client::AudioBackend;
use nsh_base::theme;
use nsh_core::{
    desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::window as app_window,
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
    app_with(platform::audio_backend())
}

/// The whole app on the given audio devices.
pub fn app_with(audio: Arc<dyn AudioBackend>) -> impl IntoElement {
    // Also a build without `nsh.json`, such as `cargo run`, gets Callio's look.
    match nsh_base::tokens_of(Some(include_str!("../theme.json"))) {
        Ok(tokens) => set_tokens(tokens),
        Err(error) => log::error!("the theme does not load: {error}"),
    }
    set_color_scheme(Appearance::Dark);
    let session = Session::new(audio);
    on_key("mod+shift+m", move |_| session.toggle_muted());

    let mut title_bar = TitleBarOptions::default();
    title_bar.style = TitleBarStyle::Hidden;
    title_bar.height = Some(px(40.0));
    let mut attributes = WindowAttributes::default();
    attributes.min_size = Some(Some(size(px(340.0), px(480.0))));
    attributes.title_bar = Some(title_bar);

    app_window()
        .id("main")
        .title("Callio")
        .default_size(size(px(420.0), px(660.0)))
        .attributes(attributes)
        .content(move || {
            view()
                .flex_1()
                .bg(move || theme().background)
                .text_color(move || theme().foreground)
                .child(ui::title_bar())
                .child(
                    when(move || session.in_call(), move || pages::call(session))
                        .otherwise(move || pages::connect(session)),
                )
        })
}

//! What a celebration is made of.

use callio_client::party::{SHELLS, Shell};
use nsh_base::theme;
use nsh_core::{
    Color, TextShadow,
    prelude::*,
    shader::{Shader, UniformValue},
};

use super::tokens::{self, Corners};

/// Handwriting, where the system has it.
const BRUSH: &str = "KaiTi, STKaiti, Kaiti SC, serif";
/// The rod that a paper is rolled on.
const ROD: f32 = 9.0;

/// Rockets that burst when [`SHELLS`] says, from when it appears.
pub(crate) fn fireworks() -> Option<impl IntoElement> {
    let program = match Shader::compile(include_str!("fireworks.wgsl")) {
        Ok(program) => program,
        Err(error) => {
            tracing::info!("no fireworks: {error}");
            return None;
        }
    };
    let shells =
        SHELLS.map(|Shell { at, burst, size }| UniformValue::from([at.0, at.1, burst, size]));
    let theme = theme();
    let colors = [
        tokens::named("couplet-ink"),
        theme.destructive,
        theme.ring,
        tokens::success(),
        theme.primary,
    ];
    let colors = colors.map(|c| UniformValue::from(Color::from(color(c))));
    let sky = shader()
        .source(program)
        .uniform("shells", UniformValue::List(shells.to_vec()))
        .uniform("colors", UniformValue::List(colors.to_vec()))
        .render_scale(0.75)
        .on_error(|event: &ShaderErrorEvent| {
            tracing::warn!("no fireworks: {}", event.message);
        })
        .absolute()
        .inset_0();
    Some(sky)
}

/// The dark sky behind a celebration.
pub(crate) fn night() -> View {
    view().absolute().inset_0().bg(|| tokens::named("night"))
}

/// Golden words in the open.
pub(crate) fn golden(words: &'static str, size: f32) -> Text {
    text(words)
        .text_size(px(size))
        .font_weight(FontWeight::BOLD)
        .text_color(|| tokens::named("couplet-ink"))
        .number_of_lines(1)
}

/// A character in the hand of the papers, which glows.
pub(crate) fn brushed(word: &'static str, size: f32) -> Text {
    golden(word, size)
        .font_family(BRUSH)
        .text_shadow([TextShadow {
            offset_x: px(0.0),
            offset_y: px(0.0),
            radius: px(0.4 * size),
            color: Color::from(color(tokens::named("couplet-ink").opacity(0.55))),
        }])
}

/// A fine line beside golden words.
pub(crate) fn golden_line(length: f32) -> View {
    view()
        .w(px(length))
        .h(px(1.0))
        .bg(|| tokens::named("couplet-ink").opacity(0.6))
}

/// Which way a paper unrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unrolls {
    Down,
    Right,
}

/// Red paper with golden words whose characters are `size` large, and its measures.
pub(crate) struct Paper {
    pub(crate) sheet: View,
    pub(crate) rod: View,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

pub(crate) fn paper(words: &'static str, size: f32, unrolls: Unrolls) -> Paper {
    let step = 1.24 * size;
    #[expect(clippy::cast_precision_loss, reason = "a few words")]
    let long = step * words.chars().count() as f32 + size;
    let wide = 1.75 * size;
    let down = unrolls == Unrolls::Down;
    let (width, height) = if down { (wide, long) } else { (long, wide) };
    let characters = words.chars().map(|character| {
        view().size(px(step)).items_center().justify_center().child(
            text(character.to_string())
                .font_family(BRUSH)
                .text_size(px(size))
                .font_weight(FontWeight::BOLD)
                .text_color(|| tokens::named("couplet-ink")),
        )
    });
    let line = view()
        .absolute()
        .inset(px(0.12 * size))
        .border_1()
        .border_color(|| tokens::named("couplet-ink").opacity(0.55))
        .corners(px(2.0));
    let sheet = view()
        .w(px(width))
        .h(px(height))
        .items_center()
        .justify_center()
        .when(!down, |v| v.flex_row())
        .bg(|| tokens::named("couplet"))
        .child(line)
        .children(characters);
    let rod = view()
        .absolute()
        .bg(|| tokens::named("couplet-rod"))
        .shadow(tokens::raised_knob())
        .rounded_full();
    let over = px(-4.0);
    let rod = if down {
        rod.left(over).right(over).top(px(-ROD / 2.0)).h(px(ROD))
    } else {
        rod.top(over).bottom(over).left(px(-ROD / 2.0)).w(px(ROD))
    };
    Paper {
        sheet,
        rod,
        width,
        height,
    }
}

/// Covers everything, also other dialogs, until it is skipped.
pub(crate) fn celebration<E: IntoElement>(
    label: &'static str,
    on_skip: impl Fn() + Copy + 'static,
    content: E,
) -> impl IntoElement {
    let skip = super::button(super::Variant::Secondary, "跳过", on_skip)
        .absolute()
        .right_4();
    let skip = if is_desktop() {
        skip.top(px(super::WINDOW_BUTTONS + 8.0))
    } else {
        skip.top(move || safe_area().top + px(12.0))
    };
    nsh_base::dialog()
        .animation(ModalAnimation::None)
        .label(label)
        .on_cancel(on_skip)
        .close_on_escape(false)
        // Whoever is typing at midnight must not skip it with the space key.
        .auto_focus(false)
        .flex_1()
        .child(content)
        .child(super::drag_strip())
        .child(skip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fireworks_compile() {
        if let Err(error) = Shader::compile(include_str!("fireworks.wgsl")) {
            panic!("{error}");
        }
    }
}

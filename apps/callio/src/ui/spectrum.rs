use callio_client::{BANDS, Bands};
use nsh_core::{Color, prelude::*};

use super::tokens;

const HEIGHT: f32 = 14.0;
const BAR: f32 = 2.0;
/// From one bar to the next.
const STEP: f32 = 4.0;

/// How loud the tones of music are, the lowest at the left. It is as wide as its place
/// allows.
pub(crate) fn spectrum(bands: impl Fn() -> Bands + 'static) -> impl IntoElement {
    let width = signal(0.0_f32);
    view()
        .flex_1()
        .min_w(px(0.0))
        .h(px(HEIGHT))
        .on_layout(move |frame: &Bounds<Points>| width.set(frame.size.width.0))
        .child(
            canvas(move || draw(width.get(), &bands()))
                .absolute()
                .inset_0(),
        )
}

fn draw(width: f32, bands: &Bands) -> Painter {
    let color = Color::from(color(tokens::success()));
    let mut painter = Painter::new().fill_style(color);
    for (x, level) in bars(width, bands) {
        let height = (level * HEIGHT).max(BAR);
        let place = bounds(
            point(px(x), px((HEIGHT - height) / 2.0)),
            size(px(BAR), px(height)),
        );
        painter = painter
            .global_alpha(0.35 + 0.65 * level)
            .begin_path()
            .round_rect(place, px(BAR / 2.0))
            .fill();
    }
    painter
}

/// Where each bar is and how loud it shows, however many fit.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a window has few hundred bars"
)]
fn bars(width: f32, bands: &Bands) -> impl Iterator<Item = (f32, f32)> {
    let count = ((width - BAR) / STEP + 1.0).max(0.0) as usize;
    let last = count.saturating_sub(1).max(1) as f32;
    (0..count).map(move |bar| {
        let at = bar as f32 / last * (BANDS - 1) as f32;
        let (low, share) = (at as usize, at.fract());
        let high = (low + 1).min(BANDS - 1);
        let level = bands[low] + (bands[high] - bands[low]) * share;
        (bar as f32 * STEP, level.clamp(0.0, 1.0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_fill_the_width_with_all_tones() {
        let mut bands = [0.0; BANDS];
        bands[0] = 1.0;
        bands[BANDS - 1] = 0.5;
        for width in [60.0, 158.0, 230.0] {
            let bars: Vec<_> = bars(width, &bands).collect();
            let (end, highest) = bars[bars.len() - 1];
            assert_eq!((bars[0], highest), ((0.0, 1.0), 0.5), "{width}");
            assert!((width - STEP..=width).contains(&(end + BAR)), "{width}");
        }
        assert_eq!(bars(0.0, &bands).count(), 0);
    }
}

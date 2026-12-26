//! Text that passes by when it has no room, instead of being cut.

use nsh_core::prelude::*;

use super::motion;

/// Between the end of the text and its next beginning.
const GAP: f32 = 32.0;
/// Where it fades at both ends.
const FADE: f32 = 8.0;
/// Two lines hold less than twice one, as words stay whole.
const FILL: f32 = 0.8;

/// Text that `style` draws on at most `lines` lines. When that is not enough it passes
/// by on one line, without end. Without motion it is cut.
pub(crate) fn marquee(
    content: Memo<SharedString>,
    lines: u8,
    style: impl Fn(Text) -> Text + Clone + 'static,
) -> View {
    let room = signal(0.0_f32);
    let needed = signal(0.0_f32);
    let way = computed(move || way(room.get(), needed.get(), lines));
    let copy = {
        let style = style.clone();
        move || {
            style(text(move || content.get()))
                .whitespace_nowrap()
                .flex_shrink(0.0)
        }
    };
    // It takes the place, and is seen while it fits.
    let still = style(text(move || content.get()))
        .w_full()
        .number_of_lines(move || {
            if way.get().is_some() {
                1
            } else {
                u32::from(lines)
            }
        })
        .style_when(move || way.get().is_some(), |s| s.opacity(0.0));
    let place = view()
        .min_w(px(0.0))
        .on_layout(move |frame: &Bounds<Points>| room.set(frame.size.width.0))
        .child(still);
    if reduce_motion() {
        return place;
    }
    // Nothing limits its width, which tells how much the text needs.
    let measured =
        view()
            .absolute()
            .w(px(0.0))
            .h(px(0.0))
            .overflow_hidden()
            .opacity(0.0)
            .accessibility_elements_hidden(true)
            .child(view().absolute().w(px(10_000.0)).flex_row().child(
                copy().on_layout(move |frame: &Bounds<Points>| needed.set(frame.size.width.0)),
            ));
    let moving = dynamic(move || {
        way.get().map(|way| {
            let track = view()
                .absolute()
                .left(px(FADE))
                .top(px(0.0))
                .w(px(10_000.0))
                .flex_row()
                .gap(px(GAP))
                .child(copy())
                .child(copy());
            view()
                .absolute()
                .inset_0()
                .left(px(-FADE))
                .overflow_hidden()
                .pointer_events(PointerEvents::None)
                .accessibility_elements_hidden(true)
                .mask_linear(deg(90.0), move || {
                    let edge = FADE / (room.get() + FADE).max(1.0);
                    vec![
                        ColorStop::from((transparent_black(), percentage(0.0))),
                        ColorStop::from((black(), percentage(edge))),
                        ColorStop::from((black(), percentage(1.0 - edge))),
                        ColorStop::from((transparent_black(), percentage(1.0))),
                    ]
                })
                .child(motion::pass(track, way))
        })
    });
    place.child(measured).child(moving)
}

/// How far the text goes until its next copy is where it began, if it needs to.
fn way(room: f32, needed: f32, lines: u8) -> Option<f32> {
    let holds = if lines > 1 {
        room * f32::from(lines) * FILL
    } else {
        // Widths are rounded.
        room + 1.0
    };
    (room > 0.0 && needed > holds).then_some(needed + GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_text_without_room_moves() {
        assert_eq!(way(100.0, 100.4, 1), None);
        assert_eq!(way(100.0, 140.0, 1), Some(140.0 + GAP));
        assert_eq!(way(100.0, 140.0, 2), None);
        assert_eq!(way(100.0, 190.0, 2), Some(190.0 + GAP));
        assert_eq!(way(0.0, 190.0, 1), None, "not laid out yet");
    }
}

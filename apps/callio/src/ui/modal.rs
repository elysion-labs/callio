use std::time::{Duration, Instant};

use nsh_base::{dialog, theme};
use nsh_core::prelude::*;

use super::tokens::Corners;

use super::{
    Edge, bare_button, close, drawer::drawer, marquee, motion, title_bar::drag_strip, tokens,
};

/// A dialog that just changed its height may have moved away from the pointer. A press
/// beside it was then meant for it.
const SETTLING: Duration = Duration::from_millis(500);

/// The label of the list of choices that is open in a dialog. Phones tell only the dialog
/// about back, which has to close the list first.
#[derive(Clone, Copy)]
pub(super) struct OpenList(pub(super) Signal<Option<&'static str>>);

impl OpenList {
    /// For the lists in the dialog that is being made.
    pub(super) fn provide() -> Self {
        let list = Self(signal(None));
        provide_context(list);
        list
    }

    /// Back or Escape: closes the open list, or else the dialog.
    pub(super) fn cancel(self, close: impl Fn()) {
        if self.0.get_untracked().is_some() {
            self.0.set(None);
        } else {
            close();
        }
    }
}

/// Content over the page: a card in the middle on the desktops, a panel at the
/// bottom on phones. `content` is made again each time it opens. `above` shows over it.
pub(crate) fn modal<E: IntoElement, A: IntoElement>(
    open: impl Fn() -> bool + Copy + 'static,
    label: impl Fn() -> &'static str + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
    content: impl Fn() -> E + Copy + 'static,
    above: impl Fn() -> A + Copy + 'static,
) -> AnyElement {
    if is_desktop() {
        return when(open, move || {
            let list = OpenList::provide();
            let resized = stored(None::<(f32, Instant)>);
            let settled =
                move || resized.with(|last| last.is_none_or(|(_, at)| at.elapsed() >= SETTLING));
            dialog()
                .animation(ModalAnimation::Fade)
                .label(label())
                .on_cancel(move || list.cancel(on_close))
                // The app closes it. The system would also close it where back only leaves for the
                // dialog before, and then the app would show the rest in a window that is gone.
                .close_on_escape(false)
                .flex_1()
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .bg(|| tokens::named("scrim"))
                        .on_press(move || {
                            if settled() {
                                on_close();
                            }
                        }),
                )
                // The dialog covers the header of the page.
                .child(drag_strip())
                .child(motion::pop(
                    card()
                        .m(auto())
                        .w(px(440.0))
                        .max_w(relative(0.92))
                        .max_h(relative(0.88))
                        .flex_shrink(1.0)
                        .corners(px(20.0))
                        .p_5()
                        .on_layout(move |frame: &Bounds<Points>| {
                            let height = frame.size.height.0;
                            resized.with(|last| {
                                if last.is_none_or(|(old, _)| (old - height).abs() > 1.0) {
                                    *last = Some((height, Instant::now()));
                                }
                            });
                        })
                        .child(content()),
                ))
                .child(above())
        })
        .into_element();
    }
    drawer(
        open,
        label,
        on_close,
        move || {
            card()
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .rounded_t(px(24.0))
                .border_curve(BorderCurve::Continuous)
                .px_5()
                .pt_3()
                .pb_safe_area_plus(px(20.0))
                .child(
                    view()
                        .self_center()
                        .w(px(36.0))
                        .h(px(4.0))
                        .mb_3()
                        .rounded_full()
                        .bg(|| tokens::named("dashed")),
                )
                .child(content())
        },
        above,
    )
    .into_element()
}

/// What a dialog scrolls. The scroll cuts off what stands out of it, so it leaves room for
/// the wash of a line, the light around keys and the ring of the focus.
pub(crate) fn modal_scroll(content: View, grows: bool) -> Scroll {
    const ROOM: f32 = 12.0;
    const ABOVE: f32 = 4.0;
    scroll()
        .when(grows, |s| s.flex_1())
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .mx(px(-ROOM))
        .my(px(-ABOVE))
        .child(content.gap_4().px(px(ROOM)).py(px(ABOVE)))
}

fn card() -> View {
    view()
        .bg(move || theme().popover)
        .text_color(move || theme().popover_foreground)
        .shadow(tokens::lit())
        .border_1()
        .border_color(move || theme().input)
}

/// The title of a dialog and the button that closes it.
pub(crate) fn modal_title(
    title: impl IntoReactive<SharedString>,
    on_close: impl Fn() + 'static,
) -> impl IntoElement {
    let title = title.into_reactive();
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            marquee(computed(move || title.get()), 1, |title| {
                tokens::as_heading(title).text_base()
            })
            .flex_1(),
        )
        .child(bare_button(Edge::Right, "关闭", close(), on_close))
}

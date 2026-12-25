use nsh_base::{SheetEvent, dialog, sheet, theme};
use nsh_core::prelude::*;

use super::{ButtonSize, close, icon_button, motion, tokens};

/// Content over the page: a card in the middle on the desktops, a panel at the
/// bottom on phones. `content` is made again each time it opens.
pub(crate) fn modal<E: IntoElement>(
    open: impl Fn() -> bool + Copy + 'static,
    label: impl Fn() -> &'static str + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
    content: impl Fn() -> E + Copy + 'static,
) -> AnyElement {
    if is_desktop() {
        return when(open, move || {
            dialog()
                .animation(ModalAnimation::Fade)
                .label(label())
                .on_cancel(on_close)
                .flex_1()
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .bg(|| tokens::named("scrim"))
                        .on_press(on_close),
                )
                .child(motion::pop(
                    card()
                        .m(auto())
                        .w(px(440.0))
                        .max_w(relative(0.92))
                        .max_h(relative(0.88))
                        .flex_shrink(1.0)
                        .rounded(px(20.0))
                        .p_5()
                        .child(content()),
                ))
        })
        .into_element();
    }
    sheet()
        .open(move || Some(open()))
        .on_open_change(move |event: &SheetEvent| {
            if let SheetEvent::OpenChange(false, _) = event {
                on_close();
            }
        })
        .close_on_swipe(true)
        .accessibility_label(move || Some(label().into()))
        .backdrop_style(|s| s.bg(|| tokens::named("scrim")))
        .popup_style(|s| s.max_h(relative(0.88)))
        .child(dynamic(move || {
            card()
                .max_h(relative(1.0))
                .rounded_t(px(24.0))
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
        }))
        .into_element()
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
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            tokens::heading(title)
                .text_lg()
                .flex_1()
                .min_w(px(0.0))
                .number_of_lines(1),
        )
        .child(icon_button(
            ButtonSize::Small,
            "关闭",
            close(),
            || false,
            on_close,
        ))
}

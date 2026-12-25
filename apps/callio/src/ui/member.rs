use callio_client::MemberState;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Icon, icon, motion, tokens};

/// Round trips over this many milliseconds make a conversation awkward.
const SLOW_LINK: u32 = 200;

/// One member: who, whether they speak, and how good their link is.
pub(crate) fn member_row(
    member: impl Fn() -> MemberState + Copy + 'static,
    is_me: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let speaking = computed(move || member().speaking);
    let link = computed(move || member().link);
    let name = computed(move || member().name);
    let slow = move || link.get().is_some_and(|link| link.rtt_ms > SLOW_LINK);
    let fade = |v: View| {
        v.when(!reduce_motion(), |v| {
            v.transition().duration(motion::FAST).ease_out()
        })
    };
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .min_h(px(56.0))
        .child(
            fade(view())
                .size(px(40.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(move || {
                    if speaking.get() {
                        tokens::success()
                    } else {
                        theme().secondary
                    }
                })
                .bg(move || theme().secondary)
                .accessibility_elements_hidden(true)
                .child(
                    text(move || initial(&name.get()))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().secondary_foreground),
                ),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    tokens::body(text(move || name.get()))
                        .flex_shrink(1.0)
                        .number_of_lines(1),
                )
                .child(when(is_me, || {
                    text("我")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                }))
                .child(
                    fade(view())
                        .text_color(tokens::success)
                        .label("正在说话")
                        .accessible(move || speaking.get())
                        .style_when(move || !speaking.get(), |s| s.opacity(0.0))
                        .child(icon(Icon::Speaking)),
                ),
        )
        .child(
            view()
                .items_end()
                .child(
                    text(move || match link.get() {
                        Some(link) => format!("{} ms", link.rtt_ms),
                        None => "测量中".to_owned(),
                    })
                    .text_sm()
                    .tabular_nums()
                    .text_color(move || {
                        if slow() {
                            tokens::warning()
                        } else {
                            theme().muted_foreground
                        }
                    }),
                )
                .child(when(
                    move || loss_percent(link.get()) > 0,
                    move || {
                        text(move || format!("丢包 {}%", loss_percent(link.get())))
                            .text_xs()
                            .tabular_nums()
                            .text_color(tokens::warning)
                    },
                )),
        )
}

fn loss_percent(link: Option<callio_client::Link>) -> u16 {
    link.map_or(0, |link| link.loss_permille / 10)
}

fn initial(name: &str) -> String {
    name.chars().take(1).flat_map(char::to_uppercase).collect()
}

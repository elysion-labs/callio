use callio_client::DeviceInfo;
use nsh_base::{SelectEntry, SelectItem, select, theme};
use nsh_core::{color::black, prelude::*};

use super::{Icon, icon, motion, tokens};

/// The value of the entry that follows the system.
const SYSTEM: &str = "";

/// Chooses a device or the system's default.
pub(crate) fn device_select(
    label: &'static str,
    devices: impl Fn() -> Vec<DeviceInfo> + Copy + 'static,
    chosen: impl Fn() -> Option<String> + Copy + 'static,
    in_use: impl Fn() -> Option<String> + Copy + 'static,
    on_change: impl Fn(Option<String>) + 'static,
) -> impl IntoElement {
    let name = move |id: &str| {
        devices()
            .into_iter()
            .find(|device| device.id == id)
            .map(|device| device.name)
    };
    let shown = move || match (chosen().and_then(|id| name(&id)), in_use()) {
        (Some(name), _) => name,
        // The chosen device is gone, or nothing was chosen.
        (None, Some(id)) => format!("自动：{}", name(&id).unwrap_or_default()),
        (None, None) => "没有设备".to_owned(),
    };
    let animated = !reduce_motion();
    view()
        .gap_1()
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground)
                .accessibility_elements_hidden(true),
        )
        .child(
            select()
                .items(move || {
                    let mut items = vec![SelectItem::new(SYSTEM, "自动")];
                    items.extend(devices().into_iter().map(|d| SelectItem::new(d.id, d.name)));
                    items
                })
                .value(move || Some(SharedString::from(chosen().unwrap_or_default())))
                .on_change(move |value: &Option<SharedString>| {
                    let value = value.as_deref().filter(|value| *value != SYSTEM);
                    on_change(value.map(str::to_owned));
                })
                .accessibility_label(label)
                .offset(px(4.0))
                .margin(px(8.0))
                .backdrop_style(|s| s.bg(black().opacity(0.4)))
                .popup_style(move |s| {
                    let s = s.p_1().bg(move || theme().popover);
                    if !is_desktop() {
                        return s.rounded_t(px(20.0)).pb_safe_area_plus(px(8.0));
                    }
                    let s = s
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .shadow_lg();
                    if animated {
                        s.transition().duration(motion::FAST).ease_out()
                    } else {
                        s
                    }
                })
                .popup_starting_style(move |s| if animated { hidden(s) } else { s })
                .popup_ending_style(move |s| if animated { hidden(s) } else { s })
                .item_class("rounded-lg hover:bg-accent focus:bg-accent active:bg-accent selected:font-medium selected:bg-secondary")
                .render_item(|item: &SelectEntry| {
                    tokens::body(
                        view()
                            .min_h(tokens::control_height())
                            .px_3()
                            .py_2()
                            .justify_center()
                            .child(text(item.title.clone())),
                    )
                })
                .trigger(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .min_h(tokens::control_height())
                        .px_3()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().input)
                        .bg(move || theme().card)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.bg(move || theme().secondary))
                        .focus_visible(|s| {
                            s.outline(px(2.0))
                                .outline_offset(px(2.0))
                                .outline_color(move || theme().ring)
                        })
                        .when(animated, |v| {
                            v.transition_colors().duration(motion::INSTANT)
                        })
                        .child(
                            tokens::body(text(shown))
                                .flex_1()
                                .min_w(px(0.0))
                                .number_of_lines(1),
                        )
                        .child(icon(Icon::ChevronDown)),
                ),
        )
}

fn hidden<S: Styled>(style: S) -> S {
    style.opacity(0.0).translate_y(px(-4.0))
}

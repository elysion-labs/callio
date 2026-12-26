use callio_client::DeviceInfo;
use nsh_base::{MenuPresentation, SelectEntry, SelectEvent, SelectItem, select, theme};
use nsh_core::prelude::*;

use super::tokens::Corners;

use super::{Feel, Icon, feel, icon, modal::OpenList, motion, tokens};

/// The value of the entry that follows the system.
const SYSTEM: &str = "";

/// Chooses a device or the system's default.
pub(crate) fn device_select(
    shape: Icon,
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
    let options = move || {
        let mut options = vec![(SYSTEM.to_owned(), "自动".to_owned())];
        options.extend(devices().into_iter().map(|d| (d.id, d.name)));
        options
    };
    select_field(
        shape,
        label,
        options,
        move || chosen().unwrap_or_default(),
        shown,
        move |id| on_change((id != SYSTEM).then_some(id)),
    )
}

/// Chooses one of a list of values with names.
pub(crate) fn select_field(
    shape: Icon,
    label: &'static str,
    options: impl Fn() -> Vec<(String, String)> + Copy + 'static,
    chosen: impl Fn() -> String + Copy + 'static,
    shown: impl Fn() -> String + Copy + 'static,
    on_change: impl Fn(String) + 'static,
) -> impl IntoElement {
    let animated = !reduce_motion();
    let OpenList(list) = use_context().unwrap_or_else(|| OpenList(signal(None)));
    let is_open = move || list.get() == Some(label);
    cleanup(move || {
        if untracked(is_open) {
            list.set(None);
        }
    });
    view()
        .gap_1p5()
        .child(icon::label(shape, label))
        .child(
            select()
                .items(move || {
                    let options = options().into_iter();
                    options.map(|(id, name)| SelectItem::new(id, name)).collect::<Vec<_>>()
                })
                .value(move || Some(SharedString::from(chosen())))
                .on_change(move |value: &Option<SharedString>| {
                    if let Some(value) = value {
                        on_change(value.to_string());
                        feel(Feel::Switch);
                    }
                })
                .open(move || Some(is_open()))
                .on_open_change(move |event: &SelectEvent| match event {
                    SelectEvent::OpenChange(true, _) => {
                        feel(Feel::Switch);
                        list.set(Some(label));
                    }
                    SelectEvent::OpenChange(false, _) if untracked(is_open) => list.set(None),
                    _ => {}
                })
                .accessibility_label(label)
                .offset(px(4.0))
                .margin(px(8.0))
                // Beside its field on phones too, where another drawer would cover the first.
                .presentation(MenuPresentation::Popover)
                .popup_style(move |s| {
                    let s = s
                        .p_1()
                        .bg(move || theme().popover)
                        .corners(move || theme().radius)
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
                        .corners(move || theme().radius)
                        .bg(move || theme().secondary)
                        .shadow(tokens::raised())
                        .hover(|s| s.bg(|| tokens::named("secondary-hover")))
                        .active(|s| {
                            s.bg(|| tokens::named("secondary-pressed"))
                                .shadow(tokens::pressed())
                        })
                        .focus_visible(tokens::focus_ring)
                        .map(|v| motion::smooth(v, motion::INSTANT))
                        .child(
                            tokens::body(text(shown))
                                .flex_1()
                                .min_w(px(0.0))
                                .number_of_lines(1),
                        )
                        .child(
 view().text_color(move || theme().muted_foreground).child(icon::chevron_down())),
                ),
        )
}

fn hidden<S: Styled>(style: S) -> S {
    style.opacity(0.0).translate_y(px(-4.0))
}

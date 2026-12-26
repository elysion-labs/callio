//! Which Callio this is, what changed in it, and the newer one.

use nsh_core::{element::open_url, prelude::*};

use super::{dialogs::framed, fact};
use crate::{
    session::{Dialog, Session},
    ui::{self, Icon, Variant},
    updates::{self, CHANGELOG, changes},
};

const PROJECT: &str = "https://github.com/elysion-labs/callio";
const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(super) fn version(session: Session) -> View {
    session.look_for_update();
    let has_update = move || session.update().is_some();
    view()
        .child(
            view()
                .gap_1()
                .child(fact(Icon::Version, "应用版本", || VERSION.to_owned()))
                .child(fact(Icon::Server, "服务器版本", move || {
                    session.snapshot(|s| match (&s.server_version, &s.account) {
                        (Some(version), _) => version.clone(),
                        (None, Some(_)) => "旧版本，请更新".to_owned(),
                        // Not connected yet.
                        (None, None) => "—".to_owned(),
                    })
                }))
                .child(when(has_update, move || {
                    ui::list_action(
                        Icon::Update,
                        Variant::Secondary,
                        "有新版本",
                        move || {
                            session.open(Dialog::Update);
                        },
                    )
                }))
                .child(ui::list_action(
                    Icon::Changes,
                    Variant::Secondary,
                    "更新日志",
                    move || session.open(Dialog::Changelog),
                ))
                .child(ui::list_action(
                    Icon::Project,
                    Variant::Secondary,
                    "项目主页",
                    || drop(open_url(PROJECT)),
                ))
                .child(ui::list_action(
                    Icon::Log,
                    Variant::Secondary,
                    "导出日志",
                    move || session.open(Dialog::ExportLog),
                )),
        )
        .child(ui::switch(
            Icon::Log,
            "记录日志",
            "只存在这台设备上，出问题时用来找原因",
            move || session.preferences(|p| p.log),
            move |on| session.prefer(|p| p.log = on),
        ))
}

/// The newer version and what changed in it.
pub(super) fn update(session: Session) -> AnyElement {
    // Stays while the dialog closes after a check that found nothing.
    let Some(offer) = untracked(|| session.update()) else {
        return view().into_element();
    };
    let in_call = move || session.snapshot(|s| s.room.is_some());
    let loads = move || session.downloaded().is_some();
    let installs = updates::installs();
    let action = move || match session.downloaded() {
        Some(share) if share < 1.0 => format!("正在下载 {:.0}%", share * 100.0),
        Some(_) => "正在安装…".to_owned(),
        None if !installs => "去下载".to_owned(),
        None if is_desktop() => "更新并重启".to_owned(),
        None => "更新".to_owned(),
    };
    // Closing does not stop the download.
    let later = move || {
        if loads() {
            "后台下载"
        } else {
            "以后再说"
        }
    };
    let body = view()
        .child(notes(offer.notes.as_deref().unwrap_or_default()))
        .child(when(in_call, || ui::hint("更新会先离开当前房间。")));
    let bottom = view()
        .gap_4()
        .child(when(loads, move || {
            ui::progress("下载进度", move || {
                session.downloaded().unwrap_or_default()
            })
        }))
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(ui::button(Variant::Secondary, later, move || session.close()).flex_1())
                .child(
                    ui::button(Variant::Primary, action, move || session.install_update())
                        .disabled(loads)
                        .flex_1(),
                ),
        );
    framed(
        ui::modal_title(format!("更新到 {}", offer.version), move || {
            session.close()
        }),
        body,
        Some(bottom.into_element()),
    )
}

/// What changed in every version.
pub(super) fn changelog(session: Session) -> AnyElement {
    let versions = changes(CHANGELOG).map(|(version, text)| {
        let title = view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(ui::heading(version).text_base())
            .when(version == VERSION, |v| v.child(ui::tag("当前版本")));
        view().gap_2().child(title).child(notes(text))
    });
    let versions: Vec<_> = versions.collect();
    let body = if versions.is_empty() {
        view().child(ui::hint("第一个版本还没有发布。"))
    } else {
        view().children(versions)
    };
    framed(
        ui::modal_title("更新日志", move || session.close()),
        body,
        None,
    )
}

/// The little Markdown of the changelog: headings and lists.
fn notes(markdown: &str) -> View {
    let lines = markdown.lines().map(str::trim).filter(|l| !l.is_empty());
    view()
        .gap_1p5()
        .children(lines.enumerate().map(|(at, line)| {
            if let Some(title) = line.strip_prefix("### ") {
                return ui::hint(title.to_owned())
                    .font_weight(FontWeight::MEDIUM)
                    .when(at > 0, |t| t.mt_3())
                    .into_element();
            }
            let Some(item) = line.strip_prefix("- ") else {
                return ui::body(text(line.to_owned())).into_element();
            };
            view()
                .flex_row()
                .gap_2()
                .child(
                    ui::body(text("•"))
                        .text_color(ui::muted)
                        .accessibility_elements_hidden(true),
                )
                .child(ui::body(text(item.to_owned())).flex_1().min_w(px(0.0)))
                .into_element()
        }))
}

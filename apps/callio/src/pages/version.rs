//! Which Callio this is. Updates will be offered here.

use nsh_core::{element::open_url, prelude::*};

use super::fact;
use crate::{
    session::Session,
    ui::{self, Icon, Variant},
};

const PROJECT: &str = "https://github.com/elysion-labs/callio";

pub(super) fn version(session: Session) -> View {
    view().child(
        view()
            .gap_1()
            .child(fact(Icon::Version, "应用版本", || {
                env!("CARGO_PKG_VERSION").to_owned()
            }))
            .child(fact(Icon::Server, "服务器版本", move || {
                session.snapshot(|s| match (&s.server_version, &s.account) {
                    (Some(version), _) => version.clone(),
                    (None, Some(_)) => "旧版本，请更新".to_owned(),
                    // Not connected yet.
                    (None, None) => "—".to_owned(),
                })
            }))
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
                move || session.export_log(),
            )),
    )
}

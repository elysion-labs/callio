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
            .child(fact(Icon::Version, "当前版本", || {
                env!("CARGO_PKG_VERSION").to_owned()
            }))
            .child(fact(Icon::Server, "服务器", move || {
                session.server_name()
            }))
            .child(ui::list_action(
                Icon::Project,
                Variant::Secondary,
                "项目主页",
                || drop(open_url(PROJECT)),
            )),
    )
}

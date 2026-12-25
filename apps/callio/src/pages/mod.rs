//! One file per page.

mod call;
mod connect;

pub(crate) use call::call;
pub(crate) use connect::connect;

use nsh_core::prelude::*;

/// The widest a page's content gets.
const CONTENT_WIDTH: f32 = 448.0;

/// Centers a page's content and keeps its margins.
fn column() -> View {
    view()
        .w_full()
        .max_w(px(CONTENT_WIDTH))
        .self_center()
        .px_4()
}

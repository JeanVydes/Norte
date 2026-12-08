//! The report an edit returns: what applied, what failed and why.

mod audit;
mod hints;
mod render;
pub(crate) mod snippet;

pub(crate) use hints::escape_hint;
pub(crate) use render::render;

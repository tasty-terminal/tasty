//! workspace·pane·tab·surface 구조와 surface 내용.

#[cfg(feature = "gui")]
pub(super) mod markdown;
pub(super) mod meta;
pub(crate) mod pane;
pub(crate) mod surface;
#[cfg(feature = "gui")]
pub(crate) mod surface_file;
pub(crate) mod tab;
pub(crate) mod tree_busy;
pub(crate) mod workspace;
pub(crate) mod workspace_category;

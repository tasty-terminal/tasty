//! 레이아웃 트리: workspace·pane·tab·surface 분할 구조와 그 선택·닫힌 구조 사본.

pub(crate) mod binary_tree;
pub mod closed_item;
pub(crate) mod node_key;
pub(crate) mod pane;
pub(crate) mod pane_tree;
pub(crate) mod selection;
pub(crate) mod split_node_id;
pub(crate) mod structure_presentation;
pub(crate) mod surface_descriptor;
pub(crate) mod surface_layout;
pub(crate) mod surface_leaf;
pub(crate) mod tab;
pub(crate) mod workspace;
pub(crate) mod workspace_category;

#[cfg(test)]
mod tests;

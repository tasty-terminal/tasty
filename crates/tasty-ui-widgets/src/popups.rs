//! 팝업 셸 조각과 개별 팝업의 내용.

pub(super) mod approval_choice;
pub(super) mod capture_region;
pub(super) mod capture_tile;
pub(super) mod child_graph;
pub(super) mod collapsed_popup;
pub(super) mod display_windows;
pub(super) mod graph_base_picker;
pub(super) mod info_modal;
pub(super) mod popup_focus_border;
pub(super) mod popup_title;
pub(super) mod ports_favorites;
pub(super) mod ports_header;
pub(super) mod ports_table;
pub(super) mod ports_tabs;
pub(super) mod rename_popup;
pub(super) mod script_confirm;
pub(super) mod workflow_empty;
pub(super) mod workflow_notices;
pub(super) mod workflow_questions;

#[cfg(test)]
#[path = "popups/tests/ports_tests.rs"]
mod ports_tests;

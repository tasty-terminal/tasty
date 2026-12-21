//! 팝업·사이드바·탭바 화면 예제.
//! 본체 바이너리에 의존할 수 없어 일부 뷰의 props와 레이아웃을 복제한다.
//! 이 경우 본체 변경 후 시각적 일치를 직접 확인해야 한다.
//! 공용 크레이트에 있는 뷰는 같은 함수를 호출하고 예제 데이터만 전달한다.
//! 새 화면도 공용 뷰를 우선한다: docs/dev-guide/gallery-first.md.

pub mod apply_preset;
pub mod approval;
pub mod bar_reopen;
pub mod capture_queue;
pub mod capture_region;
pub mod category_dialogs;
pub mod clipboard_viewer;
pub mod collapsed_popup;
pub mod command_palette;
pub mod convert;
pub mod display_windows;
pub mod download_run;
pub mod drop_overlay;
pub mod empty_surface;
pub mod explorer_context_menu;
pub mod explorer_favorite_popup;
pub mod explorer_file_info;
pub mod explorer_jobs;
pub mod explorer_ops;
pub mod explorer_props_actions;
pub mod explorer_rename_popup;
pub mod explorer_select;
pub mod explorer_sidebar;
pub mod explorer_states;
pub mod explorer_surface;
pub mod explorer_tab_bar;
pub mod explorer_toolbar;
pub mod explorer_view_cells;
pub mod explorer_view_toggle;
pub mod file_handler_picker;
pub mod file_picker;
pub mod fullscreen_stage;
pub mod git_viewer;
pub mod glyph;
pub mod html_address;
pub mod html_chrome;
pub mod html_display_backend;
pub mod hub_install;
pub mod hub_themes;
pub mod image_viewer;
pub mod info_modal;
pub mod kb_import_export;
pub mod kb_plugins;
pub mod key_recorder;
pub mod markdown_open;
pub mod markdown_viewer;
pub mod md_address;
pub mod md_large_file;
pub mod modifier_hint;
pub mod move_source;
pub mod notification_panel;
pub mod occupancy_borders;
#[cfg(test)]
pub(crate) mod painted;
pub mod plugin_settings;
pub mod plugin_settings_rules;
pub mod plugins_window;
pub mod port_scanner;
pub mod preset_editor;
pub mod preset_surface_settings;
pub mod preset_view;
pub mod prim_autocomplete;
pub mod prim_button;
pub mod prim_center_state;
pub mod prim_chips;
pub mod prim_code_area;
pub mod prim_drilldown;
pub mod prim_forms;
pub mod prim_help_hint;
pub mod prim_icon_button;
pub mod prim_input;
pub mod prim_layout_shell;
pub mod prim_listctrl;
pub mod prim_multiselect;
pub mod prim_nav;
pub mod prim_path_field;
pub mod prim_searchable_select;
pub mod prim_spinner;
pub mod prim_status_dot;
pub mod prim_status_resolution;
pub mod prim_tab;
pub mod prim_table;
pub mod prim_text_caret;
pub mod quit_modal;
pub mod remote;
pub mod remote_attach;
pub mod remote_connect_toast;
pub mod remote_row_menu;
pub mod rename_popup;
pub mod restore_notice;
pub mod scrim_scope;
pub mod script_confirm;
pub mod script_manager;
pub mod search_bar;
pub mod segmented;
pub mod selected_row;
pub mod settings;
pub mod settings_anomaly_detection;
pub mod settings_appearance_colors;
pub mod settings_bars;
pub mod settings_budget;
pub mod settings_control_metrics;
pub mod settings_file_handlers;
pub mod settings_font_override;
pub mod settings_font_rejected;
pub mod settings_frame_rate;
pub mod settings_general_grid;
pub mod settings_handler;
pub mod settings_hook_override;
pub mod settings_hook_seq;
pub mod settings_keybinding_rows;
pub mod settings_macos_permissions;
pub mod settings_narrow_rows;
pub mod settings_number;
pub mod settings_performance;
pub mod settings_remote_attach;
pub mod settings_remote_transfer;
pub mod settings_task_pipeline;
pub mod settings_titlebar_linux;
pub mod settings_toolbars;
pub mod sidebar;
pub mod sidebar_context_menu;
pub mod sidebar_running_count;
pub mod status_bar;
pub mod status_bar_remote;
pub mod status_bar_theme_cell;
pub mod surface_highlights;
pub mod switch_overlay;
pub mod tab_bar;
pub mod terminal_link_remote;
pub mod titlebar;
pub mod toast;
pub mod tools_menu;
pub mod transfer;
pub mod workflow;

pub mod attach_loading;
pub mod webview_opaque;
pub mod window_tab_focus;

#[cfg(test)]
#[path = "components/tests/empty_star_tests.rs"]
mod empty_star_tests;
#[cfg(test)]
#[path = "components/tests/remote_connect_toast_tests.rs"]
mod remote_connect_toast_tests;
#[cfg(test)]
#[path = "components/tests/sample_inset_tests.rs"]
mod sample_inset_tests;
#[cfg(test)]
#[path = "components/tests/selected_row_ink_tests.rs"]
mod selected_row_ink_tests;
#[cfg(test)]
#[path = "components/tests/window_frame_tests.rs"]
mod window_frame_tests;

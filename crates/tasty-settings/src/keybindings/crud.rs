//! `KeybindingSettings` — CRUD 메서드 (binding 추가/제거/충돌 검사 등).

use std::collections::HashSet;

use super::KeybindingSettings;
use crate::general::GeneralSettings;

impl KeybindingSettings {
    /// 일반 단축키 필드 전체 목록 (modifier 필드 제외).
    /// 중복 검사 및 field_id ↔ 라벨 매핑에 사용.
    pub const GENERAL_BINDING_FIELDS: &'static [(&'static str, &'static str)] = &[
        ("new_workspace", "settings.keybindings.new_workspace_label"),
        ("new_tab", "settings.keybindings.new_tab_label"),
        (
            "split_pane_vertical",
            "settings.keybindings.split_pane_vertical_label",
        ),
        (
            "split_pane_horizontal",
            "settings.keybindings.split_pane_horizontal_label",
        ),
        (
            "split_surface_vertical",
            "settings.keybindings.split_surface_vertical_label",
        ),
        (
            "split_surface_horizontal",
            "settings.keybindings.split_surface_horizontal_label",
        ),
        (
            "toggle_settings",
            "settings.keybindings.toggle_settings_label",
        ),
        (
            "toggle_notifications",
            "settings.keybindings.toggle_notifications_label",
        ),
        (
            "toggle_child_graph",
            "settings.keybindings.toggle_child_graph_label",
        ),
        (
            "toggle_workflow_list",
            "settings.keybindings.toggle_workflow_list_label",
        ),
        (
            "open_port_scanner",
            "settings.keybindings.open_port_scanner_label",
        ),
        (
            "open_remote_tool",
            "settings.keybindings.open_remote_tool_label",
        ),
        (
            "open_preset_window",
            "settings.keybindings.open_preset_window_label",
        ),
        ("open_tutorial", "settings.keybindings.open_tutorial_label"),
        (
            "open_file_picker",
            "settings.keybindings.open_file_picker_label",
        ),
        (
            "fullscreen_stage_exit",
            "settings.keybindings.fullscreen_stage_exit_label",
        ),
        ("close_pane", "settings.keybindings.close_pane_label"),
        ("close_surface", "settings.keybindings.close_surface_label"),
        (
            "close_workspace",
            "settings.keybindings.close_workspace_label",
        ),
        (
            "toggle_left_sidebar",
            "settings.keybindings.toggle_left_sidebar_label",
        ),
        (
            "toggle_right_sidebar",
            "settings.keybindings.toggle_right_sidebar_label",
        ),
        (
            "toggle_top_bar",
            "settings.keybindings.toggle_top_bar_label",
        ),
        (
            "toggle_bottom_bar",
            "settings.keybindings.toggle_bottom_bar_label",
        ),
        (
            "toggle_categories_collapsed",
            "settings.keybindings.toggle_categories_collapsed_label",
        ),
        (
            "focus_pane_next",
            "settings.keybindings.focus_pane_next_label",
        ),
        (
            "focus_pane_prev",
            "settings.keybindings.focus_pane_prev_label",
        ),
        (
            "focus_surface_next",
            "settings.keybindings.focus_surface_next_label",
        ),
        (
            "focus_surface_prev",
            "settings.keybindings.focus_surface_prev_label",
        ),
        (
            "restore_closed",
            "settings.keybindings.restore_closed_label",
        ),
        (
            "screenshot_to_clipboard",
            "settings.keybindings.screenshot_to_clipboard_label",
        ),
        (
            "screenshot_queue_start",
            "settings.keybindings.screenshot_queue_start_label",
        ),
        (
            "screenshot_queue_paste_one",
            "settings.keybindings.screenshot_queue_paste_one_label",
        ),
        (
            "screenshot_queue_paste_all",
            "settings.keybindings.screenshot_queue_paste_all_label",
        ),
        ("quit", "settings.keybindings.quit_label"),
        (
            "quit_immediate",
            "settings.keybindings.quit_immediate_label",
        ),
        ("quit_minimize", "settings.keybindings.quit_minimize_label"),
        ("open_explorer", "settings.keybindings.open_explorer_label"),
        (
            "convert_surface",
            "settings.keybindings.convert_surface_label",
        ),
        (
            "convert_to_explorer",
            "settings.keybindings.convert_to_explorer_label",
        ),
        ("new_window", "settings.keybindings.new_window_label"),
        (
            "pop_out_workspace",
            "settings.keybindings.pop_out_workspace_label",
        ),
        (
            "move_workspace",
            "settings.keybindings.move_workspace_label",
        ),
        (
            "move_workspace_here",
            "settings.keybindings.move_workspace_here_label",
        ),
        ("new_display_window", "display_window.new"),
        ("display_windows", "display_window.list_menu_item"),
        ("close_active", "settings.keybindings.close_active_label"),
        ("next_tab", "settings.keybindings.next_tab_label"),
        ("prev_tab", "settings.keybindings.prev_tab_label"),
        ("find", "settings.keybindings.find_label"),
        ("copy", "settings.keybindings.copy_label"),
        ("copy_path", "settings.keybindings.copy_path_label"),
        ("cut", "settings.keybindings.cut_label"),
        ("select_all", "settings.keybindings.select_all_label"),
        (
            "enter_copy_mode",
            "settings.keybindings.enter_copy_mode_label",
        ),
        ("viewer_prev", "settings.keybindings.viewer_prev_label"),
        ("viewer_next", "settings.keybindings.viewer_next_label"),
        ("refresh", "settings.keybindings.refresh_label"),
        (
            "explorer_refresh",
            "settings.keybindings.explorer_refresh_label",
        ),
        (
            "explorer_go_up",
            "settings.keybindings.explorer_go_up_label",
        ),
        ("explorer_back", "settings.keybindings.explorer_back_label"),
        (
            "explorer_forward",
            "settings.keybindings.explorer_forward_label",
        ),
        (
            "explorer_focus_address",
            "settings.keybindings.explorer_focus_address_label",
        ),
        (
            "explorer_toggle_preview",
            "settings.keybindings.explorer_toggle_preview_label",
        ),
        (
            "explorer_toggle_hidden",
            "settings.keybindings.explorer_toggle_hidden_label",
        ),
        (
            "explorer_properties",
            "settings.keybindings.explorer_properties_label",
        ),
        (
            "explorer_new_folder",
            "settings.keybindings.explorer_new_folder_label",
        ),
        (
            "explorer_new_file",
            "settings.keybindings.explorer_new_file_label",
        ),
        ("explorer_undo", "settings.keybindings.explorer_undo_label"),
        ("explorer_redo", "settings.keybindings.explorer_redo_label"),
        ("paste", "settings.keybindings.paste_label"),
        ("page_undo", "settings.keybindings.page_undo_label"),
        ("page_redo", "settings.keybindings.page_redo_label"),
        ("zoom_in", "settings.keybindings.zoom_in_label"),
        ("zoom_out", "settings.keybindings.zoom_out_label"),
        ("zoom_reset", "settings.keybindings.zoom_reset_label"),
        ("rename_tab", "settings.keybindings.rename_tab_label"),
        (
            "rename_workspace",
            "settings.keybindings.rename_workspace_label",
        ),
        (
            "rename_workspace_subtitle",
            "settings.keybindings.rename_workspace_subtitle_label",
        ),
        (
            "toggle_command_palette",
            "settings.keybindings.toggle_command_palette_label",
        ),
        (
            "apply_workspace_preset",
            "settings.keybindings.apply_workspace_preset_label",
        ),
        (
            "apply_tab_preset",
            "settings.keybindings.apply_tab_preset_label",
        ),
        (
            "apply_pane_preset",
            "settings.keybindings.apply_pane_preset_label",
        ),
        (
            "minimize_window",
            "settings.keybindings.minimize_window_label",
        ),
        (
            "maximize_window",
            "settings.keybindings.maximize_window_label",
        ),
        ("close_window", "settings.keybindings.close_window_label"),
    ];

    /// 입력칸 안에서만 검사하는 바인딩. 전역 단축키 경로(키 전달·명령 팔레트·modifier hint·webview
    /// 키 선점)는 [`Self::GENERAL_BINDING_FIELDS`] 만 읽으므로 여기 둔 키는 터미널이나 webview 에서
    /// 가로채지 않는다. 충돌 검사도 같은 목록 안에서만 한다.
    pub const TEXT_FIELD_BINDING_FIELDS: &'static [(&'static str, &'static str)] = &[
        (
            "code_area_apply",
            "settings.keybindings.code_area_apply_label",
        ),
        (
            "code_area_cancel",
            "settings.keybindings.code_area_cancel_label",
        ),
    ];

    /// 탐색기에 포커스가 있을 때만 검사하는 목록 바인딩(현재 항목 이동·선택 넓히기·열기·선택 해제·이름 변경·휴지통).
    /// 전역 단축키 경로는 [`Self::GENERAL_BINDING_FIELDS`] 만 읽으므로 여기 둔 방향키는 터미널에서
    /// 가로채지 않는다. 충돌 검사도 같은 목록 안에서만 한다. 탐색기 경로가 전역 바인딩보다 먼저 키를
    /// 보므로 `explorer_rename` 의 F2 는 탐색기에서만 `rename_tab` 을 앞선다.
    pub const EXPLORER_LIST_BINDING_FIELDS: &'static [(&'static str, &'static str)] = &[
        (
            "explorer_cursor_up",
            "settings.keybindings.explorer_cursor_up_label",
        ),
        (
            "explorer_cursor_down",
            "settings.keybindings.explorer_cursor_down_label",
        ),
        (
            "explorer_cursor_left",
            "settings.keybindings.explorer_cursor_left_label",
        ),
        (
            "explorer_cursor_right",
            "settings.keybindings.explorer_cursor_right_label",
        ),
        (
            "explorer_cursor_home",
            "settings.keybindings.explorer_cursor_home_label",
        ),
        (
            "explorer_cursor_end",
            "settings.keybindings.explorer_cursor_end_label",
        ),
        (
            "explorer_cursor_page_up",
            "settings.keybindings.explorer_cursor_page_up_label",
        ),
        (
            "explorer_cursor_page_down",
            "settings.keybindings.explorer_cursor_page_down_label",
        ),
        (
            "explorer_extend_up",
            "settings.keybindings.explorer_extend_up_label",
        ),
        (
            "explorer_extend_down",
            "settings.keybindings.explorer_extend_down_label",
        ),
        (
            "explorer_extend_left",
            "settings.keybindings.explorer_extend_left_label",
        ),
        (
            "explorer_extend_right",
            "settings.keybindings.explorer_extend_right_label",
        ),
        (
            "explorer_extend_home",
            "settings.keybindings.explorer_extend_home_label",
        ),
        (
            "explorer_extend_end",
            "settings.keybindings.explorer_extend_end_label",
        ),
        (
            "explorer_extend_page_up",
            "settings.keybindings.explorer_extend_page_up_label",
        ),
        (
            "explorer_extend_page_down",
            "settings.keybindings.explorer_extend_page_down_label",
        ),
        ("explorer_open", "settings.keybindings.explorer_open_label"),
        (
            "explorer_clear_selection",
            "settings.keybindings.explorer_clear_selection_label",
        ),
        (
            "explorer_rename",
            "settings.keybindings.explorer_rename_label",
        ),
        (
            "explorer_trash",
            "settings.keybindings.explorer_trash_label",
        ),
    ];

    /// 설정이 저장·표시하는 모든 콤보 필드(전역 + 입력칸). 설정 화면·가져오기·프리셋 비교가 쓴다.
    pub fn binding_fields() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
        Self::GENERAL_BINDING_FIELDS
            .iter()
            .chain(Self::TEXT_FIELD_BINDING_FIELDS)
            .chain(Self::EXPLORER_LIST_BINDING_FIELDS)
    }

    /// 같은 조합을 공유해도 한 번만 실행되는 필드 쌍. 공통 새로고침은 탐색기 전용 키보다 먼저,
    /// 페이지 실행 취소·다시 실행과 탐색기 이력은 각각의 포커스 범위에서만 처리한다.
    pub const SHARED_COMBO_PAIRS: &'static [(&'static str, &'static str)] = &[
        ("refresh", "explorer_refresh"),
        ("page_undo", "explorer_undo"),
        ("page_redo", "explorer_redo"),
    ];

    /// 두 필드가 같은 조합을 공유해도 되는가. 순서는 무관하다.
    pub fn may_share_combo(a: &str, b: &str) -> bool {
        Self::SHARED_COMBO_PAIRS
            .iter()
            .any(|(x, y)| (*x == a && *y == b) || (*x == b && *y == a))
    }

    /// 필드가 속한 충돌 검사 범위. 알 수 없는 id 는 전역으로 본다.
    fn conflict_scope(field_id: &str) -> &'static [(&'static str, &'static str)] {
        [
            Self::TEXT_FIELD_BINDING_FIELDS,
            Self::EXPLORER_LIST_BINDING_FIELDS,
        ]
        .into_iter()
        .find(|scope| scope.iter().any(|(id, _)| *id == field_id))
        .unwrap_or(Self::GENERAL_BINDING_FIELDS)
    }

    /// 필드 id로 Vec<String> 참조를 얻는다.
    pub fn get_bindings(&self, field_id: &str) -> Option<&[String]> {
        if let Some(i) = super::SUB_EVENT_FIELDS
            .iter()
            .position(|id| *id == field_id)
        {
            return Some(&self.sub_events[i].combo);
        }
        Some(match field_id {
            "new_workspace" => self.new_workspace.as_slice(),
            "new_tab" => self.new_tab.as_slice(),
            "split_pane_vertical" => self.split_pane_vertical.as_slice(),
            "split_pane_horizontal" => self.split_pane_horizontal.as_slice(),
            "split_surface_vertical" => self.split_surface_vertical.as_slice(),
            "split_surface_horizontal" => self.split_surface_horizontal.as_slice(),
            "toggle_settings" => self.toggle_settings.as_slice(),
            "toggle_notifications" => self.toggle_notifications.as_slice(),
            "toggle_child_graph" => self.toggle_child_graph.as_slice(),
            "toggle_workflow_list" => self.toggle_workflow_list.as_slice(),
            "open_port_scanner" => self.open_port_scanner.as_slice(),
            "open_remote_tool" => self.open_remote_tool.as_slice(),
            "open_preset_window" => self.open_preset_window.as_slice(),
            "open_tutorial" => self.open_tutorial.as_slice(),
            "open_file_picker" => self.open_file_picker.as_slice(),
            "close_pane" => self.close_pane.as_slice(),
            "close_surface" => self.close_surface.as_slice(),
            "close_workspace" => self.close_workspace.as_slice(),
            "focus_pane_next" => self.focus_pane_next.as_slice(),
            "focus_pane_prev" => self.focus_pane_prev.as_slice(),
            "focus_surface_next" => self.focus_surface_next.as_slice(),
            "focus_surface_prev" => self.focus_surface_prev.as_slice(),
            "fullscreen_stage_exit" => self.fullscreen_stage_exit.as_slice(),
            "toggle_left_sidebar" => self.toggle_left_sidebar.as_slice(),
            "toggle_right_sidebar" => self.toggle_right_sidebar.as_slice(),
            "toggle_top_bar" => self.toggle_top_bar.as_slice(),
            "toggle_bottom_bar" => self.toggle_bottom_bar.as_slice(),
            "toggle_categories_collapsed" => self.toggle_categories_collapsed.as_slice(),
            "restore_closed" => self.restore_closed.as_slice(),
            "screenshot_to_clipboard" => self.screenshot_to_clipboard.as_slice(),
            "screenshot_queue_start" => self.screenshot_queue_start.as_slice(),
            "screenshot_queue_paste_one" => self.screenshot_queue_paste_one.as_slice(),
            "screenshot_queue_paste_all" => self.screenshot_queue_paste_all.as_slice(),
            "quit" => self.quit.as_slice(),
            "quit_immediate" => self.quit_immediate.as_slice(),
            "quit_minimize" => self.quit_minimize.as_slice(),
            "open_explorer" => self.open_explorer.as_slice(),
            "convert_surface" => self.convert_surface.as_slice(),
            "convert_to_explorer" => self.convert_to_explorer.as_slice(),
            "new_window" => self.new_window.as_slice(),
            "pop_out_workspace" => self.pop_out_workspace.as_slice(),
            "move_workspace" => self.move_workspace.as_slice(),
            "move_workspace_here" => self.move_workspace_here.as_slice(),
            "new_display_window" => self.new_display_window.as_slice(),
            "display_windows" => self.display_windows.as_slice(),
            "close_active" => self.close_active.as_slice(),
            "next_tab" => self.next_tab.as_slice(),
            "prev_tab" => self.prev_tab.as_slice(),
            "find" => self.find.as_slice(),
            "copy" => self.copy.as_slice(),
            "copy_path" => self.copy_path.as_slice(),
            "cut" => self.cut.as_slice(),
            "select_all" => self.select_all.as_slice(),
            "enter_copy_mode" => self.enter_copy_mode.as_slice(),
            "viewer_prev" => self.viewer_prev.as_slice(),
            "viewer_next" => self.viewer_next.as_slice(),
            "refresh" => self.refresh.as_slice(),
            "explorer_refresh" => self.explorer_refresh.as_slice(),
            "explorer_go_up" => self.explorer_go_up.as_slice(),
            "explorer_back" => self.explorer_back.as_slice(),
            "explorer_forward" => self.explorer_forward.as_slice(),
            "explorer_focus_address" => self.explorer_focus_address.as_slice(),
            "explorer_toggle_preview" => self.explorer_toggle_preview.as_slice(),
            "explorer_toggle_hidden" => self.explorer_toggle_hidden.as_slice(),
            "explorer_properties" => self.explorer_properties.as_slice(),
            "explorer_new_folder" => self.explorer_new_folder.as_slice(),
            "explorer_new_file" => self.explorer_new_file.as_slice(),
            "explorer_rename" => self.explorer_rename.as_slice(),
            "explorer_trash" => self.explorer_trash.as_slice(),
            "explorer_undo" => self.explorer_undo.as_slice(),
            "explorer_redo" => self.explorer_redo.as_slice(),
            "paste" => self.paste.as_slice(),
            "page_undo" => self.page_undo.as_slice(),
            "page_redo" => self.page_redo.as_slice(),
            "zoom_in" => self.zoom_in.as_slice(),
            "zoom_out" => self.zoom_out.as_slice(),
            "zoom_reset" => self.zoom_reset.as_slice(),
            "rename_tab" => self.rename_tab.as_slice(),
            "rename_workspace" => self.rename_workspace.as_slice(),
            "rename_workspace_subtitle" => self.rename_workspace_subtitle.as_slice(),
            "toggle_command_palette" => self.toggle_command_palette.as_slice(),
            "apply_workspace_preset" => self.apply_workspace_preset.as_slice(),
            "apply_tab_preset" => self.apply_tab_preset.as_slice(),
            "apply_pane_preset" => self.apply_pane_preset.as_slice(),
            "minimize_window" => self.minimize_window.as_slice(),
            "maximize_window" => self.maximize_window.as_slice(),
            "close_window" => self.close_window.as_slice(),
            "code_area_apply" => self.code_area_apply.as_slice(),
            "code_area_cancel" => self.code_area_cancel.as_slice(),
            "explorer_cursor_up" => self.explorer_cursor_up.as_slice(),
            "explorer_extend_up" => self.explorer_extend_up.as_slice(),
            "explorer_cursor_down" => self.explorer_cursor_down.as_slice(),
            "explorer_extend_down" => self.explorer_extend_down.as_slice(),
            "explorer_cursor_left" => self.explorer_cursor_left.as_slice(),
            "explorer_extend_left" => self.explorer_extend_left.as_slice(),
            "explorer_cursor_right" => self.explorer_cursor_right.as_slice(),
            "explorer_extend_right" => self.explorer_extend_right.as_slice(),
            "explorer_cursor_home" => self.explorer_cursor_home.as_slice(),
            "explorer_extend_home" => self.explorer_extend_home.as_slice(),
            "explorer_cursor_end" => self.explorer_cursor_end.as_slice(),
            "explorer_extend_end" => self.explorer_extend_end.as_slice(),
            "explorer_cursor_page_up" => self.explorer_cursor_page_up.as_slice(),
            "explorer_extend_page_up" => self.explorer_extend_page_up.as_slice(),
            "explorer_cursor_page_down" => self.explorer_cursor_page_down.as_slice(),
            "explorer_extend_page_down" => self.explorer_extend_page_down.as_slice(),
            "explorer_open" => self.explorer_open.as_slice(),
            "explorer_clear_selection" => self.explorer_clear_selection.as_slice(),
            _ => return None,
        })
    }

    fn get_bindings_mut(&mut self, field_id: &str) -> Option<&mut Vec<String>> {
        if let Some(i) = super::SUB_EVENT_FIELDS
            .iter()
            .position(|id| *id == field_id)
        {
            return Some(&mut self.sub_events[i].combo);
        }
        Some(match field_id {
            "new_workspace" => &mut self.new_workspace,
            "new_tab" => &mut self.new_tab,
            "split_pane_vertical" => &mut self.split_pane_vertical,
            "split_pane_horizontal" => &mut self.split_pane_horizontal,
            "split_surface_vertical" => &mut self.split_surface_vertical,
            "split_surface_horizontal" => &mut self.split_surface_horizontal,
            "toggle_settings" => &mut self.toggle_settings,
            "toggle_notifications" => &mut self.toggle_notifications,
            "toggle_child_graph" => &mut self.toggle_child_graph,
            "toggle_workflow_list" => &mut self.toggle_workflow_list,
            "open_port_scanner" => &mut self.open_port_scanner,
            "open_remote_tool" => &mut self.open_remote_tool,
            "open_preset_window" => &mut self.open_preset_window,
            "open_tutorial" => &mut self.open_tutorial,
            "open_file_picker" => &mut self.open_file_picker,
            "close_pane" => &mut self.close_pane,
            "close_surface" => &mut self.close_surface,
            "close_workspace" => &mut self.close_workspace,
            "focus_pane_next" => &mut self.focus_pane_next,
            "focus_pane_prev" => &mut self.focus_pane_prev,
            "focus_surface_next" => &mut self.focus_surface_next,
            "focus_surface_prev" => &mut self.focus_surface_prev,
            "fullscreen_stage_exit" => &mut self.fullscreen_stage_exit,
            "toggle_left_sidebar" => &mut self.toggle_left_sidebar,
            "toggle_right_sidebar" => &mut self.toggle_right_sidebar,
            "toggle_top_bar" => &mut self.toggle_top_bar,
            "toggle_bottom_bar" => &mut self.toggle_bottom_bar,
            "toggle_categories_collapsed" => &mut self.toggle_categories_collapsed,
            "restore_closed" => &mut self.restore_closed,
            "screenshot_to_clipboard" => &mut self.screenshot_to_clipboard,
            "screenshot_queue_start" => &mut self.screenshot_queue_start,
            "screenshot_queue_paste_one" => &mut self.screenshot_queue_paste_one,
            "screenshot_queue_paste_all" => &mut self.screenshot_queue_paste_all,
            "quit" => &mut self.quit,
            "quit_immediate" => &mut self.quit_immediate,
            "quit_minimize" => &mut self.quit_minimize,
            "open_explorer" => &mut self.open_explorer,
            "convert_surface" => &mut self.convert_surface,
            "convert_to_explorer" => &mut self.convert_to_explorer,
            "new_window" => &mut self.new_window,
            "pop_out_workspace" => &mut self.pop_out_workspace,
            "move_workspace" => &mut self.move_workspace,
            "move_workspace_here" => &mut self.move_workspace_here,
            "new_display_window" => &mut self.new_display_window,
            "display_windows" => &mut self.display_windows,
            "close_active" => &mut self.close_active,
            "next_tab" => &mut self.next_tab,
            "prev_tab" => &mut self.prev_tab,
            "find" => &mut self.find,
            "copy" => &mut self.copy,
            "copy_path" => &mut self.copy_path,
            "cut" => &mut self.cut,
            "select_all" => &mut self.select_all,
            "enter_copy_mode" => &mut self.enter_copy_mode,
            "viewer_prev" => &mut self.viewer_prev,
            "viewer_next" => &mut self.viewer_next,
            "refresh" => &mut self.refresh,
            "explorer_refresh" => &mut self.explorer_refresh,
            "explorer_go_up" => &mut self.explorer_go_up,
            "explorer_back" => &mut self.explorer_back,
            "explorer_forward" => &mut self.explorer_forward,
            "explorer_focus_address" => &mut self.explorer_focus_address,
            "explorer_toggle_preview" => &mut self.explorer_toggle_preview,
            "explorer_toggle_hidden" => &mut self.explorer_toggle_hidden,
            "explorer_properties" => &mut self.explorer_properties,
            "explorer_new_folder" => &mut self.explorer_new_folder,
            "explorer_new_file" => &mut self.explorer_new_file,
            "explorer_rename" => &mut self.explorer_rename,
            "explorer_trash" => &mut self.explorer_trash,
            "explorer_undo" => &mut self.explorer_undo,
            "explorer_redo" => &mut self.explorer_redo,
            "paste" => &mut self.paste,
            "page_undo" => &mut self.page_undo,
            "page_redo" => &mut self.page_redo,
            "zoom_in" => &mut self.zoom_in,
            "zoom_out" => &mut self.zoom_out,
            "zoom_reset" => &mut self.zoom_reset,
            "rename_tab" => &mut self.rename_tab,
            "rename_workspace" => &mut self.rename_workspace,
            "rename_workspace_subtitle" => &mut self.rename_workspace_subtitle,
            "toggle_command_palette" => &mut self.toggle_command_palette,
            "apply_workspace_preset" => &mut self.apply_workspace_preset,
            "apply_tab_preset" => &mut self.apply_tab_preset,
            "apply_pane_preset" => &mut self.apply_pane_preset,
            "minimize_window" => &mut self.minimize_window,
            "maximize_window" => &mut self.maximize_window,
            "close_window" => &mut self.close_window,
            "code_area_apply" => &mut self.code_area_apply,
            "code_area_cancel" => &mut self.code_area_cancel,
            "explorer_cursor_up" => &mut self.explorer_cursor_up,
            "explorer_extend_up" => &mut self.explorer_extend_up,
            "explorer_cursor_down" => &mut self.explorer_cursor_down,
            "explorer_extend_down" => &mut self.explorer_extend_down,
            "explorer_cursor_left" => &mut self.explorer_cursor_left,
            "explorer_extend_left" => &mut self.explorer_extend_left,
            "explorer_cursor_right" => &mut self.explorer_cursor_right,
            "explorer_extend_right" => &mut self.explorer_extend_right,
            "explorer_cursor_home" => &mut self.explorer_cursor_home,
            "explorer_extend_home" => &mut self.explorer_extend_home,
            "explorer_cursor_end" => &mut self.explorer_cursor_end,
            "explorer_extend_end" => &mut self.explorer_extend_end,
            "explorer_cursor_page_up" => &mut self.explorer_cursor_page_up,
            "explorer_extend_page_up" => &mut self.explorer_extend_page_up,
            "explorer_cursor_page_down" => &mut self.explorer_cursor_page_down,
            "explorer_extend_page_down" => &mut self.explorer_extend_page_down,
            "explorer_open" => &mut self.explorer_open,
            "explorer_clear_selection" => &mut self.explorer_clear_selection,
            _ => return None,
        })
    }

    /// 편의: 첫 번째 바인딩을 반환. 없으면 빈 문자열 슬라이스.
    pub fn get_field(&self, field_id: &str) -> Option<&str> {
        self.get_bindings(field_id)
            .map(|v| v.first().map(|s| s.as_str()).unwrap_or(""))
    }

    /// 편의: 단일 값으로 덮어씀. 빈 문자열이면 바인딩 전체 제거.
    pub fn set_field(&mut self, field_id: &str, value: &str) -> bool {
        let Some(vec) = self.get_bindings_mut(field_id) else {
            return false;
        };
        vec.clear();
        if !value.is_empty() {
            vec.push(value.to_string());
        }
        true
    }

    pub fn clear_field(&mut self, field_id: &str) -> bool {
        let Some(vec) = self.get_bindings_mut(field_id) else {
            return false;
        };
        vec.clear();
        true
    }

    /// field의 바인딩 목록에 combo를 추가. 이미 있으면 추가하지 않고 false 반환.
    /// combo가 빈 문자열이면 false.
    pub fn add_binding(&mut self, field_id: &str, combo: String) -> bool {
        if combo.is_empty() {
            return false;
        }
        let Some(vec) = self.get_bindings_mut(field_id) else {
            return false;
        };
        if vec.iter().any(|b| b == &combo) {
            return false;
        }
        vec.push(combo);
        true
    }

    /// field의 idx 번째 바인딩을 제거.
    pub fn remove_binding(&mut self, field_id: &str, idx: usize) -> bool {
        let Some(vec) = self.get_bindings_mut(field_id) else {
            return false;
        };
        if idx >= vec.len() {
            return false;
        }
        vec.remove(idx);
        true
    }

    /// field의 idx 번째 바인딩을 combo로 교체. idx가 len()이면 새로 push.
    pub fn replace_binding_at(&mut self, field_id: &str, idx: usize, combo: String) -> bool {
        if combo.is_empty() {
            return false;
        }
        let Some(vec) = self.get_bindings_mut(field_id) else {
            return false;
        };
        if idx == vec.len() {
            // 이미 같은 combo가 있으면 중복 추가 금지
            if vec.iter().any(|b| b == &combo) {
                return false;
            }
            vec.push(combo);
            true
        } else if idx < vec.len() {
            vec[idx] = combo;
            true
        } else {
            false
        }
    }

    /// `combo`와 같은 값을 가진 **다른 필드**의 (field_id, idx)를 반환.
    /// 빈 조합은 항상 None. 자기 자신(field_id 일치)은 제외.
    pub fn find_conflict(&self, field_id: &str, combo: &str) -> Option<(&'static str, usize)> {
        if combo.is_empty() {
            return None;
        }
        if Self::conflict_scope(field_id) == Self::GENERAL_BINDING_FIELDS
            && let Some(found) = self.sub_conflict(field_id, combo)
        {
            return Some(found);
        }
        for (id, _label) in Self::conflict_scope(field_id) {
            if *id == field_id || Self::may_share_combo(id, field_id) {
                continue;
            }
            if let Some(bindings) = self.get_bindings(id)
                && let Some(idx) = bindings.iter().position(|b| b == combo)
            {
                return Some((id, idx));
            }
        }
        None
    }

    /// 기본값으로 채워진 필드에서 사용자 설정 필드와 충돌하는 바인딩을 제거한다.
    ///
    /// `existing_keys`: TOML에 실제로 존재했던 keybindings 키 목록.
    /// existing_keys에 없는 필드(= 기본값으로 채워진 필드)의 바인딩 중,
    /// 같은 충돌 범위의 다른 필드와 중복되는 것을 제거한다.
    pub fn remove_conflicts_from_defaults(&mut self, existing_keys: &HashSet<String>) {
        for scope in [
            Self::GENERAL_BINDING_FIELDS,
            Self::TEXT_FIELD_BINDING_FIELDS,
            Self::EXPLORER_LIST_BINDING_FIELDS,
        ] {
            self.remove_conflicts_in_scope(scope, existing_keys);
        }
    }

    fn remove_conflicts_in_scope(
        &mut self,
        scope: &[(&'static str, &'static str)],
        existing_keys: &HashSet<String>,
    ) {
        // 조합마다 그것을 쓰는 사용자 필드를 기억해 공유 허용 쌍이면 기본값을 지우지 않는다.
        let mut user_combos: Vec<(&'static str, String)> = Vec::new();
        for (field_id, _) in scope {
            if existing_keys.contains(*field_id)
                && let Some(bindings) = self.get_bindings(field_id)
            {
                for combo in bindings {
                    if !combo.is_empty() {
                        user_combos.push((field_id, combo.clone()));
                    }
                }
            }
        }

        for (field_id, _) in scope {
            if existing_keys.contains(*field_id) {
                continue;
            }
            let field_id: &'static str = field_id;
            let taken: HashSet<String> = user_combos
                .iter()
                .filter(|(owner, _)| !Self::may_share_combo(owner, field_id))
                .map(|(_, combo)| combo.clone())
                .collect();
            if let Some(vec) = self.get_bindings_mut(field_id) {
                let before = vec.len();
                vec.retain(|combo| !taken.contains(combo));
                let removed = before - vec.len();
                if removed > 0 {
                    tracing::info!(
                        "removed {removed} conflicting default binding(s) from '{field_id}'"
                    );
                }
            }
        }
    }

    /// script_id 에 바인딩된 combo (없으면 None). 관리 창이 표시에 사용.
    pub fn script_binding_combo(&self, script_id: &str) -> Option<&str> {
        self.script_bindings
            .iter()
            .find(|b| b.script_id == script_id)
            .map(|b| b.combo.as_str())
    }

    /// script_id 의 바인딩을 combo 로 설정(스크립트당 하나 — 기존 것 교체). 빈 combo 면 제거.
    pub fn set_script_binding(&mut self, script_id: &str, combo: String) {
        self.script_bindings.retain(|b| b.script_id != script_id);
        if !combo.is_empty() {
            self.script_bindings.push(super::ScriptBinding {
                script_id: script_id.to_string(),
                combo,
            });
        }
    }

    /// script_id 의 바인딩 제거. 관리 창의 스크립트 삭제 시 연결 해제에 사용. 있었으면 true.
    pub fn remove_script_binding(&mut self, script_id: &str) -> bool {
        let before = self.script_bindings.len();
        self.script_bindings.retain(|b| b.script_id != script_id);
        self.script_bindings.len() != before
    }

    fn sub_conflict(&self, field: &str, combo: &str) -> Option<(&'static str, usize)> {
        super::SUB_EVENT_FIELDS
            .into_iter()
            .zip(&self.sub_events)
            .filter(|(id, slot)| *id != field && slot.is_live())
            .find_map(|(id, slot)| {
                slot.combo
                    .iter()
                    .position(|c| super::parse::bindings_equivalent(c, combo))
                    .map(|i| (id, i))
            })
    }

    /// combo 가 이미 다른 고정 액션 또는 다른 스크립트에 쓰이는지 검사.
    /// 반환 = 충돌 대상 식별자(고정 필드 id 또는 `script:<id>`). `except_script_id` 는 제외(자기 자신 재바인딩 허용).
    pub fn combo_conflict(&self, combo: &str, except_script_id: Option<&str>) -> Option<String> {
        if combo.is_empty() {
            return None;
        }
        for (id, _label) in Self::GENERAL_BINDING_FIELDS {
            if let Some(bindings) = self.get_bindings(id)
                && bindings.iter().any(|b| b == combo)
            {
                return Some((*id).to_string());
            }
        }
        if let Some((id, _)) = self.sub_conflict("", combo) {
            return Some(id.to_owned());
        }
        for b in &self.script_bindings {
            if Some(b.script_id.as_str()) != except_script_id && b.combo == combo {
                return Some(format!("script:{}", b.script_id));
            }
        }
        None
    }

    /// field_id → 라벨 번역 키.
    pub fn label_key_for(field_id: &str) -> Option<&'static str> {
        Self::binding_fields()
            .find(|(id, _)| *id == field_id)
            .map(|(_, key)| *key)
    }

    // quick-switch 값은 raw 키 또는 개별 지정 콤보이므로 일반 Vec<String> 액션과 별도로 접근한다.

    /// 탭 quick-switch 슬롯 `idx`(0~9)의 raw 키. 범위 밖이면 None.
    pub fn tab_slot_key(&self, idx: usize) -> Option<&str> {
        self.tab_switch_slot_keys.get(idx).map(|s| s.as_str())
    }

    /// 탭 quick-switch 슬롯 `idx`(0~9)의 raw 키를 설정. 범위 밖이면 false.
    pub fn set_tab_slot_key(&mut self, idx: usize, key: &str) -> bool {
        match self.tab_switch_slot_keys.get_mut(idx) {
            Some(slot) => {
                *slot = key.to_string();
                true
            }
            None => false,
        }
    }

    /// 워크스페이스 quick-switch 슬롯 `idx`(0~8)의 raw 키. 범위 밖이면 None.
    pub fn workspace_slot_key(&self, idx: usize) -> Option<&str> {
        self.workspace_switch_slot_keys.get(idx).map(|s| s.as_str())
    }

    /// 워크스페이스 quick-switch 슬롯 `idx`(0~8)의 raw 키를 설정. 범위 밖이면 false.
    pub fn set_workspace_slot_key(&mut self, idx: usize, key: &str) -> bool {
        match self.workspace_switch_slot_keys.get_mut(idx) {
            Some(slot) => {
                *slot = key.to_string();
                true
            }
            None => false,
        }
    }

    /// 카테고리 quick-switch 슬롯 `idx`(0~9)의 raw 키. 범위 밖이면 None.
    pub fn category_slot_key(&self, idx: usize) -> Option<&str> {
        self.category_switch_slot_keys.get(idx).map(|s| s.as_str())
    }

    /// 카테고리 quick-switch 슬롯 `idx`(0~9)의 raw 키를 설정. 범위 밖이면 false.
    pub fn set_category_slot_key(&mut self, idx: usize, key: &str) -> bool {
        match self.category_switch_slot_keys.get_mut(idx) {
            Some(slot) => {
                *slot = key.to_string();
                true
            }
            None => false,
        }
    }

    /// 탭 quick-switch "다음/이전" raw 키.
    pub fn tab_next_key(&self) -> &str {
        &self.tab_switch_next_key
    }
    pub fn tab_prev_key(&self) -> &str {
        &self.tab_switch_prev_key
    }
    pub fn set_tab_next_key(&mut self, key: &str) {
        self.tab_switch_next_key = key.to_string();
    }
    pub fn set_tab_prev_key(&mut self, key: &str) {
        self.tab_switch_prev_key = key.to_string();
    }

    /// 워크스페이스 quick-switch "다음/이전" raw 키.
    pub fn workspace_next_key(&self) -> &str {
        &self.workspace_switch_next_key
    }
    pub fn workspace_prev_key(&self) -> &str {
        &self.workspace_switch_prev_key
    }
    pub fn set_workspace_next_key(&mut self, key: &str) {
        self.workspace_switch_next_key = key.to_string();
    }
    pub fn set_workspace_prev_key(&mut self, key: &str) {
        self.workspace_switch_prev_key = key.to_string();
    }

    /// 카테고리 quick-switch "다음/이전" raw 키.
    pub fn category_next_key(&self) -> &str {
        &self.category_switch_next_key
    }
    pub fn category_prev_key(&self) -> &str {
        &self.category_switch_prev_key
    }
    pub fn set_category_next_key(&mut self, key: &str) {
        self.category_switch_next_key = key.to_string();
    }
    pub fn set_category_prev_key(&mut self, key: &str) {
        self.category_switch_prev_key = key.to_string();
    }

    // 개별 지정에서 공통 modifier 방식으로 바꾸면 슬롯·다음·이전 값을 기본값으로 돌린다.
    // 각 슬롯에 설정한 전체 콤보에서 하나의 공통 modifier를 정하지 않는다.

    /// 탭 축 슬롯/다음/이전을 기본값으로 복원.
    pub fn reset_tab_switch_to_defaults(&mut self) {
        self.tab_switch_slot_keys = super::default_tab_slot_keys();
        self.tab_switch_next_key = super::default_tab_next_key();
        self.tab_switch_prev_key = super::default_tab_prev_key();
    }

    /// 워크스페이스 축 슬롯/다음/이전을 기본값으로 복원.
    pub fn reset_workspace_switch_to_defaults(&mut self) {
        self.workspace_switch_slot_keys = super::default_workspace_slot_keys();
        self.workspace_switch_next_key = super::default_workspace_next_key();
        self.workspace_switch_prev_key = super::default_workspace_prev_key();
    }

    /// 카테고리 축 슬롯/다음/이전을 기본값으로 복원.
    pub fn reset_category_switch_to_defaults(&mut self) {
        self.category_switch_slot_keys = super::default_category_slot_keys();
        self.category_switch_next_key = super::default_category_next_key();
        self.category_switch_prev_key = super::default_category_prev_key();
    }

    /// Format a binding string for display (e.g. "ctrl+shift+n" → "Ctrl+Shift+N").
    ///
    /// `general` 은 Alt/Option/Shift 토큰의 표시 스타일(`GeneralSettings::{alt,option,shift}_display_style`,
    /// `docs/design/policies/key-mapping.md` 참고) — [`Self::format_display_parts`] 참고.
    ///
    /// [`Self::format_display_parts`] 의 토큰을 `+` 로 join 한 단일 문자열.
    pub fn format_display(binding: &str, general: &GeneralSettings) -> String {
        Self::format_display_parts(binding, general).join("+")
    }

    /// 바인딩을 키캡별 표시 문자열로 반환한다. ctrl++의 마지막 +는 키이므로 표시 문자열을
    /// split('+')하지 않고 modifier 접두사를 차례로 읽는다. general의 스타일은 표시만 바꾸고 저장값은 유지한다.
    pub fn format_display_parts(binding: &str, general: &GeneralSettings) -> Vec<String> {
        if binding.is_empty() {
            return Vec::new();
        }

        let alt_text = match general.alt_display_style.as_str() {
            "cmd" => "Cmd",
            "symbol" => "⌘",
            _ => "Alt",
        };
        let option_text = Self::option_display_text(general);
        let (alt_text, option_text) =
            if cfg!(target_os = "macos") && general.mac_alt_key == "option" {
                (option_text, alt_text)
            } else {
                (alt_text, option_text)
            };
        let shift_text = match general.shift_display_style.as_str() {
            "symbol" => "⇧",
            _ => "Shift",
        };

        let mut parts: Vec<String> = Vec::new();
        let mut rest = binding;
        let (mut ctrl, mut shift, mut alt, mut extra) = (false, false, false, false);
        loop {
            let lower = rest.to_ascii_lowercase();
            if !ctrl && lower.starts_with("ctrl+") {
                ctrl = true;
                parts.push("Ctrl".into());
                rest = &rest[5..];
            } else if !shift && lower.starts_with("shift+") {
                shift = true;
                parts.push(shift_text.into());
                rest = &rest[6..];
            } else if !alt && lower.starts_with("alt+") {
                alt = true;
                parts.push(alt_text.into());
                rest = &rest[4..];
            } else if !extra && lower.starts_with("extra+") {
                extra = true;
                parts.push(option_text.into());
                rest = &rest[6..];
            } else {
                break;
            }
        }

        if !rest.is_empty() {
            parts.push(Self::format_key_display(rest));
        }

        parts
    }

    /// `extra` 토큰의 표시 문자열. macOS 는 표시 방식 설정(Option·⌥)을 따르고, 다른 OS 는 같은
    /// 위치의 키 이름(Windows `Win`, 그 밖 `Super`)을 쓴다. 표시 방식 설정은 macOS 에만 노출된다.
    pub fn option_display_text(general: &GeneralSettings) -> &'static str {
        if cfg!(target_os = "macos") {
            match general.option_display_style.as_str() {
                "symbol" => "⌥",
                _ => "Option",
            }
        } else if cfg!(target_os = "windows") {
            "Win"
        } else {
            "Super"
        }
    }

    /// modifier 를 뺀 키 이름 하나의 표시 문자열. `plus`·`minus`·`equals` 별칭은 기호로 바꾸고,
    /// 나머지는 첫 글자만 대문자로 바꾼다(`k` → `K`, `f11` → `F11`). 설정 화면과 보조키 도움말이 같이 쓴다.
    pub fn format_key_display(key: &str) -> String {
        match key.to_ascii_lowercase().as_str() {
            "plus" => "+".into(),
            "minus" => "-".into(),
            "equals" => "=".into(),
            _ => {
                let mut chars = key.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            }
        }
    }
}

/// 탭·workspace·카테고리 전환의 modifier·슬롯·다음/이전 값을 공통으로 다룬다.
/// 슬롯 수는 각 필드 타입과 같은 상수를 사용한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SwitchAxis {
    Tab,
    Workspace,
    Category,
}

impl SwitchAxis {
    /// 순회할 전환 종류 전체.
    pub const ALL: [SwitchAxis; 3] = [SwitchAxis::Tab, SwitchAxis::Workspace, SwitchAxis::Category];

    /// 이 축의 슬롯 개수.
    pub fn slot_count(self) -> usize {
        match self {
            SwitchAxis::Tab => super::TAB_SWITCH_SLOT_COUNT,
            SwitchAxis::Workspace => super::WORKSPACE_SWITCH_SLOT_COUNT,
            SwitchAxis::Category => super::CATEGORY_SWITCH_SLOT_COUNT,
        }
    }

    /// 이 축 modifier 필드의 id(`GENERAL_BINDING_FIELDS` 밖의 필드 이름).
    /// 위젯 salt·로그 등 "어느 축인가" 를 문자열로 남겨야 하는 자리가 쓴다.
    pub fn modifier_field_id(self) -> &'static str {
        match self {
            SwitchAxis::Tab => "tab_switch_modifier",
            SwitchAxis::Workspace => "workspace_switch_modifier",
            SwitchAxis::Category => "category_switch_modifier",
        }
    }

    /// 이 축 modifier 라벨의 번역 키.
    pub fn modifier_label_key(self) -> &'static str {
        match self {
            SwitchAxis::Tab => "settings.keybindings.tab_switch_modifier_label",
            SwitchAxis::Workspace => "settings.keybindings.workspace_switch_modifier_label",
            SwitchAxis::Category => "settings.keybindings.category_switch_modifier_label",
        }
    }

    /// 이 축 modifier 의 현재 값.
    pub fn modifier(self, kb: &KeybindingSettings) -> &str {
        match self {
            SwitchAxis::Tab => &kb.tab_switch_modifier,
            SwitchAxis::Workspace => &kb.workspace_switch_modifier,
            SwitchAxis::Category => &kb.category_switch_modifier,
        }
    }

    /// 이 축 modifier 를 설정한다.
    pub fn set_modifier(self, kb: &mut KeybindingSettings, value: &str) {
        let slot = match self {
            SwitchAxis::Tab => &mut kb.tab_switch_modifier,
            SwitchAxis::Workspace => &mut kb.workspace_switch_modifier,
            SwitchAxis::Category => &mut kb.category_switch_modifier,
        };
        *slot = value.to_string();
    }

    /// 이 축이 "개별 지정" 모드인지 — 그러면 슬롯 필드가 raw 키가 아니라 완전 콤보다.
    pub fn is_individual(self, kb: &KeybindingSettings) -> bool {
        self.modifier(kb) == KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER
    }

    /// 슬롯 `idx` 의 값. 범위 밖이면 `None`.
    pub fn slot(self, kb: &KeybindingSettings, idx: usize) -> Option<&str> {
        match self {
            SwitchAxis::Tab => kb.tab_slot_key(idx),
            SwitchAxis::Workspace => kb.workspace_slot_key(idx),
            SwitchAxis::Category => kb.category_slot_key(idx),
        }
    }

    /// 슬롯 `idx` 를 설정한다. 범위 밖이면 false.
    pub fn set_slot(self, kb: &mut KeybindingSettings, idx: usize, value: &str) -> bool {
        match self {
            SwitchAxis::Tab => kb.set_tab_slot_key(idx, value),
            SwitchAxis::Workspace => kb.set_workspace_slot_key(idx, value),
            SwitchAxis::Category => kb.set_category_slot_key(idx, value),
        }
    }

    /// 다음/이전 값.
    pub fn step(self, kb: &KeybindingSettings, step: SwitchStep) -> &str {
        match (self, step) {
            (SwitchAxis::Tab, SwitchStep::Next) => kb.tab_next_key(),
            (SwitchAxis::Tab, SwitchStep::Prev) => kb.tab_prev_key(),
            (SwitchAxis::Workspace, SwitchStep::Next) => kb.workspace_next_key(),
            (SwitchAxis::Workspace, SwitchStep::Prev) => kb.workspace_prev_key(),
            (SwitchAxis::Category, SwitchStep::Next) => kb.category_next_key(),
            (SwitchAxis::Category, SwitchStep::Prev) => kb.category_prev_key(),
        }
    }

    /// 다음/이전 값을 설정한다.
    pub fn set_step(self, kb: &mut KeybindingSettings, step: SwitchStep, value: &str) {
        match (self, step) {
            (SwitchAxis::Tab, SwitchStep::Next) => kb.set_tab_next_key(value),
            (SwitchAxis::Tab, SwitchStep::Prev) => kb.set_tab_prev_key(value),
            (SwitchAxis::Workspace, SwitchStep::Next) => kb.set_workspace_next_key(value),
            (SwitchAxis::Workspace, SwitchStep::Prev) => kb.set_workspace_prev_key(value),
            (SwitchAxis::Category, SwitchStep::Next) => kb.set_category_next_key(value),
            (SwitchAxis::Category, SwitchStep::Prev) => kb.set_category_prev_key(value),
        }
    }
}

/// quick-switch 축의 "다음/이전" 두 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SwitchStep {
    Next,
    Prev,
}

impl SwitchStep {
    /// 다음·이전 순회 목록.
    pub const ALL: [SwitchStep; 2] = [SwitchStep::Next, SwitchStep::Prev];
}

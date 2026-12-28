use serde::{Deserialize, Serialize};

/// 탭 전환의 필드 타입·기본값·slot_count가 공유하는 슬롯 수.
pub const TAB_SWITCH_SLOT_COUNT: usize = 10;
/// 워크스페이스 quick-switch 슬롯 수(0번 슬롯 없음 — 기존 정책).
pub const WORKSPACE_SWITCH_SLOT_COUNT: usize = 9;
/// 카테고리 quick-switch 슬롯 수(1~9 후 0 = 10번째).
pub const CATEGORY_SWITCH_SLOT_COUNT: usize = 10;
/// 윈도우 전환 슬롯 수. 사용자가 윈도우에 지정하는 번호 1~9와 같다.
pub const WINDOW_SWITCH_SLOT_COUNT: usize = 9;

/// 스크립트 ID에 연결할 단축키 하나. 고정 액션 목록과 별도로 저장한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptBinding {
    pub script_id: String,
    pub combo: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeybindingSettings {
    pub new_workspace: Vec<String>,
    pub new_tab: Vec<String>,
    pub split_pane_vertical: Vec<String>,
    pub split_pane_horizontal: Vec<String>,
    pub split_surface_vertical: Vec<String>,
    pub split_surface_horizontal: Vec<String>,
    pub toggle_settings: Vec<String>,
    pub toggle_notifications: Vec<String>,
    /// workflow 목록 popup 토글. 활성 workspace 스코프로 열린다.
    pub toggle_child_graph: Vec<String>,
    pub toggle_workflow_list: Vec<String>,
    // 도구 메뉴의 다섯 동작은 기본 단축키를 비워 두고 사용자가 지정한다.
    /// 포트 스캐너 popup 열기 (도구 메뉴).
    pub open_port_scanner: Vec<String>,
    /// 원격 도구 popup 열기 (도구 메뉴).
    pub open_remote_tool: Vec<String>,
    /// Preset 윈도우 열기 (도구 메뉴). **레이아웃 프리셋 적용(`apply_*_preset`)과 다르다** —
    /// 이쪽은 프리셋을 만들고 고치는 별도 winit 윈도우다.
    pub open_preset_window: Vec<String>,
    /// 튜토리얼 주제 popup 열기 (도구 메뉴).
    pub open_tutorial: Vec<String>,
    /// 계정 창을 연다. 이미 열려 있으면 앞으로 가져온다.
    pub open_accounts: Vec<String>,
    /// 파일 피커 popup 열기 (도구 메뉴).
    pub open_file_picker: Vec<String>,
    pub close_pane: Vec<String>,
    pub close_surface: Vec<String>,
    pub close_workspace: Vec<String>,
    pub focus_pane_next: Vec<String>,
    pub focus_pane_prev: Vec<String>,
    pub focus_surface_next: Vec<String>,
    pub focus_surface_prev: Vec<String>,
    /// Modifier **combo** for tab switch (number keys). 단일 토큰(`"ctrl"`) 또는
    /// 조합(`"ctrl+shift"`)을 허용한다 — 매칭은 `parse_binding` 기반 4축 조합으로 한다.
    pub tab_switch_modifier: String,
    /// Modifier **combo** for workspace switch (number keys). 단일 토큰 또는 조합.
    pub workspace_switch_modifier: String,
    /// 카테고리 전환 modifier. 필드가 없으면 default_category_switch_modifier를 사용한다.
    #[serde(default = "default_category_switch_modifier")]
    pub category_switch_modifier: String,
    /// explorer 드래그 중 누르고 있으면 기본 동작(같은 디스크 이동, 다른 디스크 복사)을 뒤집는
    /// modifier 조합. 필드가 없으면 default_explorer_drag_flip_modifier를 사용한다.
    #[serde(default = "default_explorer_drag_flip_modifier")]
    pub explorer_drag_flip_modifier: String,
    /// 전체화면 무대가 활성일 때만 검사하는 종료 키. 무대가 없으면 다른 Escape 동작을 가로채지 않는다.
    /// 필드가 없으면 default_fullscreen_stage_exit를 사용한다.
    #[serde(default = "default_fullscreen_stage_exit")]
    pub fullscreen_stage_exit: Vec<String>,
    /// 여러 줄 코드 입력칸(CodeArea)에 포커스가 있을 때만 검사하는 확정 키. 전역 단축키와 범위가 달라
    /// [`KeybindingSettings::TEXT_FIELD_BINDING_FIELDS`] 에 둔다.
    pub code_area_apply: Vec<String>,
    /// 여러 줄 코드 입력칸의 취소 키. 범위는 `code_area_apply` 와 같다.
    pub code_area_cancel: Vec<String>,
    // 탐색기 목록의 현재 항목 이동. 탐색기에 포커스가 있을 때만 검사하므로
    // [`KeybindingSettings::EXPLORER_LIST_BINDING_FIELDS`] 에 둔다.
    /// 탐색기 현재 항목을 위로 옮기고 그 항목만 고른다.
    pub explorer_cursor_up: Vec<String>,
    /// 탐색기 현재 항목을 아래로 옮기고 그 항목만 고른다.
    pub explorer_cursor_down: Vec<String>,
    /// 탐색기 현재 항목을 왼쪽로 옮기고 그 항목만 고른다.
    pub explorer_cursor_left: Vec<String>,
    /// 탐색기 현재 항목을 오른쪽로 옮기고 그 항목만 고른다.
    pub explorer_cursor_right: Vec<String>,
    /// 탐색기 현재 항목을 맨 앞로 옮기고 그 항목만 고른다.
    pub explorer_cursor_home: Vec<String>,
    /// 탐색기 현재 항목을 맨 끝로 옮기고 그 항목만 고른다.
    pub explorer_cursor_end: Vec<String>,
    /// 탐색기 현재 항목을 한 화면 위로 옮기고 그 항목만 고른다.
    pub explorer_cursor_page_up: Vec<String>,
    /// 탐색기 현재 항목을 한 화면 아래로 옮기고 그 항목만 고른다.
    pub explorer_cursor_page_down: Vec<String>,
    /// 탐색기 현재 항목을 위로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_up: Vec<String>,
    /// 탐색기 현재 항목을 아래로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_down: Vec<String>,
    /// 탐색기 현재 항목을 왼쪽로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_left: Vec<String>,
    /// 탐색기 현재 항목을 오른쪽로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_right: Vec<String>,
    /// 탐색기 현재 항목을 맨 앞로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_home: Vec<String>,
    /// 탐색기 현재 항목을 맨 끝로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_end: Vec<String>,
    /// 탐색기 현재 항목을 한 화면 위로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_page_up: Vec<String>,
    /// 탐색기 현재 항목을 한 화면 아래로 옮기며 기준 항목부터 선택을 넓힌다.
    pub explorer_extend_page_down: Vec<String>,
    /// 탐색기에서 하나만 고른 항목을 연다. 폴더는 그 폴더로 들어가고 파일은 연다.
    pub explorer_open: Vec<String>,
    /// 탐색기 선택을 모두 푼다.
    pub explorer_clear_selection: Vec<String>,
    /// 켜진 왼쪽 사이드바를 접거나 다시 연다(그 사이드바의 Collapse·다시 여는 탭과 같다). 설정의 `on`은 바꾸지 않고,
    /// 꺼진 사이드바에서는 아무것도 하지 않는다.
    pub toggle_left_sidebar: Vec<String>,
    /// 켜진 오른쪽 사이드바를 접거나 다시 연다. `toggle_left_sidebar`와 같은 규칙이다. 기본 키는 없다.
    pub toggle_right_sidebar: Vec<String>,
    /// 켜진 상단바를 접거나 다시 연다(바의 Collapse 항목·다시 여는 탭과 같다). 설정의 `on`은 바꾸지 않고, 꺼진
    /// 바에서는 아무것도 하지 않는다. 기본 키는 없다.
    pub toggle_top_bar: Vec<String>,
    /// 켜진 하단바를 접거나 다시 연다. `toggle_top_bar`와 같은 규칙이다.
    pub toggle_bottom_bar: Vec<String>,
    /// Collapse/expand all workspace categories at once (any expanded → collapse all,
    /// all collapsed → expand all). No-op when workspace categories are disabled.
    pub toggle_categories_collapsed: Vec<String>,
    /// Restore the most recently closed surface/tab/workspace.
    pub restore_closed: Vec<String>,
    /// Quit: follows close_behavior setting (ask/minimize/quit).
    pub quit: Vec<String>,
    /// Immediate quit: force exit, close everything.
    pub quit_immediate: Vec<String>,
    /// Minimize to background (park state).
    pub quit_minimize: Vec<String>,
    /// Open file Explorer tab.
    pub open_explorer: Vec<String>,
    /// Open Surface type convert popup.
    pub convert_surface: Vec<String>,
    /// Direct convert to Explorer.
    pub convert_to_explorer: Vec<String>,
    /// Open a new window.
    pub new_window: Vec<String>,
    pub pop_out_workspace: Vec<String>,
    pub move_workspace: Vec<String>,
    pub move_workspace_here: Vec<String>,
    pub new_display_window: Vec<String>,
    pub display_windows: Vec<String>,
    /// Close nearest: tab → pane → workspace.
    pub close_active: Vec<String>,
    /// Focus next tab in the current pane.
    pub next_tab: Vec<String>,
    /// Focus previous tab in the current pane.
    pub prev_tab: Vec<String>,
    /// Copy the screenshot image and its local file path to the local clipboard.
    #[serde(default = "default_screenshot_to_clipboard")]
    pub screenshot_to_clipboard: Vec<String>,
    #[serde(default)]
    pub screenshot_queue_start: Vec<String>,
    #[serde(default)]
    pub screenshot_queue_frozen: Vec<String>,
    #[serde(default)]
    pub screenshot_queue_paste_one: Vec<String>,
    #[serde(default)]
    pub screenshot_queue_paste_all: Vec<String>,
    /// Open terminal text search bar.
    pub find: Vec<String>,
    /// Copy the selection of the focused surface: terminal text, an egui Copy event, or the
    /// focused WebView page or HTML address input.
    pub copy: Vec<String>,
    /// Copy selected file paths as text (Explorer only).
    pub copy_path: Vec<String>,
    /// Cut selected Explorer files, or the selection of the focused WebView page or HTML address input.
    pub cut: Vec<String>,
    /// Select all Explorer files, or the focused WebView input or document, or the HTML address input.
    pub select_all: Vec<String>,
    /// 포커스된 surface 에 새로고침 요청 신호를 보낸다. 갱신 여부와 의미는 그 surface 의 처리자가 정한다.
    /// `explorer_refresh` 와 같은 조합을 써도 충돌로 보지 않는다([`KeybindingSettings::SHARED_COMBO_PAIRS`]).
    pub refresh: Vec<String>,
    pub viewer_next: Vec<String>,
    pub viewer_prev: Vec<String>,
    /// Reload the focused Explorer directory listing.
    pub explorer_refresh: Vec<String>,
    /// Navigate the focused Explorer to the parent directory.
    pub explorer_go_up: Vec<String>,
    /// Go back in the focused Explorer's navigation history.
    pub explorer_back: Vec<String>,
    /// Go forward in the focused Explorer's navigation history.
    pub explorer_forward: Vec<String>,
    /// Put the keyboard focus in the address bar of the focused Explorer or HTML viewer,
    /// with its text selected. The id keeps its original Explorer name for stored settings.
    pub explorer_focus_address: Vec<String>,
    /// Show or hide the preview panel of the focused Explorer.
    pub explorer_toggle_preview: Vec<String>,
    /// Show or hide hidden files (names starting with a dot) in the focused Explorer.
    pub explorer_toggle_hidden: Vec<String>,
    /// Open Properties for the focused Explorer's selection, or its folder when nothing is selected.
    pub explorer_properties: Vec<String>,
    /// Start naming a new folder at the top of the focused Explorer listing.
    pub explorer_new_folder: Vec<String>,
    /// Start naming a new empty file at the top of the focused Explorer listing.
    pub explorer_new_file: Vec<String>,
    /// Rename the single selected item of the focused Explorer.
    pub explorer_rename: Vec<String>,
    /// Move the selected items of the focused Explorer to the trash.
    pub explorer_trash: Vec<String>,
    /// Undo the latest copy or move in the focused Explorer's history.
    pub explorer_undo: Vec<String>,
    /// Redo the latest undone copy or move in the focused Explorer's history.
    pub explorer_redo: Vec<String>,
    /// Paste into the focused terminal, Explorer folder, WebView page or HTML address input.
    pub paste: Vec<String>,
    /// Undo the last text edit in the focused WebView page or HTML address input. Separate from
    /// Explorer file history. Keys the page engine already treats as undo still work when unbound.
    #[serde(default = "default_page_undo")]
    pub page_undo: Vec<String>,
    /// Redo the last undone text edit in the focused WebView page or HTML address input.
    #[serde(default = "default_page_redo")]
    pub page_redo: Vec<String>,
    /// Increase font size.
    pub zoom_in: Vec<String>,
    /// Decrease font size.
    pub zoom_out: Vec<String>,
    /// Reset font size.
    pub zoom_reset: Vec<String>,
    /// Open the rename dialog for the focused tab.
    pub rename_tab: Vec<String>,
    /// Open the name rename dialog for the active workspace.
    pub rename_workspace: Vec<String>,
    /// Open the subtitle rename dialog for the active workspace.
    pub rename_workspace_subtitle: Vec<String>,
    /// Toggle the command palette popup.
    pub toggle_command_palette: Vec<String>,
    /// Open the Apply workspace preset picker.
    pub apply_workspace_preset: Vec<String>,
    /// Open the Apply tab preset picker.
    pub apply_tab_preset: Vec<String>,
    /// Open the Apply pane preset picker.
    pub apply_pane_preset: Vec<String>,
    /// Enter vi-style keyboard copy mode in the focused terminal.
    pub enter_copy_mode: Vec<String>,
    /// Minimize the current window (CSD caption / native traffic light parity).
    pub minimize_window: Vec<String>,
    /// Toggle maximize/restore the current window (macOS: zoom).
    pub maximize_window: Vec<String>,
    /// Close the current window.
    pub close_window: Vec<String>,
    /// 사용자 스크립트↔단축키 동적 바인딩 (docs/features/lua-hooks/index.md#실행-격리--안전-장치). 고정 필드와 별개 표현.
    /// `#[serde(default)]` 로 기존 config 마이그레이션 안전(누락 시 빈 목록).
    #[serde(default)]
    pub script_bindings: Vec<ScriptBinding>,
    #[serde(default = "SubEventSlot::empty_set")]
    pub sub_events: [SubEventSlot; SUB_EVENT_SLOT_COUNT],
    /// 탭 전환 슬롯의 기본 raw 키는 1~9, 0이다. modifier는 실행 시 조합한다.
    /// 필드가 없으면 default_tab_slot_keys를 사용한다.
    #[serde(default = "default_tab_slot_keys")]
    pub tab_switch_slot_keys: [String; TAB_SWITCH_SLOT_COUNT],
    /// 워크스페이스 quick-switch 슬롯 1~9번의 raw 키(0번 슬롯 없음 — 기존 정책 유지).
    /// dispatch 시점에 `workspace_switch_modifier` 와 조합된다. 기본값 `["1".."9"]`.
    #[serde(default = "default_workspace_slot_keys")]
    pub workspace_switch_slot_keys: [String; WORKSPACE_SWITCH_SLOT_COUNT],
    /// 카테고리 quick-switch 슬롯 1~10번의 raw 키(1~9 후 0 = 10번째). dispatch 시점에
    /// `category_switch_modifier`(기본 `ctrl+shift`) 와 조합된다. folders 기능 on 일 때만
    /// 유효. 기본값 `["1".."9","0"]`.
    #[serde(default = "default_category_slot_keys")]
    pub category_switch_slot_keys: [String; CATEGORY_SWITCH_SLOT_COUNT],
    /// 탭 quick-switch "다음 탭" raw 키. 기본값 `"l"`(vim). `next_tab` 과 별개 필드.
    #[serde(default = "default_tab_next_key")]
    pub tab_switch_next_key: String,
    /// 탭 quick-switch "이전 탭" raw 키. 기본값 `"h"`(vim). `prev_tab` 과 별개 필드.
    #[serde(default = "default_tab_prev_key")]
    pub tab_switch_prev_key: String,
    /// 워크스페이스 quick-switch "다음" raw 키. 기본값 `"j"`(vim).
    #[serde(default = "default_workspace_next_key")]
    pub workspace_switch_next_key: String,
    /// 워크스페이스 quick-switch "이전" raw 키. 기본값 `"k"`(vim).
    #[serde(default = "default_workspace_prev_key")]
    pub workspace_switch_prev_key: String,
    /// 카테고리 다음 전환 키. 기본 j이며 modifier는 category_switch_modifier를 사용한다.
    #[serde(default = "default_category_next_key")]
    pub category_switch_next_key: String,
    /// 카테고리 quick-switch "이전 카테고리" raw 키. 기본값 `"k"`(vim).
    #[serde(default = "default_category_prev_key")]
    pub category_switch_prev_key: String,
    /// 일반 메인 윈도우 전환 modifier. 필드가 없으면 default_window_switch_modifier를 사용한다.
    #[serde(default = "default_window_switch_modifier")]
    pub window_switch_modifier: String,
    /// 윈도우 번호 1~9의 raw 키. 슬롯은 생성 순서가 아니라 사용자가 윈도우에 지정한 번호를 가리킨다.
    #[serde(default = "default_window_slot_keys")]
    pub window_switch_slot_keys: [String; WINDOW_SWITCH_SLOT_COUNT],
    /// 생성 순서로 다음 일반 메인 윈도우. 기본값 `"]"`.
    #[serde(default = "default_window_next_key")]
    pub window_switch_next_key: String,
    /// 생성 순서로 이전 일반 메인 윈도우. 기본값 `"["`.
    #[serde(default = "default_window_prev_key")]
    pub window_switch_prev_key: String,
}

/// 누락된 탭 슬롯 필드에 사용할 1~9, 0 기본값.
fn default_tab_slot_keys() -> [String; TAB_SWITCH_SLOT_COUNT] {
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"].map(String::from)
}

/// 워크스페이스 quick-switch 슬롯 raw 키 기본값 `["1".."9"]`(0번 슬롯 없음).
fn default_workspace_slot_keys() -> [String; WORKSPACE_SWITCH_SLOT_COUNT] {
    ["1", "2", "3", "4", "5", "6", "7", "8", "9"].map(String::from)
}

/// 카테고리 quick-switch 슬롯 raw 키 기본값 `["1".."9","0"]`(1~9 후 0 = 10번째).
fn default_category_slot_keys() -> [String; CATEGORY_SWITCH_SLOT_COUNT] {
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"].map(String::from)
}

/// 탭 quick-switch "다음 탭" 기본 키 `"l"`(vim).
fn default_tab_next_key() -> String {
    "l".to_string()
}

/// 탭 quick-switch "이전 탭" 기본 키 `"h"`(vim).
fn default_tab_prev_key() -> String {
    "h".to_string()
}

/// 워크스페이스 quick-switch "다음" 기본 키 `"j"`(vim).
fn default_workspace_next_key() -> String {
    "j".to_string()
}

/// 워크스페이스 quick-switch "이전" 기본 키 `"k"`(vim).
fn default_workspace_prev_key() -> String {
    "k".to_string()
}

/// 카테고리 quick-switch "다음 카테고리" 기본 키 `"j"`(vim).
fn default_category_next_key() -> String {
    "j".to_string()
}

/// 카테고리 quick-switch "이전 카테고리" 기본 키 `"k"`(vim).
fn default_category_prev_key() -> String {
    "k".to_string()
}

/// 누락된 윈도우 전환 modifier의 기본값. macOS에서는 Control+Command다.
fn default_window_switch_modifier() -> String {
    "ctrl+alt".to_string()
}

/// 누락된 윈도우 번호 키의 기본값 `["1".."9"]`.
fn default_window_slot_keys() -> [String; WINDOW_SWITCH_SLOT_COUNT] {
    ["1", "2", "3", "4", "5", "6", "7", "8", "9"].map(String::from)
}

/// 누락된 "다음 윈도우" 키의 기본값.
fn default_window_next_key() -> String {
    "]".to_string()
}

/// 누락된 "이전 윈도우" 키의 기본값.
fn default_window_prev_key() -> String {
    "[".to_string()
}

/// 누락된 카테고리 modifier의 기본값. 저장 토큰 ctrl+shift를 사용한다.
fn default_category_switch_modifier() -> String {
    "ctrl+shift".to_string()
}

/// 누락된 드래그 반전 modifier의 기본값. 키 위치가 아니라 각 OS 파일 관리자의 복사 키를 따른다
/// (macOS Option, 그 밖의 OS Ctrl). 저장된 `extra` 은 다른 OS 에서 Win·Super 드래그로 동작한다.
pub(crate) fn default_explorer_drag_flip_modifier() -> String {
    if cfg!(target_os = "macos") {
        "extra".to_string()
    } else {
        "ctrl".to_string()
    }
}

/// 설정 화면의 드래그 반전 modifier 선택지(저장 토큰). 이 OS 의 단일 modifier 를 기본값 먼저,
/// 나머지는 조합 정렬 순서로 둔다(macOS Option · Command · Control · Shift, 그 밖의 OS
/// Ctrl · Alt · Win/Super · Shift). 설정 파일에 목록 밖의 조합(`alt+shift` 등)이 있으면 끝에 더해 그 값이
/// 보이고 유지되게 한다.
pub fn explorer_drag_flip_modifier_options(current: &str) -> Vec<String> {
    let default = default_explorer_drag_flip_modifier();
    let mut out = vec![default.clone()];
    out.extend(
        parse::all_modifier_combos()
            .into_iter()
            .filter(|c| c.size() == 1)
            .map(|c| c.name())
            .filter(|name| *name != default),
    );
    if !current.is_empty() && !out.iter().any(|name| name == current) {
        out.push(current.to_string());
    }
    out
}

/// 설정 화면의 탭·워크스페이스·카테고리·윈도우 전환 수식키 선택지(저장 토큰). 조합 정렬 순서의 수식키
/// 조합, 설정 파일에만 있는 목록 밖 값(있으면), 마지막에 개별 지정 순이다. 목록 밖 값을 덧붙여야
/// 그 값이 보이고 다른 항목을 고르기 전까지 유지된다.
pub fn quick_switch_modifier_options(current: &str) -> Vec<String> {
    let mut out: Vec<String> = parse::all_modifier_combos()
        .into_iter()
        .map(|c| c.name())
        .collect();
    if current != KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER
        && !out.iter().any(|name| name == current)
    {
        out.push(current.to_string());
    }
    out.push(KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER.to_string());
    out
}

/// 누락된 화면 캡처 바인딩의 기본값. 네 프리셋이 같은 조합을 사용한다.
fn default_screenshot_to_clipboard() -> Vec<String> {
    vec!["ctrl+alt+s".to_string()]
}

/// 누락된 페이지 실행 취소 바인딩의 기본값. macOS에서 `alt`는 Cmd다.
fn default_page_undo() -> Vec<String> {
    vec!["ctrl+z".to_string(), "alt+z".to_string()]
}

/// 누락된 페이지 다시 실행 바인딩의 기본값.
fn default_page_redo() -> Vec<String> {
    vec![
        "ctrl+shift+z".to_string(),
        "ctrl+y".to_string(),
        "alt+shift+z".to_string(),
    ]
}

/// 누락된 전체화면 무대 종료 바인딩의 기본값.
fn default_fullscreen_stage_exit() -> Vec<String> {
    vec!["escape".to_string()]
}

impl KeybindingSettings {
    /// 슬롯별 완전한 단축키를 쓰는 개별 지정 모드의 저장값.
    /// ctrl/alt/extra/shift 조합으로 파싱되지 않아 규칙 기반 모드와 구분된다.
    pub const INDIVIDUAL_SWITCH_MODIFIER: &'static str = "individual";
}

impl Default for KeybindingSettings {
    fn default() -> Self {
        Self::preset_tasty()
    }
}

pub mod crud;
pub mod key_token;
pub use key_token::{
    SUB_EVENT_FIELDS, SUB_EVENT_SLOT_COUNT, SubEventAction, SubEventSlot, parse_key_token,
};
mod double_tap;
/// 텍스트로 넣은 바인딩에 붙이는 OS 안내 — OS 가 먼저 받는 조합과 OS 키 이름 표기.
pub mod os_keys;
/// 바인딩 문자열 파서와 modifier 조합 — 이 크레이트가 저장하는 값의 해석 규칙.
pub mod parse;
mod presets;

#[cfg(test)]
#[path = "keybindings/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "keybindings/tests/main_window_switch_tests.rs"]
mod main_window_switch_tests;

#[cfg(test)]
#[path = "keybindings/tests/explorer_list_tests.rs"]
mod explorer_list_tests;

/// 적용한 설정만 반영한다. 설정 창의 편집 중인 값은 입력에 영향을 주지 않는다.
static ALT_USES_OPTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn apply_mac_alt_key(settings: &crate::GeneralSettings) {
    ALT_USES_OPTION.store(
        settings.mac_alt_key == "option",
        std::sync::atomic::Ordering::Relaxed,
    );
}
pub fn alt_uses_command(macos: bool) -> bool {
    macos && !ALT_USES_OPTION.load(std::sync::atomic::Ordering::Relaxed)
}

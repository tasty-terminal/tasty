//! Window-local shortcut visibility. Never change the settings shared with main windows.
use crate::settings::KeybindingSettings;
use std::borrow::Cow;

/// 이 창에서 쓰지 못하는 단축키를 가르는 창 종류. 기본값은 윈도우 전환 목록을 받기 전의 메인 창이다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WindowKeys {
    pub(crate) display: bool,
    /// 일반 메인 윈도우 전환에 참가하는가. 디스플레이·플러그인 창은 아니다.
    pub(crate) window_switch: bool,
}

impl crate::state::MainViewState {
    pub(crate) fn window_keys(&self) -> WindowKeys {
        WindowKeys {
            display: self.display_window,
            window_switch: self.window_switch.roster.is_some(),
        }
    }
}

pub(crate) fn action_available_in(display: bool, id: &str) -> bool {
    !display
        || !(matches!(
            id,
            "new_workspace"
                | "apply_workspace_preset"
                | "pop_out_workspace"
                | "toggle_left_sidebar"
                | "toggle_right_sidebar"
                | "toggle_top_bar"
                | "toggle_bottom_bar"
                | "toggle_categories_collapsed"
        ) || id.starts_with("workspace_switch_")
            || id.starts_with("category_switch_")
            || id.starts_with("window_switch_"))
}

pub(crate) fn bindings(keys: WindowKeys, kb: &KeybindingSettings) -> Cow<'_, KeybindingSettings> {
    if !keys.display && keys.window_switch {
        return Cow::Borrowed(kb);
    }
    let mut filtered = kb.clone();
    filtered.window_switch_modifier.clear();
    filtered.window_switch_next_key.clear();
    filtered.window_switch_prev_key.clear();
    filtered.window_switch_slot_keys.fill(String::new());
    if !keys.display {
        return Cow::Owned(filtered);
    }
    filtered.sub_events = tasty_settings::keybindings::SubEventSlot::empty_set();
    for &(id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        if !action_available_in(true, id) {
            filtered.clear_field(id);
        }
    }
    filtered.workspace_switch_modifier.clear();
    filtered.category_switch_modifier.clear();
    filtered.workspace_switch_next_key.clear();
    filtered.workspace_switch_prev_key.clear();
    filtered.category_switch_next_key.clear();
    filtered.category_switch_prev_key.clear();
    filtered.workspace_switch_slot_keys.fill(String::new());
    filtered.category_switch_slot_keys.fill(String::new());
    Cow::Owned(filtered)
}

#[test]
fn display_keeps_tab_switch_and_main_bindings_intact() {
    let kb = KeybindingSettings::preset_tasty();
    let filtered = bindings(
        WindowKeys {
            display: true,
            window_switch: false,
        },
        &kb,
    );
    assert!(filtered.get_bindings("new_workspace").unwrap().is_empty());
    assert!(!kb.get_bindings("new_workspace").unwrap().is_empty());
    assert_eq!(kb.tab_switch_slot_keys, filtered.tab_switch_slot_keys);
    assert!(
        filtered
            .workspace_switch_slot_keys
            .iter()
            .all(String::is_empty)
    );
    assert!(action_available_in(true, "rename_workspace"));
}

/// 플러그인 창(메인 역할이지만 전환에 참가하지 않음)은 윈도우 축만 잃는다.
#[test]
fn main_window_switch_keys_are_dropped_where_the_window_does_not_take_part() {
    let kb = KeybindingSettings::preset_tasty();
    let main = WindowKeys {
        display: false,
        window_switch: true,
    };
    assert_eq!(bindings(main, &kb).as_ref(), &kb);
    for display in [false, true] {
        let filtered = bindings(
            WindowKeys {
                display,
                window_switch: false,
            },
            &kb,
        );
        assert_eq!(filtered.window_switch_modifier, "");
        assert_eq!(filtered.window_next_key(), "");
        assert_eq!(filtered.window_prev_key(), "");
        assert!(
            filtered
                .window_switch_slot_keys
                .iter()
                .all(String::is_empty)
        );
        assert_eq!(filtered.workspace_switch_modifier.is_empty(), display);
        assert_eq!(filtered.tab_switch_modifier, kb.tab_switch_modifier);
    }
}
pub(crate) mod pins;

pub(crate) type DisplayRow =
    tasty_ui_widgets::DisplayRow<crate::runtime::journaling::layout_stream::DisplayId>;

#[derive(Default)]
pub(crate) struct DisplayList {
    pub rows: Vec<DisplayRow>,
    pub menu: DisplayMenu,
    pub pending: Option<crate::app::display::Request>,
    pub delete: Option<crate::runtime::journaling::layout_stream::DisplayId>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum DisplayMenuAction {
    Link(Option<crate::app::engine_registry::WindowAttachment>),
    Pin(u32, Option<pins::Stage>),
}
#[derive(Default)]
pub(crate) struct DisplayMenu {
    pub candidates: Vec<(crate::app::engine_registry::WindowAttachment, String)>,
    pub attached: bool,
    pub pinned: std::collections::HashSet<u32>,
    pub action: Option<DisplayMenuAction>,
    pub title: String,
}

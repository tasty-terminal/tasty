//! Window-local shortcut visibility. Never change the settings shared with main windows.
use crate::settings::KeybindingSettings;
use std::borrow::Cow;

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
            || id.starts_with("category_switch_"))
}

pub(crate) fn bindings(display: bool, kb: &KeybindingSettings) -> Cow<'_, KeybindingSettings> {
    if !display {
        return Cow::Borrowed(kb);
    }
    let mut filtered = kb.clone();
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
    let filtered = bindings(true, &kb);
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

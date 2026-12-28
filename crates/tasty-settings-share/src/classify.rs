//! 저장하는 설정 필드의 분류표. 새 필드가 생기면 이 시험이 실패해 내보낼지 정하게 된다.

use std::collections::BTreeSet;

use tasty_account_doc::SectionKind;
use tasty_settings::{KeybindingSettings, Settings};

use crate::import::leaves;

/// 섹션에 담는 필드. 경로가 표의 이름이거나 그 아래면 그 섹션의 값이다.
const EXPORTED: &[(&str, SectionKind)] = &[
    ("general.language", SectionKind::Language),
    ("general.mac_alt_key", SectionKind::Keybindings),
    ("general", SectionKind::General),
    ("terminal_input.rules", SectionKind::TerminalInput),
    ("appearance.theme", SectionKind::Theme),
    ("appearance.theme_base", SectionKind::Theme),
    ("appearance.theme_overrides", SectionKind::Theme),
    ("appearance.theme_is_light", SectionKind::Theme),
    ("appearance", SectionKind::Appearance),
    ("notification", SectionKind::Notification),
    ("accessibility", SectionKind::Accessibility),
    ("overlay", SectionKind::Overlay),
    ("modifier_hint.enabled", SectionKind::ModifierHint),
    ("remote_attach", SectionKind::RemoteAttach),
    ("bars", SectionKind::Bars),
    ("task_pipeline", SectionKind::TaskPipeline),
    ("anomaly_detection", SectionKind::AnomalyDetection),
    ("child_graph", SectionKind::ChildGraph),
    ("performance.targeted_pty_polling", SectionKind::Performance),
    ("plugin_settings", SectionKind::PluginSettings),
];

/// 내보내지 않는 필드와 이유.
const KEPT: &[(&str, &str)] = &[
    ("general.shell", "path on this device"),
    (
        "general.link_handlers",
        "programs and workspaces on this device",
    ),
    ("general.startup_command", "command for this device"),
    (
        "general.allow_clipboard_read",
        "security choice of this device",
    ),
    ("general.explorer_view_mode", "last state, not a choice"),
    (
        "remote_attach.yield_first",
        "occupancy choice of this device",
    ),
    (
        "remote_attach.allow_local_layout",
        "occupancy choice of this device",
    ),
    ("terminal_input.initialized_defaults", "install history"),
    (
        "appearance.default_font.custom_font_path",
        "path on this device",
    ),
    (
        "appearance.terminal_font.custom_font_path",
        "path on this device",
    ),
    ("modifier_hint.pos", "place in a window of this device"),
    ("modifier_hint.size", "place in a window of this device"),
    ("performance.scrollback_disk_swap", "tuned to this device"),
    ("performance.scrollback_disk_lines", "tuned to this device"),
    ("performance.output_redraw_fps", "tuned to this device"),
    ("performance.input_redraw_fps", "tuned to this device"),
    ("keybindings.script_bindings", "scripts of this device"),
    (
        "keybindings.window_switch_modifier",
        "no place in the shared document",
    ),
    (
        "keybindings.window_switch_slot_keys",
        "no place in the shared document",
    ),
    (
        "keybindings.window_switch_next_key",
        "no place in the shared document",
    ),
    (
        "keybindings.window_switch_prev_key",
        "no place in the shared document",
    ),
    ("memory", "tuned to this device"),
    ("remote_transfer", "folder on this device"),
    ("webhook", "security choice of this device"),
    ("agent", "budget of this device"),
    ("network", "role and device lists of this device"),
    ("scripts", "scripts of this device"),
];

/// 단축키 섹션에서 동작 목록이 아닌 필드.
const KEYBINDING_PARTS: &[&str] = &[
    "tab_switch_modifier",
    "workspace_switch_modifier",
    "category_switch_modifier",
    "explorer_drag_flip_modifier",
    "sub_events",
    "tab_switch_slot_keys",
    "workspace_switch_slot_keys",
    "category_switch_slot_keys",
    "tab_switch_next_key",
    "tab_switch_prev_key",
    "workspace_switch_next_key",
    "workspace_switch_prev_key",
    "category_switch_next_key",
    "category_switch_prev_key",
];

fn under(path: &str, name: &str) -> bool {
    path.strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

fn is_classified(path: &str) -> bool {
    if KEPT.iter().any(|(name, _)| under(path, name)) {
        return true;
    }
    if let Some(field) = path.strip_prefix("keybindings.") {
        return KEYBINDING_PARTS.contains(&field)
            || KeybindingSettings::binding_fields().any(|(id, _)| *id == field);
    }
    // `general`처럼 넓은 이름은 최상위 필드가 새로 생긴 것만 잡는다. 그 안의 새 필드는 섹션 변환이 구조체를
    // `..` 없이 분해하므로 컴파일이 멈춘다.
    EXPORTED.iter().any(|(name, _)| under(path, name))
}

#[test]
fn every_stored_field_is_classified() {
    let paths = leaves(&Settings::default(), "");
    assert!(paths.len() > 200, "only {} fields", paths.len());
    let missing: Vec<_> = paths.keys().filter(|path| !is_classified(path)).collect();
    assert!(missing.is_empty(), "not classified: {missing:?}");
}

#[test]
fn an_unknown_field_is_reported() {
    assert!(!is_classified("new_group.value"));
    assert!(!is_classified("keybindings.new_action"));
    assert!(!is_classified("performance.new_limit"));
    assert!(is_classified("performance.output_redraw_fps"));
}

/// 직렬화에 나오지 않는 필드(`None`, 빈 맵)까지 최상위 필드를 모두 본다.
#[test]
fn every_top_level_field_is_classified() {
    let Settings {
        terminal_input: _,
        general: _,
        appearance: _,
        notification: _,
        keybindings: _,
        performance: _,
        memory: _,
        accessibility: _,
        overlay: _,
        modifier_hint: _,
        remote_transfer: _,
        remote_attach: _,
        network: _,
        bars: _,
        webhook: _,
        task_pipeline: _,
        agent: _,
        anomaly_detection: _,
        child_graph: _,
        plugin_settings: _,
        scripts: _,
        // 저장하지 않는 실행 중 상태.
        origin: _,
        file_observation: _,
    } = Settings::default();
}

#[test]
fn every_desktop_section_has_fields() {
    let mut sections: BTreeSet<&str> = EXPORTED.iter().map(|(_, kind)| kind.name()).collect();
    sections.insert(SectionKind::Keybindings.name());
    let desktop = SectionKind::ALL
        .iter()
        .filter(|kind| kind.readers().includes(tasty_account_doc::Platform::Linux))
        .map(|kind| kind.name())
        .collect();
    assert_eq!(sections, desktop);
}

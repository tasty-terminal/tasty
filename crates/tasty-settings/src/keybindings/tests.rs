//! `keybindings` 단위 테스트.

use super::*;
use crate::general::GeneralSettings;
use std::collections::HashSet;

#[test]
fn preset_by_name_matches_preset_tasty() {
    let by_name = KeybindingSettings::preset_by_name("Tasty").unwrap();
    let direct = KeybindingSettings::preset_tasty();
    for (id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        assert_eq!(
            by_name.get_bindings(id),
            direct.get_bindings(id),
            "field {id} mismatch"
        );
    }
    assert!(KeybindingSettings::preset_by_name("Unknown").is_none());
}

#[test]
fn preset_by_name_matches_preset_mac() {
    let by_name = KeybindingSettings::preset_by_name("Mac").unwrap();
    let direct = KeybindingSettings::preset_mac();
    for (id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        assert_eq!(
            by_name.get_bindings(id),
            direct.get_bindings(id),
            "field {id} mismatch"
        );
    }
}

#[test]
fn preset_by_name_matches_preset_windows() {
    let by_name = KeybindingSettings::preset_by_name("Windows").unwrap();
    let direct = KeybindingSettings::preset_windows();
    for (id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        assert_eq!(
            by_name.get_bindings(id),
            direct.get_bindings(id),
            "field {id} mismatch"
        );
    }
}

#[test]
fn preset_by_name_matches_preset_linux() {
    let by_name = KeybindingSettings::preset_by_name("Linux").unwrap();
    let direct = KeybindingSettings::preset_linux();
    for (id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        assert_eq!(
            by_name.get_bindings(id),
            direct.get_bindings(id),
            "field {id} mismatch"
        );
    }
}

#[test]
fn preset_names_lists_all_four() {
    let names = KeybindingSettings::preset_names();
    assert_eq!(names, &["Tasty", "Mac", "Windows", "Linux"]);
}

/// 각 프리셋 내부에 바인딩 충돌이 없는지 검증.
#[test]
fn no_conflicts_within_presets() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        for (id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
            if let Some(bindings) = kb.get_bindings(id) {
                for combo in bindings {
                    if combo.is_empty() {
                        continue;
                    }
                    let conflict = kb.find_conflict(id, combo);
                    assert_eq!(
                        conflict, None,
                        "preset '{name}': field '{id}' combo '{combo}' conflicts with {:?}",
                        conflict
                    );
                }
            }
        }
    }
}

/// Tasty 프리셋의 종료 키는 macOS에만 있고, 그 키는 프리셋의 다른 필드와 겹치지 않는다.
#[test]
fn the_tasty_preset_quits_with_command_q_only_on_macos() {
    use super::presets::tasty_preset_quit;
    assert_eq!(tasty_preset_quit(true), ["alt+q"]);
    assert!(tasty_preset_quit(false).is_empty());
    let kb = KeybindingSettings::preset_tasty();
    assert_eq!(kb.quit, tasty_preset_quit(cfg!(target_os = "macos")));
    assert_eq!(kb.find_conflict("quit", "alt+q"), None);
}

#[test]
fn find_conflict_detects_duplicate_across_fields() {
    let kb = KeybindingSettings::preset_tasty();
    assert_eq!(
        kb.find_conflict("toggle_settings", "ctrl+shift+w"),
        Some(("close_pane", 0))
    );
}

#[test]
fn find_conflict_ignores_self() {
    let kb = KeybindingSettings::preset_tasty();
    assert_eq!(kb.find_conflict("close_pane", "ctrl+shift+w"), None);
}

#[test]
fn find_conflict_empty_combo_is_none() {
    let kb = KeybindingSettings::preset_tasty();
    assert_eq!(kb.find_conflict("close_pane", ""), None);
}

#[test]
fn set_and_get_field_roundtrip() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert!(kb.set_field("new_tab", "alt+x"));
    assert_eq!(kb.get_field("new_tab"), Some("alt+x"));
    assert!(kb.clear_field("new_tab"));
    assert_eq!(kb.get_field("new_tab"), Some(""));
}

#[test]
fn add_remove_binding_roundtrip() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert!(kb.clear_field("copy"));
    assert!(kb.add_binding("copy", "ctrl+c".into()));
    assert!(kb.add_binding("copy", "ctrl+shift+c".into()));
    // 중복 추가는 실패.
    assert!(!kb.add_binding("copy", "ctrl+c".into()));
    assert_eq!(
        kb.get_bindings("copy"),
        Some(&["ctrl+c".to_string(), "ctrl+shift+c".to_string()][..])
    );
    assert!(kb.remove_binding("copy", 0));
    assert_eq!(
        kb.get_bindings("copy"),
        Some(&["ctrl+shift+c".to_string()][..])
    );
    // 범위 밖 idx는 실패.
    assert!(!kb.remove_binding("copy", 5));
}

#[test]
fn add_binding_rejects_empty() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert!(!kb.add_binding("new_tab", String::new()));
}

#[test]
fn set_field_unknown_returns_false() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert!(!kb.set_field("nonexistent", "ctrl+x"));
    assert_eq!(kb.get_field("nonexistent"), None);
}

#[test]
fn general_binding_fields_count() {
    assert_eq!(KeybindingSettings::GENERAL_BINDING_FIELDS.len(), 87);
}

#[test]
fn all_general_fields_have_getters_and_setters() {
    let mut kb = KeybindingSettings::preset_tasty();
    for (id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        assert!(
            kb.get_bindings(id).is_some(),
            "get_bindings missing for {id}"
        );
        assert!(kb.set_field(id, "x"), "set_field missing for {id}");
        assert_eq!(kb.get_field(id), Some("x"));
    }
}

#[test]
fn label_key_for_returns_correct_key() {
    assert_eq!(
        KeybindingSettings::label_key_for("close_pane"),
        Some("settings.keybindings.close_pane_label")
    );
    assert_eq!(
        KeybindingSettings::label_key_for("copy"),
        Some("settings.keybindings.copy_label")
    );
    assert_eq!(KeybindingSettings::label_key_for("nonexistent"), None);
}

/// 바인딩은 문자열 배열이어야 하며 단일 문자열은 거절한다.
#[test]
fn single_string_keybinding_rejected() {
    let toml_str = r#"new_tab = "alt+x""#;
    let result: Result<KeybindingSettings, _> = toml::from_str(toml_str);
    assert!(
        result.is_err(),
        "single string should be rejected, got: {:?}",
        result
    );
}

// ── format_display: `+` 구분자/키 충돌 해소 ───────────────────────

#[test]
fn format_display_basic() {
    assert_eq!(
        KeybindingSettings::format_display("ctrl+shift+n", &GeneralSettings::default()),
        "Ctrl+Shift+N"
    );
}

#[test]
fn format_display_ctrl_plus_key() {
    // "ctrl++"는 Ctrl + `+` 키. 표시상 "Ctrl++"여야 한다.
    assert_eq!(
        KeybindingSettings::format_display("ctrl++", &GeneralSettings::default()),
        "Ctrl++"
    );
}

#[test]
fn format_display_symbol_aliases() {
    let general = GeneralSettings::default();
    assert_eq!(
        KeybindingSettings::format_display("ctrl+plus", &general),
        "Ctrl++"
    );
    assert_eq!(
        KeybindingSettings::format_display("ctrl+minus", &general),
        "Ctrl+-"
    );
    assert_eq!(
        KeybindingSettings::format_display("ctrl+equals", &general),
        "Ctrl+="
    );
}

#[test]
fn format_key_display_maps_aliases_and_capitalises() {
    assert_eq!(KeybindingSettings::format_key_display("plus"), "+");
    assert_eq!(KeybindingSettings::format_key_display("Minus"), "-");
    assert_eq!(KeybindingSettings::format_key_display("equals"), "=");
    assert_eq!(KeybindingSettings::format_key_display("+"), "+");
    assert_eq!(KeybindingSettings::format_key_display("k"), "K");
    assert_eq!(KeybindingSettings::format_key_display("f11"), "F11");
    assert_eq!(KeybindingSettings::format_key_display(""), "");
}

#[test]
fn format_display_empty_and_minus() {
    let general = GeneralSettings::default();
    assert_eq!(KeybindingSettings::format_display("", &general), "");
    assert_eq!(
        KeybindingSettings::format_display("ctrl+-", &general),
        "Ctrl+-"
    );
    assert_eq!(
        KeybindingSettings::format_display("ctrl+=", &general),
        "Ctrl+="
    );
}

#[test]
fn format_display_parts_tokenizes() {
    let general = GeneralSettings::default();
    assert_eq!(
        KeybindingSettings::format_display_parts("alt+n", &general),
        vec!["Alt", "N"]
    );
    assert_eq!(
        KeybindingSettings::format_display_parts("ctrl+shift+v", &general),
        vec!["Ctrl", "Shift", "V"]
    );
}

#[test]
fn format_display_parts_plus_key_not_split() {
    // "ctrl++"는 Ctrl + `+`키 — 키캡 2개 [Ctrl][+] 로 분해되어야 한다.
    let general = GeneralSettings::default();
    assert_eq!(
        KeybindingSettings::format_display_parts("ctrl++", &general),
        vec!["Ctrl", "+"]
    );
    assert_eq!(
        KeybindingSettings::format_display_parts("ctrl+plus", &general),
        vec!["Ctrl", "+"]
    );
}

#[test]
fn format_display_parts_empty() {
    assert!(KeybindingSettings::format_display_parts("", &GeneralSettings::default()).is_empty());
}

// ── format_display: macOS 표시 스타일 (alt/extra/shift) ───────────────

#[test]
fn format_display_mac_alt_cmd_style() {
    let general = GeneralSettings {
        alt_display_style: "cmd".to_string(),
        ..GeneralSettings::default()
    };
    assert_eq!(
        KeybindingSettings::format_display("alt+n", &general),
        "Cmd+N"
    );
}

#[test]
fn format_display_mac_alt_symbol_style() {
    let general = GeneralSettings {
        alt_display_style: "symbol".to_string(),
        ..GeneralSettings::default()
    };
    assert_eq!(KeybindingSettings::format_display("alt+n", &general), "⌘+N");
}

#[test]
fn format_display_mac_option_symbol_style() {
    let general = GeneralSettings {
        option_display_style: "symbol".to_string(),
        ..GeneralSettings::default()
    };
    // 표시 방식 설정은 macOS 에만 적용된다. 다른 OS 는 같은 위치의 키 이름을 쓴다.
    assert_eq!(
        KeybindingSettings::format_display("extra+n", &general),
        format!("{}+N", option_word("⌥"))
    );
}

/// macOS 에서는 `mac` 을, Windows 는 `Win`, 그 밖의 OS 는 `Super` 를 돌려준다.
fn option_word(mac: &str) -> String {
    if cfg!(target_os = "macos") {
        mac.to_string()
    } else if cfg!(target_os = "windows") {
        "Win".to_string()
    } else {
        "Super".to_string()
    }
}

#[test]
fn format_display_names_the_option_position_key_of_this_os() {
    assert_eq!(
        KeybindingSettings::format_display_parts("extra+k", &GeneralSettings::default()),
        vec![option_word("Option"), "K".to_string()]
    );
}

#[test]
fn format_display_mac_shift_symbol_style() {
    let general = GeneralSettings {
        shift_display_style: "symbol".to_string(),
        ..GeneralSettings::default()
    };
    assert_eq!(
        KeybindingSettings::format_display("shift+n", &general),
        "⇧+N"
    );
}

#[test]
fn format_display_parts_mac_symbol_styles() {
    let general = GeneralSettings {
        alt_display_style: "symbol".to_string(),
        option_display_style: "symbol".to_string(),
        shift_display_style: "symbol".to_string(),
        ..GeneralSettings::default()
    };
    assert_eq!(
        KeybindingSettings::format_display_parts("alt+shift+n", &general),
        vec!["⌘", "⇧", "N"]
    );
}

#[test]
fn format_display_default_style_is_plain_text() {
    // 기본값은 기존 사용자 경험을 그대로 유지해야 한다 (마이그레이션 시 표시 불변).
    let general = GeneralSettings::default();
    assert_eq!(general.alt_display_style, "alt");
    assert_eq!(general.option_display_style, "option");
    assert_eq!(general.shift_display_style, "shift");
    assert_eq!(
        KeybindingSettings::format_display("alt+extra+shift+n", &general),
        format!("Alt+{}+Shift+N", option_word("Option"))
    );
}

/// TOML에 일부 필드만 있고 나머지가 누락된 경우,
/// 누락된 필드가 preset_tasty() 기본값을 따르는지 확인.
#[test]
fn missing_fields_fall_back_to_preset_not_empty() {
    let toml = r#"new_workspace = ["alt+n"]"#;
    let kb: KeybindingSettings = toml::from_str(toml).unwrap();
    let preset = KeybindingSettings::preset_tasty();

    for (field_id, _label) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        let deserialized = kb.get_bindings(field_id).unwrap();
        let expected = preset.get_bindings(field_id).unwrap();
        assert_eq!(
            deserialized, expected,
            "필드 '{field_id}'가 누락 시 preset 기본값이 아닌 빈 값이 됨"
        );
    }
}

/// 사용자가 설정한 바인딩과 충돌하는 기본값 바인딩이 제거되는지 확인.
#[test]
fn remove_conflicts_from_defaults_strips_conflicting_combos() {
    // 사용자가 지정한 new_tab의 ctrl+-가 zoom_out 기본값보다 우선한다.
    let toml = r#"new_tab = ["ctrl+-"]"#;
    let mut kb: KeybindingSettings = toml::from_str(toml).unwrap();
    let existing_keys: HashSet<String> = ["new_tab".to_string()].into_iter().collect();
    kb.remove_conflicts_from_defaults(&existing_keys);

    // new_tab은 사용자 설정이므로 그대로
    assert_eq!(kb.new_tab, vec!["ctrl+-".to_string()]);
    // zoom_out에서 "ctrl+-"가 제거되고 "alt+-"만 남아야 함
    assert!(
        !kb.zoom_out.contains(&"ctrl+-".to_string()),
        "기본값 필드에서 사용자 바인딩과 충돌하는 combo가 제거되지 않음"
    );
    assert!(
        kb.zoom_out.contains(&"alt+-".to_string()),
        "충돌하지 않는 combo까지 제거됨"
    );
}

#[test]
fn script_binding_set_get_remove() {
    let mut kb = KeybindingSettings::default();
    assert!(kb.script_binding_combo("script-0").is_none());
    kb.set_script_binding("script-0", "ctrl+alt+r".to_string());
    assert_eq!(kb.script_binding_combo("script-0"), Some("ctrl+alt+r"));
    // 같은 script_id 재설정은 교체(중복 누적 안 함).
    kb.set_script_binding("script-0", "ctrl+alt+t".to_string());
    assert_eq!(kb.script_binding_combo("script-0"), Some("ctrl+alt+t"));
    assert_eq!(kb.script_bindings.len(), 1);
    // 빈 combo 는 제거.
    kb.set_script_binding("script-0", String::new());
    assert!(kb.script_binding_combo("script-0").is_none());
    // remove.
    kb.set_script_binding("script-1", "ctrl+alt+y".to_string());
    assert!(kb.remove_script_binding("script-1"));
    assert!(!kb.remove_script_binding("script-1"));
}

#[test]
fn combo_conflict_detects_fixed_and_script() {
    let mut kb = KeybindingSettings::default();
    // 고정 액션(new_tab)의 combo 를 잡아 충돌 확인.
    let taken = kb
        .new_tab
        .first()
        .cloned()
        .unwrap_or_else(|| "ctrl+t".to_string());
    assert!(kb.combo_conflict(&taken, None).is_some());
    // 스크립트끼리 충돌.
    kb.set_script_binding("script-0", "ctrl+alt+9".to_string());
    assert_eq!(
        kb.combo_conflict("ctrl+alt+9", None).as_deref(),
        Some("script:script-0")
    );
    // 자기 자신 재바인딩은 충돌 아님(except).
    assert!(kb.combo_conflict("ctrl+alt+9", Some("script-0")).is_none());
    // 미사용 combo 는 충돌 없음.
    assert!(kb.combo_conflict("ctrl+alt+0", None).is_none());
}

#[test]
fn script_bindings_serde_default_when_absent() {
    // script_bindings 키 없는 기존 config 조각 → 빈 목록.
    let kb: KeybindingSettings = toml::from_str("new_tab = [\"ctrl+t\"]").unwrap();
    assert!(kb.script_bindings.is_empty());
}

#[test]
fn preset_tasty_has_vim_style_quick_switch_defaults() {
    let kb = KeybindingSettings::preset_tasty();
    assert_eq!(
        kb.tab_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]
    );
    assert_eq!(
        kb.workspace_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
    );
    assert_eq!(kb.tab_switch_next_key, "l");
    assert_eq!(kb.tab_switch_prev_key, "h");
    assert_eq!(kb.workspace_switch_next_key, "j");
    assert_eq!(kb.workspace_switch_prev_key, "k");
    // 무변경 확인: next_tab/prev_tab 는 quick-switch 와 별개로 빈 채 유지.
    assert!(kb.next_tab.is_empty());
    assert!(kb.prev_tab.is_empty());
}

#[test]
fn missing_new_fields_in_toml_falls_back_to_defaults() {
    // 신규 필드가 없는 구버전 TOML 문자열을 역직렬화 → 필드별 default fn 으로 복원.
    let toml_str = "tab_switch_modifier = \"ctrl\"\nworkspace_switch_modifier = \"alt\"\n";
    let kb: KeybindingSettings = toml::from_str(toml_str).unwrap();
    assert_eq!(
        kb.tab_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]
    );
    assert_eq!(
        kb.workspace_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
    );
    assert_eq!(kb.tab_switch_next_key, "l");
    assert_eq!(kb.tab_switch_prev_key, "h");
    assert_eq!(kb.workspace_switch_next_key, "j");
    assert_eq!(kb.workspace_switch_prev_key, "k");
}

/// 모든 프리셋이 quick-switch 기본값을 동일하게 갖는지(공통 vim 키 적용) 확인.
#[test]
fn all_presets_share_quick_switch_defaults() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        assert_eq!(
            kb.tab_switch_slot_keys,
            ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
            "preset '{name}' tab slot keys"
        );
        assert_eq!(
            kb.workspace_switch_slot_keys,
            ["1", "2", "3", "4", "5", "6", "7", "8", "9"],
            "preset '{name}' workspace slot keys"
        );
        assert_eq!(kb.tab_switch_next_key, "l", "preset '{name}' tab next");
        assert_eq!(kb.tab_switch_prev_key, "h", "preset '{name}' tab prev");
        assert_eq!(
            kb.workspace_switch_next_key, "j",
            "preset '{name}' workspace next"
        );
        assert_eq!(
            kb.workspace_switch_prev_key, "k",
            "preset '{name}' workspace prev"
        );
        assert_eq!(
            kb.category_switch_slot_keys,
            ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
            "preset '{name}' category slot keys"
        );
    }
}

/// 4 프리셋 전부 축별 modifier 기본값이 탭=ctrl / 워크스페이스=alt / 카테고리=ctrl+shift.
#[test]
fn all_presets_share_switch_modifier_defaults() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        assert_eq!(
            kb.tab_switch_modifier, "ctrl",
            "preset '{name}' tab modifier"
        );
        assert_eq!(
            kb.workspace_switch_modifier, "alt",
            "preset '{name}' workspace modifier"
        );
        assert_eq!(
            kb.category_switch_modifier, "ctrl+shift",
            "preset '{name}' category modifier"
        );
    }
}

/// 구 config(카테고리 modifier 필드 없음) 로드 시 serde default 로 `"ctrl+shift"` 채워짐.
/// 마이그레이션이 아니라 로드가 깨지지 않게만 하는 단순 default.
#[test]
fn missing_category_modifier_falls_back_to_ctrl_shift() {
    let toml_str = "tab_switch_modifier = \"ctrl\"\nworkspace_switch_modifier = \"alt\"\n";
    let kb: KeybindingSettings = toml::from_str(toml_str).unwrap();
    assert_eq!(kb.category_switch_modifier, "ctrl+shift");
}

/// index 기반 slot/raw-key accessor round-trip.
#[test]
fn quick_switch_accessors_roundtrip() {
    let mut kb = KeybindingSettings::preset_tasty();

    // 슬롯 getter 기본값.
    assert_eq!(kb.tab_slot_key(0), Some("1"));
    assert_eq!(kb.tab_slot_key(9), Some("0"));
    assert_eq!(kb.tab_slot_key(10), None); // 범위 밖
    assert_eq!(kb.workspace_slot_key(8), Some("9"));
    assert_eq!(kb.workspace_slot_key(9), None); // 0번 슬롯 없음

    // 슬롯 setter.
    assert!(kb.set_tab_slot_key(4, "q"));
    assert_eq!(kb.tab_slot_key(4), Some("q"));
    assert!(!kb.set_tab_slot_key(10, "q")); // 범위 밖 → false
    assert!(kb.set_workspace_slot_key(0, "z"));
    assert_eq!(kb.workspace_slot_key(0), Some("z"));
    assert!(!kb.set_workspace_slot_key(9, "z"));

    // next/prev getter·setter.
    assert_eq!(kb.tab_next_key(), "l");
    assert_eq!(kb.tab_prev_key(), "h");
    assert_eq!(kb.workspace_next_key(), "j");
    assert_eq!(kb.workspace_prev_key(), "k");
    kb.set_tab_next_key("n");
    kb.set_tab_prev_key("p");
    kb.set_workspace_next_key("d");
    kb.set_workspace_prev_key("u");
    assert_eq!(kb.tab_next_key(), "n");
    assert_eq!(kb.tab_prev_key(), "p");
    assert_eq!(kb.workspace_next_key(), "d");
    assert_eq!(kb.workspace_prev_key(), "u");
}

/// 직렬화 → 역직렬화 후 quick-switch 필드가 보존되는지(round-trip).
#[test]
fn quick_switch_fields_serde_roundtrip() {
    let mut kb = KeybindingSettings::preset_tasty();
    kb.set_tab_slot_key(0, "q");
    kb.set_workspace_slot_key(0, "z");
    kb.set_tab_next_key("n");
    kb.set_workspace_prev_key("u");

    let serialized = toml::to_string(&kb).unwrap();
    let restored: KeybindingSettings = toml::from_str(&serialized).unwrap();

    assert_eq!(restored.tab_switch_slot_keys, kb.tab_switch_slot_keys);
    assert_eq!(
        restored.workspace_switch_slot_keys,
        kb.workspace_switch_slot_keys
    );
    assert_eq!(restored.tab_switch_next_key, "n");
    assert_eq!(restored.tab_switch_prev_key, kb.tab_switch_prev_key);
    assert_eq!(
        restored.workspace_switch_next_key,
        kb.workspace_switch_next_key
    );
    assert_eq!(restored.workspace_switch_prev_key, "u");
}

/// 신규 필드를 GENERAL_BINDING_FIELDS 에 넣지 않았음을 회귀 방지로 고정.
#[test]
fn quick_switch_fields_not_in_general_bindings() {
    for id in [
        "tab_switch_slot_keys",
        "workspace_switch_slot_keys",
        "tab_switch_next_key",
        "tab_switch_prev_key",
        "workspace_switch_next_key",
        "workspace_switch_prev_key",
        "category_switch_next_key",
        "category_switch_prev_key",
        "window_switch_slot_keys",
        "window_switch_next_key",
        "window_switch_prev_key",
    ] {
        assert!(
            KeybindingSettings::GENERAL_BINDING_FIELDS
                .iter()
                .all(|(fid, _)| *fid != id),
            "{id} 는 콤보가 아닌 raw 키이므로 GENERAL_BINDING_FIELDS 에 없어야 함"
        );
    }
}

/// 네 프리셋의 카테고리 다음·이전 기본값을 확인한다.
#[test]
fn all_presets_share_category_next_prev_defaults() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        assert_eq!(kb.category_switch_next_key, "j", "preset '{name}' cat next");
        assert_eq!(kb.category_switch_prev_key, "k", "preset '{name}' cat prev");
    }
}

/// 구 config(카테고리 next/prev 필드 없음) 로드 시 default fn 으로 복원.
#[test]
fn missing_category_next_prev_falls_back_to_defaults() {
    let toml_str = "tab_switch_modifier = \"ctrl\"\nworkspace_switch_modifier = \"alt\"\n";
    let kb: KeybindingSettings = toml::from_str(toml_str).unwrap();
    assert_eq!(kb.category_switch_next_key, "j");
    assert_eq!(kb.category_switch_prev_key, "k");
}

/// 카테고리 next/prev accessor round-trip.
#[test]
fn category_next_prev_accessors_roundtrip() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert_eq!(kb.category_next_key(), "j");
    assert_eq!(kb.category_prev_key(), "k");
    kb.set_category_next_key("u");
    kb.set_category_prev_key("p");
    assert_eq!(kb.category_next_key(), "u");
    assert_eq!(kb.category_prev_key(), "p");
}

/// 카테고리 next/prev 직렬화 round-trip.
#[test]
fn category_next_prev_serde_roundtrip() {
    let mut kb = KeybindingSettings::preset_tasty();
    kb.set_category_next_key("u");
    kb.set_category_prev_key("p");
    let serialized = toml::to_string(&kb).unwrap();
    let restored: KeybindingSettings = toml::from_str(&serialized).unwrap();
    assert_eq!(restored.category_switch_next_key, "u");
    assert_eq!(restored.category_switch_prev_key, "p");
}

/// 기존 설정을 읽을 수 있도록 개별 지정 모드의 저장 문자열을 유지한다.
/// modifier 파서에서 거절되는지는 parse 모듈의 시험이 확인한다.
#[test]
fn individual_switch_modifier_sentinel_value() {
    assert_eq!(KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER, "individual");
}

/// 프리셋은 개별 지정 모드가 아닌 공통 modifier 방식을 사용한다.
#[test]
fn presets_never_default_to_individual_modifier() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        for modifier in [
            &kb.tab_switch_modifier,
            &kb.workspace_switch_modifier,
            &kb.category_switch_modifier,
            &kb.window_switch_modifier,
        ] {
            assert_ne!(
                modifier.as_str(),
                KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER,
                "preset '{name}' 축 modifier 가 개별 지정 sentinel 이면 안 됨"
            );
        }
    }
}

/// 개별 지정에서 공통 modifier 방식으로 바꿀 때 기본 키를 복원한다.
#[test]
fn reset_to_defaults_restores_each_axis_independently() {
    let mut kb = KeybindingSettings::preset_tasty();
    kb.set_tab_slot_key(0, "ctrl+alt+q");
    kb.set_tab_next_key("shift+f5");
    kb.set_workspace_slot_key(0, "ctrl+shift+z");
    kb.set_category_next_key("alt+ctrl+p");

    kb.reset_tab_switch_to_defaults();
    assert_eq!(
        kb.tab_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]
    );
    assert_eq!(kb.tab_next_key(), "l");
    assert_eq!(kb.tab_prev_key(), "h");
    // 워크스페이스/카테고리는 아직 손대지 않았으니 그대로.
    assert_eq!(kb.workspace_slot_key(0), Some("ctrl+shift+z"));
    assert_eq!(kb.category_next_key(), "alt+ctrl+p");

    kb.reset_workspace_switch_to_defaults();
    assert_eq!(
        kb.workspace_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
    );
    assert_eq!(kb.category_next_key(), "alt+ctrl+p"); // 카테고리는 여전히 그대로.

    kb.reset_category_switch_to_defaults();
    assert_eq!(kb.category_next_key(), "j");
    assert_eq!(kb.category_prev_key(), "k");
    assert_eq!(
        kb.category_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]
    );
}

/// 카테고리 다음·이전 조합이 네 프리셋의 일반 액션과 충돌하지 않는지 확인한다.
#[test]
fn category_next_prev_defaults_do_not_conflict_with_presets() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        let next_combo = format!(
            "{}+{}",
            kb.category_switch_modifier, kb.category_switch_next_key
        );
        let prev_combo = format!(
            "{}+{}",
            kb.category_switch_modifier, kb.category_switch_prev_key
        );
        assert_eq!(
            kb.find_conflict("", &next_combo),
            None,
            "preset '{name}': category next combo '{next_combo}' 충돌"
        );
        assert_eq!(
            kb.find_conflict("", &prev_combo),
            None,
            "preset '{name}': category prev combo '{prev_combo}' 충돌"
        );
    }
}

// ── 전체화면 무대 종료 (fullscreen_stage_exit) ─────────────────────

/// 네 프리셋 모두 Escape로 전체화면 무대를 종료한다.
#[test]
fn every_preset_binds_fullscreen_exit_to_escape() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        assert_eq!(
            kb.fullscreen_stage_exit,
            vec!["escape".to_string()],
            "preset '{name}' 의 fullscreen_stage_exit 기본값이 escape 가 아니다"
        );
    }
}

/// 읽기·쓰기 매핑을 모두 확인한다. 각각 충돌 검사와 설정 편집에 필요하다.
#[test]
fn fullscreen_stage_exit_has_both_crud_directions() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert_eq!(
        kb.get_bindings("fullscreen_stage_exit"),
        Some(&vec!["escape".to_string()][..]),
        "id → slice 매핑이 없다 — 충돌 검사가 이 바인딩을 못 본다"
    );
    assert!(
        kb.set_field("fullscreen_stage_exit", "ctrl+alt+q"),
        "id → &mut 매핑이 없다 — 설정 UI 녹화가 값을 쓸 수 없다"
    );
    assert_eq!(kb.get_field("fullscreen_stage_exit"), Some("ctrl+alt+q"));
    assert_eq!(
        KeybindingSettings::label_key_for("fullscreen_stage_exit"),
        Some("settings.keybindings.fullscreen_stage_exit_label"),
        "GENERAL_BINDING_FIELDS 에 없다 — 설정 UI·충돌 검사 순회에서 통째로 빠진다"
    );
}

/// 충돌 검사가 이 필드를 **양방향으로** 본다 — 이 필드에 남의 combo 를 넣어도,
/// 남의 필드에 이 필드의 combo 를 넣어도 충돌로 잡혀야 한다.
#[test]
fn fullscreen_stage_exit_participates_in_conflict_detection() {
    let mut kb = KeybindingSettings::preset_tasty();
    let new_tab = kb.new_tab.first().cloned().expect("new_tab 기본값");
    assert_eq!(
        kb.find_conflict("fullscreen_stage_exit", &new_tab),
        Some(("new_tab", 0)),
        "이 필드에 다른 액션의 combo 를 넣었는데 충돌로 잡히지 않았다"
    );
    kb.fullscreen_stage_exit = vec!["ctrl+alt+q".to_string()];
    assert_eq!(
        kb.find_conflict("new_tab", "ctrl+alt+q"),
        Some(("fullscreen_stage_exit", 0)),
        "다른 액션이 이 필드의 combo 를 가져갔는데 충돌로 잡히지 않았다"
    );
}

/// 필드가 누락되면 전용 기본 함수의 바인딩을 사용한다.
#[test]
fn missing_fullscreen_stage_exit_falls_back_to_escape() {
    let toml_str = r#"new_tab = ["ctrl+t"]"#;
    let kb: KeybindingSettings = toml::from_str(toml_str).unwrap();
    assert_eq!(kb.fullscreen_stage_exit, vec!["escape".to_string()]);
}

/// 사용자가 의도적으로 비운 빈 vec 은 **그대로 보존**된다(기본값으로 되살아나지
/// 않는다). 탈출 수단은 무대 셸의 종료 버튼이 담당한다.
#[test]
fn empty_fullscreen_stage_exit_is_preserved() {
    let toml_str = r#"
new_tab = ["ctrl+t"]
fullscreen_stage_exit = []
"#;
    let kb: KeybindingSettings = toml::from_str(toml_str).unwrap();
    assert!(kb.fullscreen_stage_exit.is_empty());
}

/// 직렬화한 문자열 배열 필드에서 일반 콤보 목록을 얻는다. 새 필드도 자동으로 포함한다.
/// raw 슬롯 배열과 ScriptBinding 배열은 제외한다. 기본값이 빈 배열인 일반 콤보도 포함해야 한다.
fn combo_field_ids(kb: &KeybindingSettings) -> Vec<String> {
    const NOT_COMBO_FIELDS: &[&str] = &[
        "tab_switch_slot_keys",
        "workspace_switch_slot_keys",
        "category_switch_slot_keys",
        "window_switch_slot_keys",
        "script_bindings",
        "sub_events",
    ];
    let value = toml::Value::try_from(kb).expect("KeybindingSettings 직렬화");
    let table = value.as_table().expect("최상위는 테이블");
    table
        .iter()
        .filter(|(k, _)| !NOT_COMBO_FIELDS.contains(&k.as_str()))
        .filter(|(_, v)| {
            v.as_array()
                .is_some_and(|a| a.iter().all(|item| item.is_str()))
        })
        .map(|(k, _)| k.clone())
        .collect()
}

/// 일반 콤보 필드가 목록에서 빠지면 키 전달·충돌 검사가 놓치므로 전부 등록됐는지 확인한다.
#[test]
fn every_combo_field_is_in_the_sot() {
    let kb = KeybindingSettings::preset_tasty();
    let missing: Vec<String> = combo_field_ids(&kb)
        .into_iter()
        .filter(|id| KeybindingSettings::binding_fields().all(|(fid, _)| fid != id))
        .collect();
    assert!(
        missing.is_empty(),
        "콤보 필드인데 GENERAL_BINDING_FIELDS·TEXT_FIELD_BINDING_FIELDS 어디에도 없다: {missing:?}"
    );
}

/// TOML에 명시한 사용자 바인딩이 충돌하는 기본 바인딩보다 우선한다.
#[test]
fn a_user_combo_beats_the_sidebar_default() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert_eq!(kb.toggle_left_sidebar, vec!["ctrl+shift+b".to_string()]);
    kb.new_tab = vec!["ctrl+shift+b".to_string()];

    let existing: HashSet<String> = ["new_tab".to_string()].into_iter().collect();
    kb.remove_conflicts_from_defaults(&existing);

    assert!(
        kb.toggle_left_sidebar.is_empty(),
        "사용자가 적은 ctrl+shift+b 가 이겨야 한다: {:?}",
        kb.toggle_left_sidebar
    );
    assert_eq!(kb.new_tab, vec!["ctrl+shift+b".to_string()]);
}

/// 네 프리셋에서 `toggle_left_sidebar`는 옛 `toggle_sidebar`의 기본 키(`ctrl+shift+b`, mac `alt+shift+b`)를 잇고
/// `toggle_right_sidebar`는 기본 키가 없다.
#[test]
fn the_left_sidebar_keeps_the_old_default_key_and_the_right_has_none() {
    for (kb, combo) in [
        (KeybindingSettings::preset_tasty(), "ctrl+shift+b"),
        (KeybindingSettings::preset_mac(), "alt+shift+b"),
        (KeybindingSettings::preset_windows(), "ctrl+shift+b"),
        (KeybindingSettings::preset_linux(), "ctrl+shift+b"),
    ] {
        assert_eq!(kb.toggle_left_sidebar, vec![combo.to_string()]);
        assert!(kb.toggle_right_sidebar.is_empty());
    }
}

/// 사이드바 숨김은 사이드바마다의 명령이다. 접기 단축키였던 ctrl+b·alt+b는 어느 프리셋에서도 앱 단축키가 아니다.
#[test]
fn no_preset_binds_the_retired_collapse_combos() {
    for kb in [
        KeybindingSettings::preset_tasty(),
        KeybindingSettings::preset_mac(),
        KeybindingSettings::preset_windows(),
        KeybindingSettings::preset_linux(),
    ] {
        for combo in ["ctrl+b", "alt+b"] {
            let holders: Vec<&str> = KeybindingSettings::binding_fields()
                .filter(|(field, _)| {
                    kb.get_bindings(field)
                        .is_some_and(|bindings| bindings.iter().any(|b| b == combo))
                })
                .map(|(field, _)| *field)
                .collect();
            assert!(holders.is_empty(), "{combo} is bound to {holders:?}");
        }
    }
}

/// 제거된 옛 필드는 무시하고 나머지 설정을 정상적으로 읽는다.
#[test]
fn an_old_file_naming_a_removed_field_still_loads() {
    let toml = r#"
new_tab = ["alt+t"]
image_undo = ["ctrl+z"]
image_redo = ["ctrl+shift+z"]
"#;
    let kb: KeybindingSettings = toml::from_str(toml).expect("모르는 키는 무시돼야 한다");
    assert_eq!(kb.new_tab, vec!["alt+t".to_string()]);
}

// ── quick-switch 축 타입 ──────────────────────────────────────────────

use crate::keybindings::crud::{SwitchAxis, SwitchStep};

/// 선언한 슬롯 수가 실제 배열 길이와 같은지 확인한다.
#[test]
fn switch_axis_slot_count_matches_the_array() {
    let kb = KeybindingSettings::default();
    assert_eq!(SwitchAxis::Tab.slot_count(), kb.tab_switch_slot_keys.len());
    assert_eq!(
        SwitchAxis::Workspace.slot_count(),
        kb.workspace_switch_slot_keys.len()
    );
    assert_eq!(
        SwitchAxis::Category.slot_count(),
        kb.category_switch_slot_keys.len()
    );
    assert_eq!(
        SwitchAxis::Window.slot_count(),
        kb.window_switch_slot_keys.len()
    );
    // 마지막 슬롯은 있고 그다음은 없다 — 경계가 실제로 그 수다.
    for axis in SwitchAxis::ALL {
        assert!(axis.slot(&kb, axis.slot_count() - 1).is_some());
        assert!(axis.slot(&kb, axis.slot_count()).is_none());
    }
}

#[test]
fn switch_axis_accessors_reach_every_field() {
    let mut kb = KeybindingSettings::default();
    for axis in SwitchAxis::ALL {
        axis.set_modifier(&mut kb, "ctrl+shift");
        assert_eq!(axis.modifier(&kb), "ctrl+shift");
        assert!(!axis.is_individual(&kb));
        axis.set_modifier(&mut kb, KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER);
        assert!(axis.is_individual(&kb));

        assert!(axis.set_slot(&mut kb, 0, "z"));
        assert_eq!(axis.slot(&kb, 0), Some("z"));
        assert!(!axis.set_slot(&mut kb, axis.slot_count(), "z"));

        for step in SwitchStep::ALL {
            axis.set_step(&mut kb, step, "w");
            assert_eq!(axis.step(&kb, step), "w");
        }
    }
    // 축·step 조합이 서로 다른 필드를 짚는지 — 하나로 뭉개지면 위 루프가 못 잡는다.
    let mut kb = KeybindingSettings::default();
    for (i, axis) in SwitchAxis::ALL.into_iter().enumerate() {
        for (j, step) in SwitchStep::ALL.into_iter().enumerate() {
            axis.set_step(&mut kb, step, &format!("k{i}{j}"));
        }
    }
    for (i, axis) in SwitchAxis::ALL.into_iter().enumerate() {
        for (j, step) in SwitchStep::ALL.into_iter().enumerate() {
            assert_eq!(axis.step(&kb, step), format!("k{i}{j}"));
        }
    }
}

/// modifier 필드 id 는 `get_bindings` 가 아는 콤보 필드가 **아니다** — 축 modifier 는
/// 콤보 `Vec` 시스템 밖이라는 사실을 여기서 고정한다.
#[test]
fn switch_axis_modifier_fields_are_outside_the_combo_system() {
    let kb = KeybindingSettings::default();
    for axis in SwitchAxis::ALL {
        let id = axis.modifier_field_id();
        assert!(kb.get_bindings(id).is_none(), "{id}");
        assert!(
            !KeybindingSettings::GENERAL_BINDING_FIELDS
                .iter()
                .any(|(f, _)| *f == id),
            "{id}"
        );
    }
}

// ── 코드 입력칸 확정·취소 (code_area_apply / code_area_cancel) ─────────────

/// 네 프리셋 모두 이전 고정 키(Mod+Enter · Esc)를 포함한다. 저장 토큰 alt 는 macOS 에서 Command 다.
#[test]
fn code_area_keys_keep_the_previous_fixed_keys() {
    let expect_apply: &[(&str, &[&str])] = &[
        ("Tasty", &["ctrl+enter", "alt+enter"]),
        ("Mac", &["alt+enter"]),
        ("Windows", &["ctrl+enter"]),
        ("Linux", &["ctrl+enter"]),
    ];
    for (name, apply) in expect_apply {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        assert_eq!(kb.code_area_apply, *apply, "preset {name}");
        assert_eq!(kb.code_area_cancel, vec!["escape"], "preset {name}");
    }
    let kb: KeybindingSettings = toml::from_str(r#"new_tab = ["alt+t"]"#).unwrap();
    assert_eq!(kb.code_area_apply, vec!["ctrl+enter", "alt+enter"]);
    assert_eq!(kb.code_area_cancel, vec!["escape"]);
}

/// 입력칸 키는 전역 목록 밖에 있다 — 전역 키 전달·팔레트·webview 선점이 읽지 않는다.
#[test]
fn code_area_keys_are_outside_the_global_list_but_settable() {
    for id in ["code_area_apply", "code_area_cancel"] {
        assert!(
            KeybindingSettings::GENERAL_BINDING_FIELDS
                .iter()
                .all(|(f, _)| *f != id),
            "{id}"
        );
        assert!(KeybindingSettings::binding_fields().any(|(f, _)| *f == id));
    }
    let mut kb = KeybindingSettings::preset_tasty();
    assert!(kb.set_field("code_area_apply", "ctrl+s"));
    assert_eq!(kb.get_field("code_area_apply"), Some("ctrl+s"));
    assert_eq!(
        KeybindingSettings::label_key_for("code_area_cancel"),
        Some("settings.keybindings.code_area_cancel_label")
    );
}

/// 충돌 검사는 범위 안에서만 한다. 전역 escape(전체화면 무대 종료)와 입력칸 취소 escape 는 겹치지 않는다.
#[test]
fn code_area_conflicts_stay_inside_their_scope() {
    let kb = KeybindingSettings::preset_tasty();
    assert_eq!(kb.find_conflict("code_area_cancel", "escape"), None);
    assert_eq!(kb.find_conflict("fullscreen_stage_exit", "escape"), None);
    assert_eq!(
        kb.find_conflict("code_area_apply", "escape"),
        Some(("code_area_cancel", 0))
    );
    assert_eq!(kb.find_conflict("code_area_apply", "ctrl+t"), None);
}

/// 설정 파일에 전역 escape 가 명시돼 있어도 기본값으로 채운 입력칸 취소 escape 는 지우지 않는다.
#[test]
fn defaulted_code_area_cancel_survives_an_explicit_global_escape() {
    let mut kb: KeybindingSettings =
        toml::from_str(r#"fullscreen_stage_exit = ["escape"]"#).unwrap();
    let existing: HashSet<String> = ["fullscreen_stage_exit".to_string()].into_iter().collect();
    kb.remove_conflicts_from_defaults(&existing);
    assert_eq!(kb.code_area_cancel, vec!["escape"]);
    assert_eq!(kb.fullscreen_stage_exit, vec!["escape"]);

    let mut kb: KeybindingSettings = toml::from_str(r#"code_area_apply = ["escape"]"#).unwrap();
    let existing: HashSet<String> = ["code_area_apply".to_string()].into_iter().collect();
    kb.remove_conflicts_from_defaults(&existing);
    assert!(kb.code_area_cancel.is_empty());
}

#[test]
fn drag_flip_options_put_the_default_first_and_list_single_modifiers() {
    let options = explorer_drag_flip_modifier_options(&default_explorer_drag_flip_modifier());
    let expected: &[&str] = if cfg!(target_os = "macos") {
        &["extra", "ctrl", "alt", "shift"]
    } else {
        &["ctrl", "alt", "extra", "shift"]
    };
    assert_eq!(options, expected);
}

#[test]
fn drag_flip_options_keep_a_combo_from_the_config_file() {
    let options = explorer_drag_flip_modifier_options("alt+shift");
    assert_eq!(options.last().map(String::as_str), Some("alt+shift"));
    assert_eq!(
        explorer_drag_flip_modifier_options("shift"),
        explorer_drag_flip_modifier_options("")
    );
}

#[test]
fn quick_switch_options_list_every_combo_then_individual() {
    let options = quick_switch_modifier_options("ctrl");
    let combos: Vec<String> = parse::all_modifier_combos()
        .into_iter()
        .map(|c| c.name())
        .collect();
    assert_eq!(options.len(), combos.len() + 1);
    assert_eq!(options[..combos.len()], combos[..]);
    assert_eq!(
        options.last().map(String::as_str),
        Some(KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER)
    );
    assert_eq!(
        quick_switch_modifier_options(KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER),
        options
    );
}

#[test]
fn quick_switch_options_keep_a_value_from_the_config_file_before_individual() {
    let options = quick_switch_modifier_options("hyper");
    let n = options.len();
    assert_eq!(options[n - 2], "hyper");
    assert_eq!(
        options[n - 1],
        KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER
    );
    assert_eq!(n, quick_switch_modifier_options("ctrl").len() + 1);
}

/// 공통 새로고침은 네 프리셋 모두 F5 이며 탐색기 새로고침과 같은 키를 충돌 없이 공유한다.
#[test]
fn common_refresh_defaults_to_f5_and_shares_it_with_explorer_refresh() {
    for name in KeybindingSettings::preset_names() {
        let kb = KeybindingSettings::preset_by_name(name).unwrap();
        assert_eq!(kb.refresh, vec!["f5".to_string()], "{name}");
        assert_eq!(kb.find_conflict("refresh", "f5"), None, "{name}");
        assert_eq!(kb.find_conflict("explorer_refresh", "f5"), None, "{name}");
    }
    // 공유 허용은 그 쌍에만 적용된다. 다른 동작과 겹치면 여전히 충돌이다.
    let kb = KeybindingSettings::preset_tasty();
    let close = kb.close_pane[0].clone();
    assert_eq!(kb.find_conflict("refresh", &close), Some(("close_pane", 0)));
}

/// 저장된 설정에 `refresh` 가 없고 `explorer_refresh = ["f5"]` 만 있어도 기본 F5 를 지우지 않는다.
/// 다른 동작에 사용자가 F5 를 줬다면 기본 F5 를 걷어 낸다.
#[test]
fn a_stored_explorer_refresh_keeps_the_default_common_refresh() {
    let kb: KeybindingSettings = toml::from_str("explorer_refresh = [\"f5\"]").unwrap();
    let mut kb = kb;
    let existing = std::collections::HashSet::from(["explorer_refresh".to_string()]);
    kb.remove_conflicts_from_defaults(&existing);
    assert_eq!(kb.refresh, vec!["f5".to_string()]);
    assert_eq!(kb.explorer_refresh, vec!["f5".to_string()]);

    let mut kb: KeybindingSettings = toml::from_str("close_pane = [\"f5\"]").unwrap();
    let existing = std::collections::HashSet::from(["close_pane".to_string()]);
    kb.remove_conflicts_from_defaults(&existing);
    assert!(kb.refresh.is_empty(), "{:?}", kb.refresh);
}

/// 키 변경·해제가 저장 형식으로 그대로 오간다.
#[test]
fn common_refresh_rebind_and_unbind_round_trip() {
    let mut kb = KeybindingSettings::preset_tasty();
    assert!(kb.set_field("refresh", "ctrl+alt+r"));
    let text = toml::to_string(&kb).unwrap();
    let back: KeybindingSettings = toml::from_str(&text).unwrap();
    assert_eq!(back.refresh, vec!["ctrl+alt+r".to_string()]);
    assert!(kb.clear_field("refresh"));
    let back: KeybindingSettings = toml::from_str(&toml::to_string(&kb).unwrap()).unwrap();
    assert!(back.refresh.is_empty());
    assert_eq!(
        KeybindingSettings::label_key_for("refresh"),
        Some("settings.keybindings.refresh_label")
    );
}

/// 이름을 workflow 로 바꾼 뒤 workflow 목록 동작은 `toggle_workflow_list` 하나다.
/// 옛 이름 `toggle_dag_list` 는 동작 id 로 받지 않고, 설정 파일의 옛 키는 읽지 않는다.
#[test]
fn workflow_list_toggle_has_only_the_new_name() {
    let tasty = KeybindingSettings::preset_tasty();
    assert_eq!(
        tasty.get_bindings("toggle_workflow_list"),
        Some(&["alt+y".to_string()][..])
    );
    assert!(tasty.get_bindings("toggle_dag_list").is_none());
    let parsed: KeybindingSettings =
        toml::from_str("toggle_dag_list = [\"ctrl+k\"]").expect("unknown keys are ignored");
    assert_eq!(
        parsed.toggle_workflow_list,
        KeybindingSettings::default().toggle_workflow_list
    );
}

/// 상·하 바 명령(`toggle_top_bar`·`toggle_bottom_bar`)은 일반 묶음에 라벨과 함께 있고, 어느 프리셋에도 기본 키가 없다.
#[test]
fn the_bar_toggle_commands_have_no_default_key() {
    for field in ["toggle_top_bar", "toggle_bottom_bar"] {
        assert!(
            KeybindingSettings::GENERAL_BINDING_FIELDS
                .iter()
                .any(|(f, label)| *f == field
                    && *label == format!("settings.keybindings.{field}_label")),
            "{field}"
        );
        for kb in [
            KeybindingSettings::preset_tasty(),
            KeybindingSettings::preset_mac(),
            KeybindingSettings::preset_windows(),
            KeybindingSettings::preset_linux(),
            KeybindingSettings::default(),
        ] {
            assert_eq!(kb.get_bindings(field), Some(&[][..]), "{field}");
        }
    }
    let mut kb = KeybindingSettings::default();
    assert!(kb.set_field("toggle_top_bar", "ctrl+alt+t"));
    assert_eq!(kb.toggle_top_bar, vec!["ctrl+alt+t".to_string()]);
    assert!(kb.set_field("toggle_bottom_bar", "ctrl+alt+b"));
    assert_eq!(kb.toggle_bottom_bar, vec!["ctrl+alt+b".to_string()]);
}

#[test]
fn sub_event_presets_reset_only_combos_and_incomplete_slots_do_not_conflict() {
    let mut kb = KeybindingSettings::default();
    let combo = "ctrl+extra+shift+f23";
    kb.sub_events[9].combo.push(combo.into());
    assert!(kb.combo_conflict(combo, None).is_none());
    kb.sub_events[9].key = "ctrl+tab".into();
    assert_eq!(
        kb.find_conflict("new_tab", combo),
        Some(("sub_event_10", 0))
    );
    assert_eq!(
        kb.combo_conflict(combo, None).as_deref(),
        Some("sub_event_10")
    );
    kb.sub_events[9].action = super::SubEventAction::PrevTab;
    let encoded = toml::to_string(&kb).unwrap();
    let mut kb: KeybindingSettings = toml::from_str(&encoded).unwrap();
    assert!(kb.apply_preset("Linux"));
    assert_eq!(kb.sub_events[9].key, "ctrl+tab");
    assert_eq!(kb.sub_events[9].action, super::SubEventAction::PrevTab);
    assert!(kb.sub_events[9].combo.is_empty());
}

#[test]
fn queue_commands_start_unbound_and_conflict_with_each_other() {
    let keys = [
        "screenshot_queue_start",
        "screenshot_queue_frozen",
        "screenshot_queue_paste_one",
        "screenshot_queue_paste_all",
    ];
    for name in KeybindingSettings::preset_names() {
        let mut bindings = KeybindingSettings::preset_by_name(name).unwrap();
        for key in keys {
            assert!(bindings.get_bindings(key).unwrap().is_empty());
        }
        assert!(bindings.add_binding(keys[1], "ctrl+alt+i".into()));
        assert_eq!(
            bindings
                .find_conflict(keys[2], "ctrl+alt+i")
                .map(|(id, _)| id),
            Some(keys[1])
        );
        assert!(bindings.clear_field(keys[1]));
        assert!(bindings.find_conflict(keys[2], "ctrl+alt+i").is_none());
    }
}

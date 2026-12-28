//! 일반 메인 윈도우 전환 축의 기본값·충돌·저장 형식. 시험 이름의 `main_window_switch`는 실행 필터다.

use crate::keybindings::KeybindingSettings;
use crate::keybindings::crud::{SwitchAxis, SwitchStep};
use crate::keybindings::parse::bindings_equivalent;

fn presets() -> Vec<(&'static str, KeybindingSettings)> {
    KeybindingSettings::preset_names()
        .iter()
        .map(|name| (*name, KeybindingSettings::preset_by_name(name).unwrap()))
        .collect()
}

/// 축의 슬롯·다음·이전이 실제로 실행하는 조합.
fn combos(kb: &KeybindingSettings, axis: SwitchAxis) -> Vec<String> {
    (0..axis.slot_count())
        .filter_map(|i| axis.slot(kb, i))
        .chain(SwitchStep::ALL.map(|step| axis.step(kb, step)))
        .filter(|key| !key.is_empty())
        .map(|key| format!("{}+{key}", axis.modifier(kb)))
        .collect()
}

#[test]
fn preset_combos_are_free_of_every_other_binding() {
    for (name, kb) in presets() {
        let window = combos(&kb, SwitchAxis::Window);
        assert_eq!(window.len(), 11, "{name}");
        assert_eq!(kb.window_switch_modifier, "ctrl+alt", "{name}");
        for combo in &window {
            for (id, _) in KeybindingSettings::binding_fields() {
                for bound in kb.get_bindings(id).unwrap_or(&[]) {
                    assert!(!bindings_equivalent(bound, combo), "{name}: {id} {combo}");
                }
            }
            for slot in &kb.sub_events {
                assert!(
                    !slot.combo.iter().any(|c| bindings_equivalent(c, combo)),
                    "{name}: sub event {combo}"
                );
            }
            for axis in [SwitchAxis::Tab, SwitchAxis::Workspace, SwitchAxis::Category] {
                assert_ne!(axis.modifier(&kb), kb.window_switch_modifier, "{name}");
                assert!(
                    !combos(&kb, axis)
                        .iter()
                        .any(|c| bindings_equivalent(c, combo)),
                    "{name}: {axis:?} {combo}"
                );
            }
        }
    }
}

#[test]
fn a_config_without_the_fields_gets_the_defaults_and_keeps_its_own_values() {
    let kb: KeybindingSettings = toml::from_str(
        "new_tab = [\"ctrl+alt+1\"]\ntab_switch_modifier = \"alt\"\nworkspace_switch_next_key = \"n\"\n",
    )
    .unwrap();
    assert_eq!(kb.window_switch_modifier, "ctrl+alt");
    assert_eq!(
        kb.window_switch_slot_keys,
        ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
    );
    assert_eq!((kb.window_next_key(), kb.window_prev_key()), ("]", "["));
    assert_eq!(kb.new_tab, ["ctrl+alt+1"]);
    assert_eq!(kb.tab_switch_modifier, "alt");
    assert_eq!(kb.workspace_next_key(), "n");
}

#[test]
fn changed_and_cleared_keys_survive_a_round_trip() {
    let mut kb = KeybindingSettings {
        window_switch_modifier: "ctrl+extra".into(),
        ..Default::default()
    };
    assert!(kb.set_window_slot_key(0, ""));
    assert!(kb.set_window_slot_key(6, "q"));
    assert!(!kb.set_window_slot_key(9, "q"));
    kb.set_window_next_key("");
    kb.set_window_prev_key("p");
    let restored: KeybindingSettings = toml::from_str(&toml::to_string(&kb).unwrap()).unwrap();
    assert_eq!(restored, kb);
    assert_eq!(restored.window_slot_key(0), Some(""));
    assert_eq!(restored.window_next_key(), "");

    kb.window_switch_modifier = KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER.into();
    assert!(kb.set_window_slot_key(6, "ctrl+f7"));
    let restored: KeybindingSettings = toml::from_str(&toml::to_string(&kb).unwrap()).unwrap();
    assert!(SwitchAxis::Window.is_individual(&restored));
    assert_eq!(restored.window_slot_key(6), Some("ctrl+f7"));
}

#[test]
fn reset_restores_this_axis_only() {
    let mut kb = KeybindingSettings::default();
    kb.set_window_slot_key(0, "ctrl+f1");
    kb.set_window_next_key("ctrl+f2");
    kb.set_window_prev_key("ctrl+f3");
    kb.set_workspace_next_key("n");
    kb.reset_window_switch_to_defaults();
    assert_eq!(kb.window_slot_key(0), Some("1"));
    assert_eq!((kb.window_next_key(), kb.window_prev_key()), ("]", "["));
    assert_eq!(kb.workspace_next_key(), "n");
}

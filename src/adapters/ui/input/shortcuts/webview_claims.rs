//! 설정과 플러그인 바인딩에서 webview 위에서도 host가 처리할 키 조합을 만든다.
//! 페이지 액션은 제외하며 quick-switch 조합은 numeric.rs와 같은 규칙을 따른다.
//! 배경: `docs/design/systems/webview.md`.

use crate::adapters::ui::input::key_level::{FieldLevel, keybinding_level};
use crate::plugin_bridge::key_dispatch::WebViewCommandBinding;
use crate::settings::KeybindingSettings;
use crate::webview::{HostShortcutPolicy, ShortcutSources};

/// 페이지가 처리할 액션 ID. 키 조합을 바꿔도 해당 액션은 host로 보내지 않는다.
/// 편집 액션은 `ShortcutSources::edit`로 키를 받은 WebView의 엔진 편집 명령이 된다.
const PAGE_RESERVED_FIELDS: &[&str] = &[
    "find",
    "copy",
    "cut",
    "paste",
    "select_all",
    "page_undo",
    "page_redo",
];
/// 설정의 host 액션·quick-switch·사용자 스크립트와 플러그인 바인딩으로 키 정책을 만든다.
/// `plugins`는 매니페스트 기본값에 사용자 설정을 적용한 목록이다. `categories_enabled`는
/// `workspace_categories_enabled`이며 꺼져 있으면 카테고리 동작의 조합을 가져가지 않는다.
/// modifier와 페이지 예약 키의 중복은 정책 객체에서 검사한다.
pub(crate) fn webview_shortcut_policy(
    kb: &KeybindingSettings,
    plugins: Vec<WebViewCommandBinding>,
    categories_enabled: bool,
) -> HostShortcutPolicy {
    let mut executable = kb.clone();
    for &(id, _) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        if !forwarded_field(id, categories_enabled)
            && id != "explorer_focus_address"
            && id != "refresh"
        {
            executable.clear_field(id);
        }
    }
    HostShortcutPolicy::from_bindings(
        ShortcutSources {
            host: host_combos(kb, categories_enabled),
            page_reserved: page_reserved_combos(kb),
            commands: plugins,
            address: kb
                .get_bindings("explorer_focus_address")
                .unwrap_or(&[])
                .to_vec(),
            refresh: kb.refresh.clone(),
            edit: super::webview_edit::webview_edit_order()
                .map(|a| (a, kb.get_bindings(a.field_id()).unwrap_or(&[]).to_vec()))
                .collect(),
        },
        executable,
        categories_enabled,
    )
}

fn page_reserved_combos(kb: &KeybindingSettings) -> Vec<String> {
    PAGE_RESERVED_FIELDS
        .iter()
        .flat_map(|f| kb.get_bindings(f).unwrap_or(&[]))
        .cloned()
        .collect()
}

fn forwarded_field(field: &str, categories_enabled: bool) -> bool {
    !PAGE_RESERVED_FIELDS.contains(&field)
        && matches!(keybinding_level(field), Some(FieldLevel::Level(_)))
        && field != "copy_path"
        && (categories_enabled || field != "toggle_categories_collapsed")
}

fn host_combos(kb: &KeybindingSettings, categories_enabled: bool) -> Vec<String> {
    let mut combos: Vec<String> = Vec::new();

    for (field_id, _label) in KeybindingSettings::GENERAL_BINDING_FIELDS {
        // 공통 새로고침은 `ShortcutSources::refresh`로만 넣는다. 여기서 넣으면 페이지 예약 조합 검사를 건너뛴다.
        if !forwarded_field(field_id, categories_enabled) || *field_id == "refresh" {
            continue;
        }
        let bindings = kb.get_bindings(field_id).unwrap_or(&[]);
        let bindings = match *field_id {
            "minimize_window" | "maximize_window" | "close_window" => {
                super::window_control::key_path_bindings(
                    bindings,
                    super::window_control::OS_MENU_OWNS_FIRST,
                )
            }
            _ => bindings,
        };
        combos.extend_from_slice(bindings);
    }

    const CATEGORY_AXIS: usize = 2;
    // 전환에 참가하지 않는 창의 윈도우 축은 넘겨받은 `kb`에서 이미 비어 있다(`state::display::bindings`).
    // 개별 지정은 완성된 조합을, 나머지는 modifier와 키를 합쳐 사용한다.
    let mut axes: Vec<(&str, Vec<&str>)> = vec![
        (
            kb.tab_switch_modifier.as_str(),
            kb.tab_switch_slot_keys
                .iter()
                .map(|s| s.as_str())
                .chain([kb.tab_next_key(), kb.tab_prev_key()])
                .collect(),
        ),
        (
            kb.workspace_switch_modifier.as_str(),
            kb.workspace_switch_slot_keys
                .iter()
                .map(|s| s.as_str())
                .chain([kb.workspace_next_key(), kb.workspace_prev_key()])
                .collect(),
        ),
        (
            kb.category_switch_modifier.as_str(),
            kb.category_switch_slot_keys
                .iter()
                .map(|s| s.as_str())
                .chain([kb.category_next_key(), kb.category_prev_key()])
                .collect(),
        ),
        (
            kb.window_switch_modifier.as_str(),
            kb.window_switch_slot_keys
                .iter()
                .map(|s| s.as_str())
                .chain([kb.window_next_key(), kb.window_prev_key()])
                .collect(),
        ),
    ];
    // 카테고리를 끄면 카테고리 전환 축은 실행되지 않는다(`handle_numeric_switch_shortcuts`).
    if !categories_enabled {
        axes.remove(CATEGORY_AXIS);
    }
    for (modifier, raw_keys) in axes {
        for raw in raw_keys {
            if raw.is_empty() {
                continue;
            }
            if modifier == KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER {
                combos.push(raw.to_string());
            } else {
                combos.push(format!("{modifier}+{raw}"));
            }
        }
    }

    for slot in kb.sub_events.iter().filter(|s| s.is_live()) {
        combos.extend_from_slice(&slot.combo);
    }
    combos.extend(kb.script_bindings.iter().map(|b| b.combo.clone()));
    combos
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webview::WebViewEditAction;
    use winit::keyboard::{Key, ModifiersState};

    fn command(
        plugin: &str,
        scope: tasty_plugin_manifest::CommandScope,
        combo: &str,
    ) -> WebViewCommandBinding {
        WebViewCommandBinding {
            plugin_id: plugin.into(),
            command_id: combo.into(),
            scope,
            keys: vec![combo.into()],
        }
    }

    fn kb() -> KeybindingSettings {
        KeybindingSettings::default()
    }

    /// 바인딩 토큰 `alt` 의 실제 modifier(macOS 는 Command).
    fn alt_mod() -> ModifiersState {
        if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::ALT
        }
    }

    #[test]
    fn a_default_host_action_is_claimed_end_to_end() {
        let kb = kb();
        assert_eq!(
            kb.get_bindings("split_surface_vertical"),
            Some(&["alt+d".to_string()][..]),
            "sanity: 이 시험은 기본값 alt+d 를 전제한다"
        );
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(policy.claims(&Key::Character("d".into()), alt_mod()));
    }

    #[test]
    fn a_rebound_host_action_moves_the_claim() {
        let mut kb = kb();
        assert!(kb.replace_binding_at("split_surface_vertical", 0, "ctrl+alt+y".to_string()));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(
            policy.combos().iter().any(|c| c == "ctrl+alt+y"),
            "{:?}",
            policy.combos()
        );
        assert!(
            !policy.claims(&Key::Character("d".into()), alt_mod()),
            "옛 콤보 alt+d 가 남아 있다: {:?}",
            policy.combos()
        );
    }

    #[test]
    fn page_reserved_actions_are_not_claimed() {
        let kb = kb();
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        for field in PAGE_RESERVED_FIELDS {
            for binding in kb.get_bindings(field).unwrap_or(&[]) {
                assert!(
                    !policy.combos().iter().any(|c| c == binding),
                    "page-reserved binding {binding} ({field}) must not be claimed"
                );
            }
        }
        assert!(!policy.combos().is_empty(), "policy should not be empty");
    }

    /// 윈도우 전환 키는 카테고리를 껐어도 웹뷰 위에서 host 가 가져가고, 전환에 참가하지 않는 창에서는 페이지에 남긴다.
    #[test]
    fn main_window_switch_keys_are_claimed_only_where_the_window_takes_part() {
        use crate::state::display::{WindowKeys, bindings};
        let kb = kb();
        let mods = ModifiersState::CONTROL | alt_mod();
        for window_switch in [true, false] {
            for display in [false, true] {
                let window = WindowKeys {
                    display,
                    window_switch: window_switch && !display,
                };
                let policy =
                    webview_shortcut_policy(&bindings(window, &kb), Default::default(), false);
                for key in ["1", "9", "]", "["] {
                    assert_eq!(
                        policy.claims(&Key::Character(key.into()), mods),
                        window.window_switch,
                        "{key} {window:?}"
                    );
                }
            }
        }
    }

    /// 표기가 달라도 페이지 예약 키와 같은 조합이면 페이지에 남긴다.
    #[test]
    fn plugin_binding_of_a_reserved_action_stays_with_the_page() {
        let kb = kb();
        let find = kb
            .get_bindings("find")
            .and_then(|b| b.first())
            .cloned()
            .expect("sanity: find 에 기본 바인딩이 있어야 한다");
        let policy = webview_shortcut_policy(
            &kb,
            vec![command(
                "com.a",
                tasty_plugin_manifest::CommandScope::Global,
                &find.to_ascii_uppercase(),
            )],
            false,
        );
        assert!(
            !policy
                .combos()
                .iter()
                .any(|c| tasty_key_match::bindings_equivalent(c, &find)),
            "{find} 를 host 가 가져간다: {:?}",
            policy.combos()
        );
    }

    /// 사이드바·상하 바와 복사 모드는 페이지 액션이 아니라 창의 동작이다. 상·하 바 명령은 기본 키가 없어 키를 지정해 본다.
    #[test]
    fn window_chrome_combos_are_claimed() {
        let mut kb = kb();
        assert!(kb.set_field("toggle_top_bar", "ctrl+alt+f7"));
        assert!(kb.set_field("toggle_bottom_bar", "ctrl+alt+f8"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        for field in [
            "toggle_left_sidebar",
            "toggle_top_bar",
            "toggle_bottom_bar",
            "enter_copy_mode",
        ] {
            assert!(
                field == "enter_copy_mode" || !kb.get_bindings(field).unwrap_or(&[]).is_empty(),
                "{field}"
            );
            for binding in kb.get_bindings(field).unwrap_or(&[]) {
                assert!(
                    policy.combos().iter().any(|c| c == binding),
                    "{binding} ({field}) 가 정책에 없다: {:?}",
                    policy.combos()
                );
            }
        }
    }

    /// explorer 전용 실행 취소·다시 실행은 다른 키로 바꿔도 webview 위에서 host 가 가져가지 않는다.
    #[test]
    fn explorer_only_actions_are_never_claimed_over_a_page() {
        let mut kb = kb();
        assert!(kb.set_field("explorer_undo", "ctrl+shift+u"));
        assert!(kb.set_field("explorer_redo", "ctrl+shift+o"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        for combo in ["ctrl+shift+u", "ctrl+shift+o"] {
            assert!(
                !policy.combos().iter().any(|c| c == combo),
                "{combo} 를 host 가 가져간다"
            );
        }
    }

    #[test]
    fn widget_only_bindings_leave_the_press_on_the_page_unless_a_host_command_shares_it() {
        let mut kb = kb();
        let key = Key::Named(winit::keyboard::NamedKey::F12);
        for field in [
            "explorer_rename",
            "explorer_trash",
            "code_area_apply",
            "code_area_cancel",
        ] {
            assert!(kb.set_field(field, "ctrl+f12"));
        }
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(!policy.claims(&key, ModifiersState::CONTROL));
        assert!(kb.set_field("rename_tab", "ctrl+f12"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(policy.claims(&key, ModifiersState::CONTROL));
    }

    /// 주소창 포커스는 주소 띠가 있는 html 페이지에서만 host가 가져가고 다른 WebView 페이지에는
    /// 남긴다. 키를 바꾸면 새 키만 가져가고 이전 키는 페이지로 간다.
    #[test]
    fn the_address_focus_key_is_claimed_only_over_an_html_page_and_follows_a_rebind() {
        use crate::host_api::webview::keys::{WebViewKeyBridge, WebViewKeySink};
        let unknown = || {
            winit::keyboard::PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified)
        };
        let l = || Key::Character("l".into());
        let k = || Key::Character("k".into());
        let (html, other) = (1, 2);
        let bridge = WebViewKeyBridge::new();
        bridge.set_address_surfaces([html].into_iter().collect());
        let mut kb = kb();
        bridge.set_policy(webview_shortcut_policy(&kb, Default::default(), false));
        assert!(bridge.capture_key(html, l(), unknown(), alt_mod()));
        assert!(!bridge.capture_key(other, l(), unknown(), alt_mod()));
        assert!(kb.set_field("explorer_focus_address", "ctrl+alt+k"));
        bridge.set_policy(webview_shortcut_policy(&kb, Default::default(), false));
        let ctrl_alt = ModifiersState::CONTROL | alt_mod();
        assert!(bridge.capture_key(html, k(), unknown(), ctrl_alt));
        assert!(!bridge.capture_key(html, l(), unknown(), alt_mod()));
        assert!(!bridge.capture_key(other, k(), unknown(), ctrl_alt));
    }

    /// 편집 네 액션은 host 조합이 아니라 현재 설정의 편집 명령이 되고, 재지정·해제를 따른다.
    #[test]
    fn edit_bindings_follow_the_settings_and_are_not_host_claims() {
        let mut kb = kb();
        assert!(kb.clear_field("copy"));
        assert!(kb.add_binding("copy", "ctrl+shift+c".into()));
        assert!(kb.clear_field("select_all"));
        assert!(kb.add_binding("select_all", "ctrl+alt+a".into()));
        assert!(kb.clear_field("paste"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        assert_eq!(
            policy.edit_action(&Key::Character("c".into()), ctrl_shift),
            Some(WebViewEditAction::Copy)
        );
        assert!(!policy.claims(&Key::Character("c".into()), ctrl_shift));
        assert_eq!(
            policy.edit_action(
                &Key::Character("a".into()),
                ModifiersState::CONTROL | alt_mod()
            ),
            Some(WebViewEditAction::SelectAll)
        );
        assert_eq!(
            policy.edit_action(&Key::Character("v".into()), alt_mod()),
            None,
            "해제한 paste 는 편집 명령을 만들지 않는다"
        );
        assert_eq!(
            policy.edit_action(&Key::Character("c".into()), alt_mod()),
            None,
            "이전 copy 조합 alt+c 가 남아 있다"
        );
    }

    /// 페이지의 undo/redo 키를 host가 가로채지 않는다.
    #[test]
    fn ctrl_z_belongs_to_the_page() {
        let kb = kb();
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        for combo in ["ctrl+z", "alt+z", "ctrl+shift+z", "alt+shift+z"] {
            assert!(
                !policy.combos().iter().any(|c| c == combo),
                "{combo} 를 host 가 가져간다: {:?}",
                policy.combos()
            );
        }
    }

    #[test]
    fn quick_switch_axis_combos_are_claimed() {
        let kb = kb();
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        let slot = kb.workspace_slot_key(1).expect("slot 1");
        let expected = format!("{}+{}", kb.workspace_switch_modifier, slot);
        assert!(
            policy.combos().contains(&expected),
            "expected {expected} in policy: {:?}",
            policy.combos()
        );
    }

    /// 공통 새로고침의 F5 는 보조키가 없어도 webview 위에서 host 가 가져간다. 키를 바꾸면 새 키만,
    /// 해제하면 아무것도 가져가지 않는다. 보조키 없는 문자 키로 바꾸면 페이지에 남긴다.
    #[test]
    fn the_refresh_function_key_is_claimed_and_follows_a_rebind() {
        use winit::keyboard::NamedKey;
        let f5 = Key::Named(NamedKey::F5);
        let none = ModifiersState::empty();
        let mut kb = kb();
        // 탐색기 F5 는 webview 위에서 동작하지 않으므로 공통 키만 남겨 둔다.
        kb.explorer_refresh.clear();
        assert!(webview_shortcut_policy(&kb, Default::default(), false).claims(&f5, none));

        assert!(kb.set_field("refresh", "ctrl+alt+r"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(!policy.claims(&f5, none), "{:?}", policy.combos());
        assert!(policy.claims(
            &Key::Character("r".into()),
            ModifiersState::CONTROL | alt_mod()
        ));

        // 수식키 없는 문자 키도 Tasty 단축키가 먼저 받는다.
        assert!(kb.set_field("refresh", "r"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(policy.claims(&Key::Character("r".into()), none));

        assert!(kb.clear_field("refresh"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(!policy.claims(&f5, none));
    }

    /// 새로고침을 페이지 편집 조합(Paste인 Ctrl+V)에 묶어도 host 새로고침으로 가져가지 않는다.
    /// 그 키는 편집 바인딩이 먼저다. 다른 host 조합 경로로 새로고침이 들어가지 않는다.
    #[test]
    fn a_refresh_binding_on_a_page_edit_key_stays_with_the_page() {
        let mut kb = kb();
        kb.paste = vec!["ctrl+v".into()];
        kb.refresh = vec!["ctrl+v".into()];
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        let v = Key::Character("v".into());
        assert!(
            !policy.claims(&v, ModifiersState::CONTROL),
            "{:?}",
            policy.combos()
        );
        assert!(!host_combos(&kb, false).iter().any(|c| c == "ctrl+v"));
        assert_eq!(
            policy.edit_action(&v, ModifiersState::CONTROL),
            Some(WebViewEditAction::Paste),
            "바인딩된 Paste는 Tasty가 실행한다"
        );
        assert!(policy.matches_edit_binding(&v, ModifiersState::CONTROL));
    }

    /// 웹 화면에서 동작하는 host 동작은 수식키가 없어도 Tasty가 먼저 받는다(기본 `rename_tab`의 F2 등).
    /// 바인딩을 옮기면 새 키만 가져간다.
    #[test]
    fn modifierless_host_bindings_are_claimed_over_a_page() {
        let mut kb = kb();
        kb.refresh.clear();
        let none = ModifiersState::empty();
        let f = |n| Key::Named(n);
        use winit::keyboard::NamedKey::{F2, F3, F4, F9};
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        for key in [F2, F3, F4] {
            assert!(
                policy.claims(&f(key), none),
                "{key:?}: {:?}",
                policy.combos()
            );
        }
        assert!(kb.set_field("toggle_settings", "f9"));
        assert!(kb.set_field("rename_tab", "ctrl+alt+f2"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(policy.claims(&f(F9), none));
        assert!(!policy.claims(&f(F2), none), "옮긴 rename_tab 의 옛 키");
        // 웹 화면에서 동작하지 않는 동작의 수식키 없는 키(Explorer 새 폴더 F7, 무대 해제 Escape)는 넘긴다.
        assert!(!policy.claims(&f(winit::keyboard::NamedKey::F7), none));
        assert!(!policy.claims(&f(winit::keyboard::NamedKey::Escape), none));
    }

    /// 웹 화면 포커스에서 실행되지 않는 host 동작은 가져가지 않고 페이지·엔진에 넘긴다.
    /// Explorer 전용 동작, explorer capability에서만 실행되는 경로 복사, 넘어온 키로는 실행되지 않는
    /// 전체화면 무대 해제가 해당한다. 바인딩을 다른 조합으로 옮겨도 같다.
    #[test]
    fn host_actions_that_cannot_act_on_a_page_are_not_claimed() {
        let mut kb = kb();
        assert!(kb.set_field("explorer_go_up", "ctrl+alt+u"));
        assert!(kb.set_field("explorer_toggle_preview", "ctrl+alt+p"));
        assert!(kb.set_field("explorer_properties", "ctrl+alt+i"));
        assert!(kb.set_field("explorer_refresh", "ctrl+alt+r"));
        assert!(kb.set_field("fullscreen_stage_exit", "ctrl+alt+x"));
        let policy = webview_shortcut_policy(&kb, Default::default(), false);
        let ctrl_alt = ModifiersState::CONTROL | alt_mod();
        for key in ["u", "p", "i", "r", "x"] {
            assert!(
                !policy.claims(&Key::Character(key.into()), ctrl_alt),
                "ctrl+alt+{key} 를 host 가 가져간다: {:?}",
                policy.combos()
            );
        }
        // 기본값: explorer_toggle_hidden ctrl+shift+. / copy_path alt+shift+c
        assert_eq!(
            kb.get_bindings("explorer_toggle_hidden")
                .map(|b| b[0].as_str()),
            Some("ctrl+shift+.")
        );
        assert_eq!(
            kb.get_bindings("copy_path").map(|b| b[0].as_str()),
            Some("alt+shift+c")
        );
        assert!(!policy.claims(
            &Key::Character(".".into()),
            ModifiersState::CONTROL | ModifiersState::SHIFT
        ));
        assert!(!policy.claims(
            &Key::Character("c".into()),
            alt_mod() | ModifiersState::SHIFT
        ));
    }

    /// 카테고리를 끄면 카테고리 전환 축과 카테고리 접기 조합을 가져가지 않고, 켜면 가져간다.
    #[test]
    fn category_combos_are_claimed_only_while_categories_are_enabled() {
        let mut kb = kb();
        assert!(kb.set_field("toggle_categories_collapsed", "ctrl+alt+k"));
        let slot = format!(
            "{}+{}",
            kb.category_switch_modifier, kb.category_switch_slot_keys[0]
        );
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let one = Key::Character(kb.category_switch_slot_keys[0].as_str().into());
        let k = Key::Character("k".into());
        let ctrl_alt = ModifiersState::CONTROL | alt_mod();
        assert_eq!(slot, "ctrl+shift+1", "sanity: 기본 카테고리 축");

        let off = webview_shortcut_policy(&kb, Default::default(), false);
        assert!(!off.claims(&one, ctrl_shift), "{:?}", off.combos());
        assert!(!off.claims(&k, ctrl_alt), "{:?}", off.combos());

        let on = webview_shortcut_policy(&kb, Default::default(), true);
        assert!(on.claims(&one, ctrl_shift), "{:?}", on.combos());
        assert!(on.claims(&k, ctrl_alt), "{:?}", on.combos());
    }

    #[test]
    fn queued_plugin_commands_keep_their_identity_when_the_policy_changes() {
        use crate::host_api::webview::keys::{ReceivedBinding, WebViewKeyBridge, WebViewKeySink};
        use tasty_plugin_manifest::CommandScope::{Global, Surface};
        use winit::keyboard::{NamedKey, NativeKeyCode, PhysicalKey};

        let bridge = WebViewKeyBridge::new();
        bridge.set_surface_owners([(7, "viewer".into())].into_iter().collect());
        for id in ["old", "new"] {
            let surface = WebViewCommandBinding {
                command_id: id.into(),
                ..command("viewer", Surface, "ctrl+f12")
            };
            bridge.set_policy(webview_shortcut_policy(
                &kb(),
                vec![command("viewer", Global, "ctrl+f12"), surface],
                false,
            ));
            assert!(bridge.capture_key(
                7,
                Key::Named(NamedKey::F12),
                PhysicalKey::Unidentified(NativeKeyCode::Unidentified),
                ModifiersState::CONTROL
            ));
        }
        let events = bridge.take_pending();
        assert_eq!(events.len(), 2);
        for (event, expected) in events.iter().zip(["old", "new"]) {
            let mut order = event.commands.ordered();
            assert!(
                matches!(order.next(), Some(ReceivedBinding::Plugin(Surface, (_, cmd))) if cmd == expected)
            );
            assert!(matches!(
                order.next(),
                Some(ReceivedBinding::Plugin(Global, _))
            ));
            assert!(order.next().is_none());
        }
    }

    /// plugin surface에서는 그 plugin의 명령(Global·Surface)만, 다른 WebView에서는 Global 명령만 가져간다.
    #[test]
    fn plugin_combos_follow_the_scope_of_the_surface_that_received_the_key() {
        use crate::host_api::webview::keys::{WebViewKeyBridge, WebViewKeySink};
        let unknown = || {
            winit::keyboard::PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified)
        };
        let ctrl_alt = ModifiersState::CONTROL | alt_mod() | ModifiersState::SHIFT;
        let key = |c: &str| Key::Character(c.into());
        let (md, other_plugin, plain) = (1, 2, 3);
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(webview_shortcut_policy(
            &kb(),
            vec![
                command(
                    "com.a",
                    tasty_plugin_manifest::CommandScope::Global,
                    "ctrl+alt+shift+g",
                ),
                command(
                    "com.a",
                    tasty_plugin_manifest::CommandScope::Surface,
                    "ctrl+alt+shift+s",
                ),
                command(
                    "com.b",
                    tasty_plugin_manifest::CommandScope::Global,
                    "ctrl+alt+shift+b",
                ),
            ],
            false,
        ));
        bridge.set_surface_owners(
            [
                (md, "com.a".to_string()),
                (other_plugin, "com.c".to_string()),
            ]
            .into_iter()
            .collect(),
        );
        // com.a surface: com.a 의 Global·Surface 는 가져가고 com.b 의 Global 은 넘긴다.
        assert!(bridge.capture_key(md, key("g"), unknown(), ctrl_alt));
        assert!(bridge.capture_key(md, key("s"), unknown(), ctrl_alt));
        assert!(!bridge.capture_key(md, key("b"), unknown(), ctrl_alt));
        // 명령이 없는 plugin 의 surface 에서는 plugin 조합을 가져가지 않는다. host 조합은 그대로다.
        assert!(!bridge.capture_key(other_plugin, key("g"), unknown(), ctrl_alt));
        assert!(bridge.capture_key(other_plugin, key("d"), unknown(), alt_mod()));
        // plugin surface 가 아니면 Global 만 가져간다.
        assert!(bridge.capture_key(plain, key("g"), unknown(), ctrl_alt));
        assert!(bridge.capture_key(plain, key("b"), unknown(), ctrl_alt));
        assert!(!bridge.capture_key(plain, key("s"), unknown(), ctrl_alt));
        assert_eq!(bridge.take_pending().len(), 5);
    }
}

//! NaN 저장값이 있는 창의 관계 상태. 같은 NaN 둘은 바뀌지 않은 값이다(파생 `PartialEq` 는 다르게 본다).

use super::*;
use tasty_plugin_manifest::{SelectOptionDecl, SettingsConditionDecl, SettingsRuleDecl};

const PLUGIN: &str = "probe-plugin";
const LIMIT: &str = "limit";

/// toggle 이 켜지면 select 가 `inherit` 이어야 하는 규칙 하나와, 규칙에 들지 않는 number 항목 하나.
fn pages() -> Vec<SettingsPageEntry> {
    let condition = |item: &str, equals: toml::Value| SettingsConditionDecl {
        item: item.into(),
        equals: Some(equals),
        one_of: None,
    };
    vec![SettingsPageEntry {
        plugin_id: PLUGIN.into(),
        page: SettingsPageContribute {
            id: "page".into(),
            title_key: "probe.page".into(),
            category: SettingsCategory::Plugin,
            items: vec![
                SettingsItemDecl::Select {
                    id: "approval".into(),
                    label_key: "probe.row.approval".into(),
                    storage_key: "approval".into(),
                    options: ["inherit", "never"]
                        .map(|v| SelectOptionDecl {
                            value: v.into(),
                            label_key: format!("probe.option.{v}"),
                        })
                        .to_vec(),
                    default: "inherit".into(),
                },
                SettingsItemDecl::Toggle {
                    id: "bypass".into(),
                    label_key: "probe.row.bypass".into(),
                    storage_key: "bypass".into(),
                    default: false,
                },
                SettingsItemDecl::Number {
                    id: LIMIT.into(),
                    label_key: "probe.row.limit".into(),
                    storage_key: LIMIT.into(),
                    default: 1.0.into(),
                    min: None,
                    max: None,
                    suffix_key: None,
                    integer: false,
                },
            ],
            rules: vec![SettingsRuleDecl {
                id: "bypass-needs-inherit".into(),
                message_key: "probe.rule".into(),
                when: condition("bypass", toml::Value::Boolean(true)),
                require: vec![condition("approval", toml::Value::String("inherit".into()))],
            }],
        },
    }]
}

/// 규칙을 어기고 `limit` 이 NaN 인 저장값.
fn broken_with_nan_limit() -> Settings {
    let mut s = Settings::default();
    s.set_plugin_setting(PLUGIN, "bypass", PluginSettingValue::Bool(true));
    s.set_plugin_setting(PLUGIN, "approval", PluginSettingValue::Text("never".into()));
    s.set_plugin_setting(PLUGIN, LIMIT, PluginSettingValue::Number(f64::NAN));
    s
}

/// 막힌 Save 뒤 창의 초안이 그대로면 알림은 그 Save 의 판정을 보인다. 초안에 NaN 저장값이 있어도 같다.
#[test]
fn a_nan_in_the_draft_keeps_the_blocked_saves_notice() {
    let pages = pages();
    let draft = broken_with_nan_limit();
    let check = check_save(&draft, &draft, Some(&draft), &pages);
    let mut state = RelationState::default();
    state.blocked(check.blocked.expect("the rule blocks"), &draft);
    state.judge_window(&draft, &pages);
    assert!(
        state.saved.is_some(),
        "the draft did not change: the notice keeps the Save's judgment"
    );
    assert!(state.notice);
}

/// 창 밖에서도 그대로인 NaN 저장값은 창 밖 값이 아니다.
#[test]
fn an_unchanged_nan_is_not_an_outside_value() {
    let pages = pages();
    let draft = broken_with_nan_limit();
    let check = check_save(&draft, &draft, Some(&draft), &pages);
    let blocked = check.blocked.expect("the rule blocks");
    assert!(blocked.outside.is_empty(), "{:?}", blocked.outside);
}

/// 열 때 NaN 이던 값을 창 밖에서 바꾸면, 막힌 뒤 창은 초안이 그 키를 열 때 값(NaN) 그대로 두는 동안 그 값을
/// 판정에 쓴다.
#[test]
fn an_outside_change_from_nan_overlays_the_window() {
    let pages = pages();
    let opened = broken_with_nan_limit();
    let draft = opened.clone();
    let mut current = opened.clone();
    current.set_plugin_setting(PLUGIN, LIMIT, PluginSettingValue::Number(5.0));
    let check = check_save(&opened, &draft, Some(&current), &pages);
    let mut state = RelationState::default();
    state.blocked(check.blocked.expect("the rule blocks"), &draft);
    assert_eq!(
        state.value(&draft, PLUGIN, LIMIT),
        Some(SettingValue::Float(5.0))
    );
}

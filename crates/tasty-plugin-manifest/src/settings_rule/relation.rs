//! 설정 페이지 항목 사이 관계 규칙(`[[contributes.settings_pages.rules]]`)의 선언 검증과 판정.
//! 조건 하나를 값 하나와 비교하고 규칙 하나를 판정하는 코어를 선언 검증(`default` 조합)과
//! 저장값 판정이 함께 부른다.

use std::collections::HashSet;

use super::value::SettingValue;
use crate::types::{
    SettingsConditionDecl, SettingsItemDecl, SettingsPageContribute, SettingsRuleDecl,
};
use crate::validators::is_valid_settings_id;

/// 조건이 값에 대해 참인가. 값이 없으면(가리킨 항목이 없거나 값을 낼 수 없는 kind) 거짓이다.
fn condition_holds(condition: &SettingsConditionDecl, value: Option<&SettingValue>) -> bool {
    let Some(value) = value else {
        return false;
    };
    match (&condition.equals, &condition.one_of) {
        (Some(expected), None) => value.equals_toml(expected),
        (None, Some(toml::Value::Array(list))) => list.iter().any(|e| value.equals_toml(e)),
        _ => false,
    }
}

/// 규칙 하나를 판정한다. `value_of` 는 항목 id 로 판정에 쓸 값을 준다. `when` 이 참이고 거짓인
/// `require` 가 있으면 그 항목 id 들(선언 순서)을, 아니면 `None` 을 돌려준다.
pub(super) fn unmet_requires<'r>(
    rule: &'r SettingsRuleDecl,
    value_of: &mut impl FnMut(&str) -> Option<SettingValue>,
) -> Option<Vec<&'r str>> {
    if !condition_holds(&rule.when, value_of(&rule.when.item).as_ref()) {
        return None;
    }
    let unmet: Vec<&str> = rule
        .require
        .iter()
        .filter(|c| !condition_holds(c, value_of(&c.item).as_ref()))
        .map(|c| c.item.as_str())
        .collect();
    (!unmet.is_empty()).then_some(unmet)
}

pub(super) fn find_item<'p>(
    page: &'p SettingsPageContribute,
    id: &str,
) -> Option<&'p SettingsItemDecl> {
    page.items.iter().find(|item| item.common().0 == id)
}

/// 페이지의 관계 규칙 선언을 검증한다. 형식·참조·값의 형을 본 뒤, 선언의 `default` 조합이
/// 모든 규칙을 만족하는지 본다.
pub(crate) fn check_relation_rules(page: &SettingsPageContribute) -> anyhow::Result<()> {
    let mut seen = HashSet::new();
    for rule in &page.rules {
        let at = format!(
            "contributes.settings_pages '{}' rule '{}'",
            page.id, rule.id
        );
        if !is_valid_settings_id(&rule.id) {
            anyhow::bail!(
                "invalid contributes.settings_pages '{}' rule id '{}': must be lowercase ascii + digits + '_' + '-', length 1..=64",
                page.id,
                rule.id
            );
        }
        if !seen.insert(rule.id.as_str()) {
            anyhow::bail!("{at} declared twice");
        }
        if rule.message_key.is_empty() {
            anyhow::bail!("{at}: message_key must not be empty");
        }
        if rule.require.is_empty() {
            anyhow::bail!("{at}: require must list at least one condition");
        }
        check_condition(page, &at, "when", &rule.when)?;
        for (i, condition) in rule.require.iter().enumerate() {
            check_condition(page, &at, &format!("require[{i}]"), condition)?;
            if condition.item == rule.when.item {
                anyhow::bail!(
                    "{at}: require[{i}] refers to item '{}', the same item as when",
                    condition.item
                );
            }
        }
    }
    let mut default_of =
        |id: &str| find_item(page, id).and_then(SettingsItemDecl::declared_default);
    for rule in &page.rules {
        if let Some(unmet) = unmet_requires(rule, &mut default_of) {
            anyhow::bail!(
                "contributes.settings_pages '{}' rule '{}': the declared defaults break the rule (require on {})",
                page.id,
                rule.id,
                unmet.join(", ")
            );
        }
    }
    Ok(())
}

/// 조건 하나의 참조와 값을 검증한다. `slot` 은 오류 문구에 쓸 자리 이름(`when`·`require[0]`)이다.
fn check_condition(
    page: &SettingsPageContribute,
    at: &str,
    slot: &str,
    condition: &SettingsConditionDecl,
) -> anyhow::Result<()> {
    let item_id = &condition.item;
    let Some(item) = find_item(page, item_id) else {
        anyhow::bail!("{at}: {slot} refers to item '{item_id}', which is not on this page");
    };
    if matches!(
        item,
        SettingsItemDecl::FontOverride { .. } | SettingsItemDecl::Number { .. }
    ) {
        anyhow::bail!(
            "{at}: {slot} refers to item '{item_id}'; a rule may refer only to toggle and select items"
        );
    }
    let values: Vec<&toml::Value> = match (&condition.equals, &condition.one_of) {
        (Some(v), None) => vec![v],
        (None, Some(toml::Value::Array(list))) if list.is_empty() => {
            anyhow::bail!("{at}: {slot} one_of must not be empty")
        }
        (None, Some(toml::Value::Array(list))) => list.iter().collect(),
        (None, Some(_)) => anyhow::bail!("{at}: {slot} one_of must be an array"),
        (Some(_), Some(_)) => anyhow::bail!("{at}: {slot} must set only one of equals and one_of"),
        (None, None) => anyhow::bail!("{at}: {slot} must set equals or one_of"),
    };
    for value in values {
        check_condition_value(at, slot, item_id, item, value)?;
    }
    Ok(())
}

/// 조건 값이 대상 항목 kind 의 값인지 본다: toggle 은 bool, select 는 선택지의 `value` 문자열.
fn check_condition_value(
    at: &str,
    slot: &str,
    item_id: &str,
    item: &SettingsItemDecl,
    value: &toml::Value,
) -> anyhow::Result<()> {
    match (item, value) {
        (SettingsItemDecl::Toggle { .. }, toml::Value::Boolean(_)) => Ok(()),
        (SettingsItemDecl::Toggle { .. }, other) => anyhow::bail!(
            "{at}: {slot} value {other} for toggle item '{item_id}' must be a boolean"
        ),
        (SettingsItemDecl::Select { options, .. }, toml::Value::String(s)) => {
            if options.iter().any(|o| &o.value == s) {
                Ok(())
            } else {
                anyhow::bail!(
                    "{at}: {slot} value '{s}' is not among the options of select item '{item_id}'"
                )
            }
        }
        (SettingsItemDecl::Select { .. }, other) => {
            anyhow::bail!("{at}: {slot} value {other} for select item '{item_id}' must be a string")
        }
        _ => anyhow::bail!("{at}: {slot} refers to item '{item_id}' of an unsupported kind"),
    }
}

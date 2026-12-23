//! 설정 페이지 항목 사이 관계 규칙(`[[contributes.settings_pages.rules]]`)의 선언 검증과 판정.
//! 조건 하나를 값 하나와 비교하고 규칙 하나를 판정하는 코어를 선언 검증(`default` 조합)과
//! 저장값 판정이 함께 부른다.

use std::collections::{BTreeMap, HashSet};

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

impl SettingsItemDecl {
    /// 판정에 쓸 유효 값. 저장값이 없거나 형이 kind 와 다르면 선언의 `default`, 그 밖에는 저장값
    /// 그대로다(select 의 선택지 밖 문자열도 그대로). 저장값을 바꾸지 않는다. `font_override` 는 `None` 이다.
    pub fn effective_value(&self, stored: Option<&SettingValue>) -> Option<SettingValue> {
        match stored {
            Some(v) if self.value_type_matches(v) => Some(v.clone()),
            _ => self.declared_default(),
        }
    }
}

/// 어긋난 관계 규칙 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct RelationMismatch {
    pub rule_id: String,
    pub message_key: String,
    /// 거짓인 `require` 의 항목 id(선언 순서).
    pub unmet_items: Vec<String>,
    /// 판정 때 그 규칙에 든 항목(`when`, 그 뒤 `require` 선언 순서)의 `(항목 id, 유효 값)` 사본.
    /// 같은 규칙의 어긋남이라도 값이 바뀌었는지 가를 때 쓴다.
    pub values: Vec<(String, SettingValue)>,
}

/// 페이지의 관계 규칙을 저장값으로 판정해 어긋난 규칙을 선언 순서로 돌려준다. 규칙이 없거나 모두
/// 맞으면 빈 목록이다. `stored` 는 저장 키로 그 플러그인의 원 저장값을 준다(없으면 `None`). 항목마다
/// [`SettingsItemDecl::effective_value`] 로 유효 값을 정해 판정하므로 호출자는 기본값을 넣지 않는다.
/// 같은 저장 키를 쓰는 항목도 유효 값은 항목마다 따로 정한다. 값은 바꾸지 않는다.
pub fn judge_relations(
    page: &SettingsPageContribute,
    stored: impl Fn(&str) -> Option<SettingValue>,
) -> Vec<RelationMismatch> {
    let mut value_of = |id: &str| {
        let item = find_item(page, id)?;
        item.effective_value(stored(item.common().2).as_ref())
    };
    let mut out = Vec::new();
    for rule in &page.rules {
        let Some(unmet) = unmet_requires(rule, &mut value_of) else {
            continue;
        };
        let values = std::iter::once(&rule.when)
            .chain(&rule.require)
            .filter_map(|c| value_of(&c.item).map(|v| (c.item.clone(), v)))
            .collect();
        out.push(RelationMismatch {
            rule_id: rule.id.clone(),
            message_key: rule.message_key.clone(),
            unmet_items: unmet.into_iter().map(str::to_owned).collect(),
            values,
        });
    }
    out
}

/// 모든 관계 규칙이 맞도록 선언의 `default` 로 돌린 값(저장 키 → 값). 그 밖의 항목은 바꾸지 않는다.
///
/// 선언 순서로 첫 번째 어긋난 규칙을 골라, 거짓인 `require` 의 항목만 돌리고 다시 판정한다. 그 규칙이 여전히
/// 어긋나면 `when` 의 항목도 돌린다. 어긋난 규칙이 없을 때까지 되풀이한다. 항목은 한 번만 돌아가고, 규칙에 든 항목이
/// 모두 `default` 면 그 규칙이 맞는 것을 선언 검증이 보장하므로 언제나 모든 규칙이 맞은 채로 끝난다.
/// `stored` 는 [`judge_relations`] 와 같다.
pub fn reset_broken_relations(
    page: &SettingsPageContribute,
    stored: impl Fn(&str) -> Option<SettingValue>,
) -> BTreeMap<String, SettingValue> {
    let mut reset: BTreeMap<String, SettingValue> = BTreeMap::new();
    loop {
        let broken = judge_relations(page, |key| reset.get(key).cloned().or_else(|| stored(key)));
        let Some(first) = broken.first() else {
            break;
        };
        let before = reset.len();
        for id in &first.unmet_items {
            reset_item(page, id, &mut reset);
        }
        if reset.len() == before {
            // 거짓인 `require` 는 이미 모두 `default` 다.
            if let Some(rule) = page.rules.iter().find(|rule| rule.id == first.rule_id) {
                reset_item(page, &rule.when.item, &mut reset);
            }
            // 검증하지 않은 선언만 여기에 온다.
            if reset.len() == before {
                break;
            }
        }
    }
    reset.retain(|key, value| stored(key).is_some_and(|before| !before.same_value(value)));
    reset
}

fn reset_item(page: &SettingsPageContribute, id: &str, reset: &mut BTreeMap<String, SettingValue>) {
    if let Some(item) = find_item(page, id)
        && let Some(default) = item.declared_default()
    {
        reset.insert(item.common().2.to_owned(), default);
    }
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

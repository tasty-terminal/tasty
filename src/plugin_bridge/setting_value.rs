//! 저장된 플러그인 설정 값(`PluginSettingValue`)과 매니페스트 크레이트의 중립 값 꼴(`SettingValue`) 사이를 옮긴다.
//! 규칙 없이 꼴만 바꾼다. 정수는 실수를 거치지 않는다. 설정 창의 관계 표시와 Save 판정이 저장값을 관계
//! 판정(`tasty_plugin_manifest::judge_relations`)에 넘길 때, 플러그인 실행 시점 맞춤
//! (`crate::app::plugins::plugin_settings_conform`)이 저장값을 맞춤 규칙에 넘기고 맞춘 값을 다시 저장 꼴로 쓸 때 쓴다.

use std::collections::BTreeMap;

use tasty_plugin_manifest::SettingValue;

use crate::settings::PluginSettingValue;

/// 저장값 하나를 중립 값으로.
pub(crate) fn neutral_setting_value(value: &PluginSettingValue) -> SettingValue {
    match value {
        PluginSettingValue::Bool(b) => SettingValue::Bool(*b),
        PluginSettingValue::Integer(i) => SettingValue::Integer(*i),
        PluginSettingValue::Number(n) => SettingValue::Float(*n),
        PluginSettingValue::Text(s) => SettingValue::String(s.clone()),
    }
}

/// 중립 값 하나를 저장값으로. [`neutral_setting_value`] 의 역방향이다.
pub(crate) fn stored_setting_value(value: SettingValue) -> PluginSettingValue {
    match value {
        SettingValue::Bool(b) => PluginSettingValue::Bool(b),
        SettingValue::Integer(i) => PluginSettingValue::Integer(i),
        SettingValue::Float(f) => PluginSettingValue::Number(f),
        SettingValue::String(s) => PluginSettingValue::Text(s),
    }
}

/// 두 저장값이 같은 값인가: 형까지 같고, 실수는 같은 수이거나 둘 다 NaN 이다(`SettingValue::same_value`).
/// 파생 `PartialEq` 는 NaN 저장값을 자신과 다르게 본다.
#[cfg(any(feature = "gui", test))]
pub(crate) fn same_stored_value(a: &PluginSettingValue, b: &PluginSettingValue) -> bool {
    neutral_setting_value(a).same_value(&neutral_setting_value(b))
}

/// 한 플러그인의 저장값 묶음(`values`, 없을 수 있음)에서 저장 키를 찾아 중립 값으로 돌려주는 조회.
pub(crate) fn plugin_values(
    values: Option<&BTreeMap<String, PluginSettingValue>>,
) -> impl Fn(&str) -> Option<SettingValue> + '_ {
    move |key| values.and_then(|v| v.get(key)).map(neutral_setting_value)
}

/// `settings` 에서 `plugin_id` 의 저장 키를 찾아 중립 값으로 돌려주는 조회.
#[cfg(any(feature = "gui", test))]
pub(crate) fn stored_plugin_values<'a>(
    settings: &'a crate::settings::Settings,
    plugin_id: &'a str,
) -> impl Fn(&str) -> Option<SettingValue> + 'a {
    plugin_values(settings.plugin_settings.get(plugin_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    /// R-T20: 저장 꼴의 변형마다 중립 꼴의 대응 변형으로 옮긴다. 2^53 밖 정수도 그대로다.
    #[test]
    fn every_stored_variant_moves_to_its_neutral_counterpart() {
        const BIG: i64 = 9_007_199_254_740_993;
        let cases = [
            (PluginSettingValue::Bool(true), SettingValue::Bool(true)),
            (PluginSettingValue::Integer(BIG), SettingValue::Integer(BIG)),
            (PluginSettingValue::Integer(-3), SettingValue::Integer(-3)),
            (PluginSettingValue::Number(2.5), SettingValue::Float(2.5)),
            (
                PluginSettingValue::Text("inherit".into()),
                SettingValue::String("inherit".into()),
            ),
        ];
        for (stored, neutral) in cases {
            assert_eq!(neutral_setting_value(&stored), neutral, "{stored:?}");
        }
    }

    /// R-T4: 저장 꼴과 중립 꼴의 왕복. 정수는 f64 를 거치지 않는다(2^53 밖, i64 양 끝).
    #[test]
    fn stored_values_round_trip_through_the_neutral_form() {
        const P53: i64 = 1 << 53;
        let values = [
            PluginSettingValue::Bool(true),
            PluginSettingValue::Integer(P53 + 1),
            PluginSettingValue::Integer(i64::MAX),
            PluginSettingValue::Integer(i64::MIN),
            PluginSettingValue::Number(0.5),
            PluginSettingValue::Number(f64::INFINITY),
            PluginSettingValue::Text("on-request".into()),
        ];
        for value in values {
            assert_eq!(
                stored_setting_value(neutral_setting_value(&value)),
                value,
                "{value:?}"
            );
        }
        assert_eq!(
            neutral_setting_value(&PluginSettingValue::Number(12.0)),
            SettingValue::Float(12.0)
        );
        match stored_setting_value(neutral_setting_value(&PluginSettingValue::Number(f64::NAN))) {
            PluginSettingValue::Number(v) => assert!(v.is_nan()),
            other => panic!("NaN 이 실수로 돌아오지 않았다: {other:?}"),
        }
    }

    /// 같은 저장값 비교는 같은 NaN 둘을 같게 보고, 꼴만 다른 같은 수(`Integer(12)`·`Number(12.0)`)는 다르게 본다.
    #[test]
    fn same_stored_value_takes_two_nans_as_equal_and_keeps_the_form() {
        let nan = PluginSettingValue::Number(f64::NAN);
        assert!(same_stored_value(&nan, &nan.clone()));
        assert!(!same_stored_value(&nan, &PluginSettingValue::Number(1.0)));
        assert!(!same_stored_value(
            &PluginSettingValue::Integer(12),
            &PluginSettingValue::Number(12.0)
        ));
        assert!(same_stored_value(
            &PluginSettingValue::Text("a".into()),
            &PluginSettingValue::Text("a".into())
        ));
    }

    /// 조회는 그 플러그인의 저장 키만 본다. 없는 키와 다른 플러그인의 같은 키는 `None`/그 값이다.
    #[test]
    fn the_lookup_reads_one_plugin_by_storage_key() {
        let mut settings = Settings::default();
        settings.set_plugin_setting("a", "k", PluginSettingValue::Bool(true));
        settings.set_plugin_setting("b", "k", PluginSettingValue::Text("x".into()));
        let a = stored_plugin_values(&settings, "a");
        assert_eq!(a("k"), Some(SettingValue::Bool(true)));
        assert_eq!(a("missing"), None);
        let b = stored_plugin_values(&settings, "b");
        assert_eq!(b("k"), Some(SettingValue::String("x".into())));
    }
}

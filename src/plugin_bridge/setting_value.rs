//! 저장된 플러그인 설정 값(`PluginSettingValue`)을 매니페스트 크레이트의 중립 값 꼴(`SettingValue`)로 옮긴다.
//! 규칙 없이 꼴만 바꾼다. 정수는 실수를 거치지 않는다. 설정 창의 관계 표시와 Save 판정이 저장값을
//! 관계 판정(`tasty_plugin_manifest::judge_relations`)에 넘길 때 쓴다.

use tasty_plugin_manifest::SettingValue;

use crate::settings::{PluginSettingValue, Settings};

/// 저장값 하나를 중립 값으로.
pub(crate) fn neutral_setting_value(value: &PluginSettingValue) -> SettingValue {
    match value {
        PluginSettingValue::Bool(b) => SettingValue::Bool(*b),
        PluginSettingValue::Integer(i) => SettingValue::Integer(*i),
        PluginSettingValue::Number(n) => SettingValue::Float(*n),
        PluginSettingValue::Text(s) => SettingValue::String(s.clone()),
    }
}

/// `settings` 에서 `plugin_id` 의 저장 키를 찾아 중립 값으로 돌려주는 조회.
pub(crate) fn stored_plugin_values<'a>(
    settings: &'a Settings,
    plugin_id: &'a str,
) -> impl Fn(&str) -> Option<SettingValue> + 'a {
    move |key| {
        settings
            .plugin_setting(plugin_id, key)
            .map(neutral_setting_value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

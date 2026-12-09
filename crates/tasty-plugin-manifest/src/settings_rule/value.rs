//! 설정 값 판정·변환이 함께 쓰는 중립 값 꼴. 매니페스트 크레이트는 저장 구조 크레이트에 의존하지 않으므로
//! 호출자가 저장값을 이 꼴로 옮겨 넘긴다.

use crate::types::SettingsItemDecl;

/// 플러그인 설정 값 하나. 수는 정수와 실수 표현을 가른 채 담는다.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Integer(i64),
    Float(f64),
    String(String),
}

impl SettingValue {
    /// 같은 값인가. 형까지 같아야 하고(정수 `1` 과 실수 `1.0` 은 다르다), 실수는 같은 수이거나 둘 다 NaN 이다.
    /// 파생 `PartialEq` 는 NaN 을 자신과 다르게 보므로, 저장값이 바뀌었는지 가르는 자리는 이것을 쓴다.
    pub fn same_value(&self, other: &SettingValue) -> bool {
        match (self, other) {
            (Self::Float(x), Self::Float(y)) => x == y || (x.is_nan() && y.is_nan()),
            _ => self == other,
        }
    }

    /// 매니페스트에 적은 TOML 값과 같은가. 형이 다르면 같지 않다(정수 `1` 과 실수 `1.0` 도 다르다).
    pub(crate) fn equals_toml(&self, expected: &toml::Value) -> bool {
        match (self, expected) {
            (Self::Bool(a), toml::Value::Boolean(b)) => a == b,
            (Self::Integer(a), toml::Value::Integer(b)) => a == b,
            (Self::Float(a), toml::Value::Float(b)) => a == b,
            (Self::String(a), toml::Value::String(b)) => a == b,
            _ => false,
        }
    }
}

impl SettingsItemDecl {
    /// 저장값의 형이 이 항목 kind 의 형인가: toggle 은 bool, select 는 문자열, number 는 수(정수·실수).
    /// 값이 선택지·범위 안인지는 보지 않는다. `font_override` 는 값을 이 꼴로 저장하지 않으므로 늘 거짓이다.
    pub fn value_type_matches(&self, value: &SettingValue) -> bool {
        matches!(
            (self, value),
            (SettingsItemDecl::Toggle { .. }, SettingValue::Bool(_))
                | (SettingsItemDecl::Select { .. }, SettingValue::String(_))
                | (
                    SettingsItemDecl::Number { .. },
                    SettingValue::Integer(_) | SettingValue::Float(_)
                )
        )
    }

    /// 선언의 `default` 를 중립 값으로. 정수 선언 number 는 [`Self::integer_default`] 로 적은 정수를 f64 를
    /// 거치지 않고 얻는다(2^53 밖 정수도 그대로). `font_override` 는 값을 이 꼴로 저장하지 않으므로 `None` 이다.
    pub(crate) fn declared_default(&self) -> Option<SettingValue> {
        match self {
            SettingsItemDecl::FontOverride { .. } => None,
            SettingsItemDecl::Toggle { default, .. } => Some(SettingValue::Bool(*default)),
            SettingsItemDecl::Select { default, .. } => Some(SettingValue::String(default.clone())),
            SettingsItemDecl::Number { default, .. } => Some(match self.integer_default() {
                Some(integer) => SettingValue::Integer(integer),
                None => SettingValue::Float(default.value()),
            }),
        }
    }
}

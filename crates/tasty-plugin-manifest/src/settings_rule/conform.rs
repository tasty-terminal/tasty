//! 저장값을 선언에 맞춘다(플러그인을 실행하는 시점의 자동 변환). 항목 하나를 맞추는 함수와 플러그인의
//! 설정 페이지 전부에서 바뀐 항목만 모으는 함수를 둔다. number 의 자르기·범위 맞춤은 [`NumberRule`]·
//! [`IntegerRule`] 을 부르고 여기서 다시 쓰지 않는다. 맞춘 결과에 다시 부르면 바뀌는 항목이 없다.

use std::cmp::Ordering;
use std::collections::HashSet;

use super::value::SettingValue;
use super::{DeclaredNumber, NumberRule, cmp_float_to_int};
use crate::types::{SettingsItemDecl, SettingsPageContribute};

/// 맞추면서 바뀐 저장값 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct ConformedSetting {
    pub page_id: String,
    pub item_id: String,
    pub storage_key: String,
    pub before: SettingValue,
    pub after: SettingValue,
}

impl SettingsItemDecl {
    /// 저장값 하나를 이 선언에 맞춘 값. 바꿀 것이 없으면(저장값이 없거나 이미 맞다) `None` 이다.
    /// - toggle: bool 이 아니면 `default`.
    /// - select: 문자열이 아니거나 선택지 밖이면 `default`.
    /// - number(정수 선언): 정수는 경계로 끌어오고, 실수는 0 쪽으로 잘라 i64 로 포화한 뒤 끌어와 정수 꼴로 둔다.
    ///   유한하지 않은 수와 수가 아닌 값은 `default`(정수 꼴).
    /// - number(정수 선언 없음): 실수는 [`NumberRule::conform`] 의 값이고, 맞춘 값이 유한하지 않으면 `default`.
    ///   정수 꼴 저장값은 경계와 정확히 비교해 안이면 그대로, 밖이면 그 경계(TOML 정수로 적은 경계는 정수 꼴)다.
    ///   수가 아니거나 유한하지 않은 수는 `default`.
    /// - `font_override` 는 이 꼴로 저장하지 않으므로 맞추지 않는다.
    ///
    /// 같은 유한하지 않은 값(NaN 끼리 포함)은 바뀌지 않은 것으로 본다. 그래서 `default` 가 NaN 인 선언에서도 두 번째
    /// 맞춤은 바뀌는 것이 없다.
    ///
    /// 형이 kind 와 맞는지는 관계 규칙 판정과 같은 [`Self::value_type_matches`] 로 가른다. 형이 맞은 뒤의
    /// 선택지 검사와 수 변환이 kind 마다의 맞춤이다.
    pub fn conform_stored(&self, stored: Option<&SettingValue>) -> Option<SettingValue> {
        let stored = stored?;
        let after = match self {
            SettingsItemDecl::FontOverride { .. } => return None,
            _ if !self.value_type_matches(stored) => self.declared_default()?,
            SettingsItemDecl::Toggle { .. } => return None,
            SettingsItemDecl::Select { options, .. } => match stored {
                SettingValue::String(s) if options.iter().any(|o| &o.value == s) => return None,
                _ => self.declared_default()?,
            },
            SettingsItemDecl::Number { .. } => self.conform_number(stored)?,
        };
        (!stored.same_value(&after)).then_some(after)
    }

    /// number 항목의 맞춘 값(같을 수도 있다). number 가 아니면 `None`.
    fn conform_number(&self, stored: &SettingValue) -> Option<SettingValue> {
        if let Some(rule) = self.integer_rule() {
            let conformed = match stored {
                SettingValue::Integer(i) => Some(rule.conform(*i)),
                SettingValue::Float(f) => rule.conform_float(*f),
                _ => None,
            };
            return Some(match conformed {
                Some(value) => SettingValue::Integer(value),
                None => SettingValue::Integer(self.integer_default()?),
            });
        }
        let SettingsItemDecl::Number { min, max, .. } = self else {
            return None;
        };
        let rule: NumberRule = self.number_rule()?;
        let conformed = match stored {
            SettingValue::Float(f) => rule.conform(*f).map(SettingValue::Float),
            SettingValue::Integer(i) => Some(clamp_integer(*min, *max, *i)),
            _ => None,
        };
        // 맞춘 값도 유한해야 한다(유한하지 않은 경계로 끌려온 값은 다음 맞춤에서 `default` 가 되므로 지금 그렇게 둔다).
        Some(match conformed.filter(is_finite) {
            Some(value) => value,
            None => self.declared_default()?,
        })
    }
}

fn is_finite(value: &SettingValue) -> bool {
    match value {
        SettingValue::Float(f) => f.is_finite(),
        _ => true,
    }
}

/// 정수 꼴 저장값을 정수 선언 없는 number 의 경계로 끌어온다. 경계와 정확히 비교한다(2^53 밖 정수도): TOML 정수로
/// 적은 경계는 그 정수와, 실수로 적은 경계는 그 실수와 비교한다. 경계 안이면 저장값 그대로고, 끌려오면 그 경계를
/// 적은 꼴의 값(정수로 적은 경계는 정수 꼴, 실수로 적은 경계는 실수 꼴)이다. 아래 경계 뒤 위 경계 순서는
/// [`NumberRule::conform`] 과 같고, NaN 경계는 선언하지 않은 것이다.
fn clamp_integer(
    min: Option<DeclaredNumber>,
    max: Option<DeclaredNumber>,
    value: i64,
) -> SettingValue {
    let real = |d: Option<DeclaredNumber>| d.filter(|d| !d.value().is_nan());
    let mut out = SettingValue::Integer(value);
    if let Some(lo) = real(min)
        && cmp_bound(lo, &out) == Ordering::Greater
    {
        out = bound_value(lo);
    }
    if let Some(hi) = real(max)
        && cmp_bound(hi, &out) == Ordering::Less
    {
        out = bound_value(hi);
    }
    out
}

/// 경계를 지금 값(정수 꼴이거나 끌려온 경계의 실수 꼴)과 정확히 비교한다.
fn cmp_bound(bound: DeclaredNumber, value: &SettingValue) -> Ordering {
    match (bound.integer(), value) {
        (Some(b), SettingValue::Integer(v)) => b.cmp(v),
        (None, SettingValue::Integer(v)) => cmp_float_to_int(bound.value(), *v),
        (Some(b), SettingValue::Float(v)) => cmp_float_to_int(*v, b).reverse(),
        (None, SettingValue::Float(v)) => bound.value().partial_cmp(v).unwrap_or(Ordering::Equal),
        _ => Ordering::Equal,
    }
}

/// 끌려온 경계의 값. TOML 정수로 적은 경계는 그 정수다.
fn bound_value(bound: DeclaredNumber) -> SettingValue {
    match bound.integer() {
        Some(b) => SettingValue::Integer(b),
        None => SettingValue::Float(bound.value()),
    }
}

/// 플러그인의 설정 페이지 전부로 저장값을 맞춰 바뀐 항목만 선언 순서(페이지 순서, 항목 순서)로 돌려준다.
/// `stored` 는 저장 키로 그 플러그인의 원 저장값을 준다. 여러 선언이 같은 저장 키를 쓰면 선언 순서에서 처음
/// 나온 선언만 그 키를 맞춘다(`font_override` 는 다른 슬롯이라 키를 차지하지 않는다). 값은 바꾸지 않는다.
pub fn conform_pages(
    pages: &[SettingsPageContribute],
    stored: impl Fn(&str) -> Option<SettingValue>,
) -> Vec<ConformedSetting> {
    let mut claimed: HashSet<&str> = HashSet::new();
    let mut changed = Vec::new();
    for page in pages {
        for item in &page.items {
            if matches!(item, SettingsItemDecl::FontOverride { .. }) {
                continue;
            }
            let (item_id, _, storage_key) = item.common();
            if !claimed.insert(storage_key) {
                continue;
            }
            let Some(before) = stored(storage_key) else {
                continue;
            };
            if let Some(after) = item.conform_stored(Some(&before)) {
                changed.push(ConformedSetting {
                    page_id: page.id.clone(),
                    item_id: item_id.to_string(),
                    storage_key: storage_key.to_string(),
                    before,
                    after,
                });
            }
        }
    }
    changed
}

/// 플러그인의 설정 페이지에서 저장 키 `storage_key`에 선언한 기본값. 여러 선언이 같은 저장 키를 쓰면 [`conform_pages`]처럼
/// 처음 나온 선언을 본다.
pub fn declared_default(
    pages: &[SettingsPageContribute],
    storage_key: &str,
) -> Option<SettingValue> {
    pages
        .iter()
        .flat_map(|page| &page.items)
        .filter(|item| item.common().2 == storage_key)
        .find_map(SettingsItemDecl::declared_default)
}

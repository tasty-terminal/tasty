//! number 설정 항목 한 개의 선언 규칙(범위·정수)으로 값을 판정하고, 저장값을 선언에 맞춘 값으로 바꾼다.
//! 원값 판정은 값을 바꾸지 않고 어긋난 이유를 돌려준다. 맞춤은 정수 선언이면 0 쪽으로 자른 뒤 선언한
//! 경계로 끌어온다. 키가 없거나 형이 다른 저장값을 어떤 수로 볼지는 호출자가 정한다.
//! 정수 칸에 넣을 글자를 거르는 함수도 둔다. 페이지 항목 사이 관계 규칙의 선언 검증과 판정은 하위 모듈
//! `relation` 에 있다. 설정 값의 판정·변환 규칙은 쓰는 자리가 모두 이 모듈을 부른다.
//! 정수 선언 항목은 [`IntegerRule`] 이 i64 값·경계로 판정·맞춰 f64 로 바꿨다가 되돌리지 않는다(2^53 밖 정수도
//! 그대로 남는다). 2^53 안에서는 [`NumberRule`] 과 같은 결과다.
//! 플러그인을 실행하는 시점에 저장값을 선언에 맞추는 함수(항목 하나, 플러그인의 페이지 전부)는 하위 모듈
//! `conform` 에 있다.

mod conform;
mod relation;
mod value;

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Deserializer};

use crate::types::SettingsItemDecl;

pub use conform::{ConformedSetting, conform_pages, declared_default};
pub(crate) use relation::check_relation_rules;
pub use relation::{RelationMismatch, judge_relations, reset_broken_relations};
pub use value::SettingValue;

/// 매니페스트의 number 항목에 적은 수(`default`·`min`·`max`). TOML 실수 꼴(`3.0`·`1e3`·`nan`)로
/// 적었는지 남겨, 정수 선언이 실수 꼴을 거절할 수 있게 한다. TOML 정수 꼴로 적은 값은 그 정수를
/// f64 로 바꾸기 전 그대로 든다. `==`·`<` 비교는 f64 값으로 하고, 출력은 정수를 들었으면 그 정수다.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeclaredNumber {
    value: f64,
    float_literal: bool,
    integer: Option<i64>,
}

impl DeclaredNumber {
    pub fn value(self) -> f64 {
        self.value
    }

    /// TOML 실수 꼴로 적었다. 코드에서 만든 값은 `false` 다.
    pub fn float_literal(self) -> bool {
        self.float_literal
    }

    /// 정확한 정수 값. TOML 정수 꼴로 적었거나 코드에서 i64 로 정확히 나타나는 정수로 만들었을 때만
    /// 있다. 실수 꼴로 적은 값(`3.0`)은 값이 정수여도 없다.
    pub fn integer(self) -> Option<i64> {
        self.integer
    }
}

impl From<f64> for DeclaredNumber {
    fn from(value: f64) -> Self {
        Self {
            value,
            float_literal: false,
            integer: exact_i64(value),
        }
    }
}

impl From<i64> for DeclaredNumber {
    fn from(value: i64) -> Self {
        Self {
            value: value as f64,
            float_literal: false,
            integer: Some(value),
        }
    }
}

/// 2^63 (i64 의 크기 경계). f64 로 정확하다.
const TWO_POW_63: f64 = 9_223_372_036_854_775_808.0;

/// i64 로 정확히 나타나는 정수 f64 면 그 정수.
fn exact_i64(value: f64) -> Option<i64> {
    (is_whole(value) && (-TWO_POW_63..TWO_POW_63).contains(&value)).then_some(value as i64)
}

impl PartialEq for DeclaredNumber {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl PartialOrd for DeclaredNumber {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.value.partial_cmp(&other.value)
    }
}

impl fmt::Display for DeclaredNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.integer {
            Some(i) => i.fmt(f),
            None => self.value.fmt(f),
        }
    }
}

impl<'de> Deserialize<'de> for DeclaredNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = DeclaredNumber;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number")
            }
            fn visit_i64<E>(self, v: i64) -> Result<DeclaredNumber, E> {
                Ok(DeclaredNumber::from(v))
            }
            fn visit_u64<E>(self, v: u64) -> Result<DeclaredNumber, E> {
                // i64 밖 정수(TOML 은 적을 수 없다)는 정확한 정수를 들지 않는다. 정수 선언 검증이 거절한다.
                Ok(match i64::try_from(v) {
                    Ok(i) => DeclaredNumber::from(i),
                    Err(_) => DeclaredNumber {
                        value: v as f64,
                        float_literal: false,
                        integer: None,
                    },
                })
            }
            fn visit_f64<E>(self, v: f64) -> Result<DeclaredNumber, E> {
                Ok(DeclaredNumber {
                    value: v,
                    float_literal: true,
                    integer: None,
                })
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// number 항목 한 개의 판정 규칙. 선언하지 않은 경계에는 제한이 없다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberRule {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub integer: bool,
}

/// 원값 판정 결과. 두 이유는 서로 독립이라 둘 다 참일 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NumberVerdict {
    /// 정수를 선언했는데 값이 유한한 정수가 아니다.
    pub not_integer: bool,
    /// 유효 경계를 벗어났다.
    pub out_of_range: bool,
}

impl NumberVerdict {
    /// 어긋난 이유가 없다.
    pub fn fits(self) -> bool {
        !self.not_integer && !self.out_of_range
    }
}

/// 유한한 정수 값인가.
pub fn is_whole(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0
}

impl NumberRule {
    /// 유효 경계. NaN 경계는 선언하지 않은 것으로 본다. 설정 창의 끌어오기(`f64::max`·`f64::min`)가
    /// NaN 경계를 무시하는 것과 같다.
    fn bounds(&self) -> (Option<f64>, Option<f64>) {
        let real = |b: Option<f64>| b.filter(|v| !v.is_nan());
        (real(self.min), real(self.max))
    }

    /// 원값을 바꾸지 않고 판정한다. 유효 경계가 없으면 NaN 도 범위 위반이 아니다.
    pub fn judge(&self, value: f64) -> NumberVerdict {
        let (lo, hi) = self.bounds();
        let out_of_range = (lo.is_some() || hi.is_some())
            && (value.is_nan()
                || lo.is_some_and(|lo| value < lo)
                || hi.is_some_and(|hi| value > hi));
        NumberVerdict {
            not_integer: self.integer && !is_whole(value),
            out_of_range,
        }
    }

    /// 값을 선언에 맞춘다: 정수 선언이면 0 쪽으로 자르고(`trunc`), 그 뒤 유효 경계로 끌어온다.
    /// 유한하지 않은 값은 맞출 수 없어 `None` 이다.
    pub fn conform(&self, value: f64) -> Option<f64> {
        if !value.is_finite() {
            return None;
        }
        let (lo, hi) = self.bounds();
        // 정수 선언의 `-0.5` 는 `-0.0` 이 아니라 `0` 으로 맞춘다(`+ 0.0` 이 음의 0 을 지운다).
        let mut out = if self.integer {
            value.trunc() + 0.0
        } else {
            value
        };
        if let Some(lo) = lo {
            out = out.max(lo);
        }
        if let Some(hi) = hi {
            out = out.min(hi);
        }
        Some(out)
    }
}

/// 정수 선언 number 항목의 판정 규칙(정수 경로). 경계를 i64 로 들고 저장값도 i64 로 받아 f64 를 거치지
/// 않는다. 선언하지 않은 경계에는 제한이 없다. 경계를 끌어오는 순서(아래 경계 뒤 위 경계)는
/// [`NumberRule::conform`] 과 같아, 역전된 경계에서도 같은 결과다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntegerRule {
    pub min: Option<i64>,
    pub max: Option<i64>,
}

impl IntegerRule {
    /// 정수 원값을 바꾸지 않고 판정한다. 정수라 `not_integer` 는 늘 거짓이다.
    pub fn judge(&self, value: i64) -> NumberVerdict {
        NumberVerdict {
            not_integer: false,
            out_of_range: self.min.is_some_and(|lo| value < lo)
                || self.max.is_some_and(|hi| value > hi),
        }
    }

    /// 실수 원값(정수 꼴이 아닌 저장값)을 바꾸지 않고 판정한다. 경계와는 정확히 비교한다.
    /// 유효 경계가 있으면 NaN 은 범위 위반이다([`NumberRule::judge`] 와 같다).
    pub fn judge_float(&self, value: f64) -> NumberVerdict {
        let has_bound = self.min.is_some() || self.max.is_some();
        let out_of_range = if value.is_nan() {
            has_bound
        } else {
            self.min
                .is_some_and(|lo| cmp_float_to_int(value, lo) == Ordering::Less)
                || self
                    .max
                    .is_some_and(|hi| cmp_float_to_int(value, hi) == Ordering::Greater)
        };
        NumberVerdict {
            not_integer: !is_whole(value),
            out_of_range,
        }
    }

    /// 정수 값을 경계로 끌어온다.
    pub fn conform(&self, value: i64) -> i64 {
        let mut out = value;
        if let Some(lo) = self.min {
            out = out.max(lo);
        }
        if let Some(hi) = self.max {
            out = out.min(hi);
        }
        out
    }

    /// 칸에 친 글자를 맞춘다. 십진 꼴(`12`·`-12.7`·`.5`)과 지수 꼴(`9007199254740993e0`·`1.5E-3`) 모두 f64 를
    /// 거치지 않고 글자가 나타내는 수의 정수 부분을 정확히 구해 0 쪽으로 자르고, i64 밖은 자릿수·지수 크기와
    /// 관계없이 끝값으로 포화한 뒤 경계로 끌어온다. 수 글자가 아니면(`inf`·`nan` 포함) `None` 이다.
    pub fn conform_typed(&self, text: &str) -> Option<TypedInteger> {
        let (whole, lossy) = exact_typed_whole(text.trim())?;
        let value = self.conform(whole);
        Some(TypedInteger {
            value,
            adjusted: lossy || value != whole,
        })
    }

    /// 실수 저장값을 맞춘다: 0 쪽으로 자르고 i64 밖이면 i64 끝값으로 포화한 뒤 경계로 끌어온다.
    /// 결과는 정수라 음의 0 이 없다. 유한하지 않은 값은 맞출 수 없어 `None` 이다.
    pub fn conform_float(&self, value: f64) -> Option<i64> {
        // `as` 는 i64 밖 값을 끝값으로 포화한다.
        value
            .is_finite()
            .then(|| self.conform(value.trunc() as i64))
    }
}

/// 수 글자(`[+-]` 가수 `[e|E [+-] 지수]`, 가수는 숫자 `[.숫자]` 로 정수 부분이나 소수 부분 중 하나에 숫자가
/// 있다)가 나타내는 수를 0 쪽으로 자른 정수를 i64 로 포화해 돌려주고, 자르거나 포화해 그 수와 달라졌는지를 함께
/// 낸다. 수 글자가 아니면 `None`. 지수는 소수점 자리만 옮기며 큰 지수로 긴 글자를 만들지 않는다.
fn exact_typed_whole(text: &str) -> Option<(i64, bool)> {
    let (negative, body) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !digits(fraction) || (whole.is_empty() && fraction.is_empty()) {
        return None;
    }
    let shift = match exponent {
        Some(e) => parse_exponent(e)?,
        None => 0,
    };
    // 가수의 숫자를 이어 붙이고 앞의 0 을 뺀다. `point` 는 소수점이 그 숫자열의 몇 번째 뒤에 오는가다.
    let all = format!("{whole}{fraction}");
    let significant = all.trim_start_matches('0');
    if significant.is_empty() {
        return Some((0, false));
    }
    let leading_zeros = (all.len() - significant.len()) as i128;
    let point = whole.len() as i128 - leading_zeros + shift;
    let saturated_end = if negative { i64::MIN } else { i64::MAX };
    // 첫 숫자가 0 이 아니므로 정수 부분은 `point` 자리다. i64 는 19자리까지라 20자리부터는 범위 밖이다.
    if point > 19 {
        return Some((saturated_end, true));
    }
    if point <= 0 {
        return Some((0, true));
    }
    let point = point as usize;
    let (int_digits, cut) = if point >= significant.len() {
        let zeros = "0".repeat(point - significant.len());
        (format!("{significant}{zeros}"), false)
    } else {
        let (i, f) = significant.split_at(point);
        (i.to_owned(), f.bytes().any(|b| b != b'0'))
    };
    let magnitude: i128 = int_digits.parse().ok()?;
    let v = if negative { -magnitude } else { magnitude };
    let (lo, hi) = (i128::from(i64::MIN), i128::from(i64::MAX));
    Some((v.clamp(lo, hi) as i64, cut || !(lo..=hi).contains(&v)))
}

/// 지수 글자(`[+-]` 숫자)를 소수점 이동 칸 수로. 자릿수가 많은 지수는 어느 수 글자보다 큰 이동으로 묶는다
/// (그 크기면 결과가 이미 0 이거나 포화다). 숫자가 없으면 `None`.
fn parse_exponent(text: &str) -> Option<i128> {
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    const CAP: i128 = 1 << 64;
    let significant = digits.trim_start_matches('0');
    let magnitude = if significant.len() > 20 {
        CAP
    } else {
        significant.parse::<i128>().unwrap_or(0).min(CAP)
    };
    Some(if negative { -magnitude } else { magnitude })
}

/// 칸에 친 글자를 [`IntegerRule::conform_typed`] 로 맞춘 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypedInteger {
    /// 확정할 값.
    pub value: i64,
    /// 친 수와 다른 값이 됐다(자르기·포화·경계 맞춤).
    pub adjusted: bool,
}

/// NaN 이 아닌 `value` 를 i64 `bound` 와 정확히 비교한다(무한은 어느 정수보다 크거나 작다).
fn cmp_float_to_int(value: f64, bound: i64) -> Ordering {
    if value >= TWO_POW_63 {
        return Ordering::Greater;
    }
    if value < -TWO_POW_63 {
        return Ordering::Less;
    }
    // 여기서 `trunc` 는 i64 안이라 `as` 가 정확하다. 같으면 잘린 소수 부분의 부호가 정한다.
    let whole = value.trunc();
    match (whole as i64).cmp(&bound) {
        Ordering::Equal => (value - whole).partial_cmp(&0.0).unwrap_or(Ordering::Equal),
        other => other,
    }
}

/// 선언 경계 하나를 정수 경계로. 정확한 정수가 있으면 그것이다. 없으면(검증을 거치지 않은 실수 꼴)
/// 범위 안쪽 가장 가까운 정수(아래 경계는 올림, 위 경계는 내림, i64 밖은 끝값)이고 NaN 은 선언하지 않은 것이다.
fn integer_bound(d: DeclaredNumber, round: fn(f64) -> f64) -> Option<i64> {
    match d.integer() {
        Some(i) => Some(i),
        None if d.value().is_nan() => None,
        None => Some(round(d.value()) as i64),
    }
}

impl SettingsItemDecl {
    /// 정수 선언 number 항목의 정수 경로 규칙. 정수 선언이 아니거나 다른 kind 는 `None` 이다.
    pub fn integer_rule(&self) -> Option<IntegerRule> {
        match self {
            SettingsItemDecl::Number {
                min,
                max,
                integer: true,
                ..
            } => Some(IntegerRule {
                min: min.and_then(|d| integer_bound(d, f64::ceil)),
                max: max.and_then(|d| integer_bound(d, f64::floor)),
            }),
            _ => None,
        }
    }

    /// 정수 선언 number 항목의 `default` 를 정수로. 적은 정수가 있으면 그것이고, 없으면(검증을 거치지 않은
    /// 실수 꼴) 0 쪽으로 잘라 i64 로 포화한 값(NaN 은 0)이다. 어느 쪽이든 정수 경로로 경계에 맞춘다.
    /// 정수 선언이 아니거나 다른 kind 는 `None` 이다.
    pub fn integer_default(&self) -> Option<i64> {
        let rule = self.integer_rule()?;
        let SettingsItemDecl::Number { default, .. } = self else {
            return None;
        };
        Some(rule.conform(default.integer().unwrap_or(default.value() as i64)))
    }

    /// number 항목의 판정 규칙. 다른 kind 는 `None` 이다.
    pub fn number_rule(&self) -> Option<NumberRule> {
        match self {
            SettingsItemDecl::Number {
                min, max, integer, ..
            } => Some(NumberRule {
                min: min.map(DeclaredNumber::value),
                max: max.map(DeclaredNumber::value),
                integer: *integer,
            }),
            _ => None,
        }
    }
}

/// 정수 칸에 넣을 글자만 남긴다: ASCII 숫자와, 남긴 글자의 맨 앞에 오는 빼기 부호 하나. 빼기 부호는
/// 칸의 `min` 이 음수이거나 선언되지 않았을 때(아래로 열린 범위)만 받고, `min` 이 0 이상이면 다른
/// 글자처럼 뺀다. 그 밖의 글자는 뺀다(`12.7` → `127`, `1-2` → `12`). 남는 것이 없으면 빈 문자열이다.
/// 칠 때와 붙여넣을 때가 같은 규칙이다. NaN `min` 은 선언하지 않은 것으로 본다.
pub fn keep_integer_chars(text: &str, min: Option<f64>) -> String {
    let minus_allowed = min.is_none_or(|m| m.is_nan() || m < 0.0);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_digit() || (minus_allowed && c == '-' && out.is_empty()) {
            out.push(c);
        }
    }
    out
}

/// `integer = true` 인 number 항목의 `default`·`min`·`max` 가 모두 TOML 정수 꼴로 적은 값인지
/// 검증한다. 실수 꼴(`3.0`·`6.5`·`1e3`·`nan`·`inf`)은 값이 정수여도 거절한다. 크기 상한은 두지 않는다.
pub(crate) fn check_integer_declaration(
    page_id: &str,
    item_id: &str,
    item: &SettingsItemDecl,
) -> anyhow::Result<()> {
    let SettingsItemDecl::Number {
        default,
        min,
        max,
        integer: true,
        ..
    } = item
    else {
        return Ok(());
    };
    match integer_declaration_problem(*default, *min, *max) {
        Some((field, value)) => anyhow::bail!(
            "contributes.settings_pages '{page_id}' item '{item_id}': integer number {field} ({:?}) must be a TOML integer (no decimal point or exponent)",
            value.value()
        ),
        None => Ok(()),
    }
}

/// 선언 검증이 number 항목의 두 선언 값을 비교한다. 정수 선언이고 둘 다 정확한 정수면 i64 로 비교해,
/// f64 로는 같아지는 2^53 밖 정수도 가른다. 그 밖은 f64 값 비교다(NaN 이 끼면 `None`).
pub(crate) fn cmp_declared(
    a: DeclaredNumber,
    b: DeclaredNumber,
    integer: bool,
) -> Option<Ordering> {
    match (integer, a.integer(), b.integer()) {
        (true, Some(a), Some(b)) => Some(a.cmp(&b)),
        _ => a.value().partial_cmp(&b.value()),
    }
}

/// `integer = true` 선언에서 실수 꼴로 적었거나 유한한 정수가 아닌 첫 값을 `(필드 이름, 값)` 으로 돌려준다.
fn integer_declaration_problem(
    default: DeclaredNumber,
    min: Option<DeclaredNumber>,
    max: Option<DeclaredNumber>,
) -> Option<(&'static str, DeclaredNumber)> {
    [("default", Some(default)), ("min", min), ("max", max)]
        .into_iter()
        .find_map(|(name, v)| {
            v.filter(|v| v.float_literal() || !is_whole(v.value()))
                .map(|v| (name, v))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(min: Option<f64>, max: Option<f64>, integer: bool) -> NumberRule {
        NumberRule { min, max, integer }
    }

    fn verdict(not_integer: bool, out_of_range: bool) -> NumberVerdict {
        NumberVerdict {
            not_integer,
            out_of_range,
        }
    }

    /// 정수 선언 + `min = 1`: 범위만, 정수만, 둘 다, 둘 다 아님을 따로 낸다.
    #[test]
    fn judging_tells_the_two_reasons_apart() {
        let r = rule(Some(1.0), None, true);
        assert_eq!(r.judge(0.0), verdict(false, true));
        assert_eq!(r.judge(6.5), verdict(true, false));
        assert_eq!(r.judge(0.4), verdict(true, true));
        assert_eq!(r.judge(3.0), verdict(false, false));
        assert!(r.judge(3.0).fits());
    }

    /// 정수를 선언하지 않으면 소수도 정수 위반이 아니다.
    #[test]
    fn without_integer_a_fraction_is_not_a_violation() {
        assert_eq!(rule(None, None, false).judge(6.5), verdict(false, false));
        assert_eq!(
            rule(None, None, false).judge(f64::NAN),
            verdict(false, false)
        );
    }

    /// 유한하지 않은 값은 정수 위반이다. 범위 위반은 유효 경계가 있을 때만이다.
    #[test]
    fn non_finite_values_are_not_integers() {
        let free = rule(None, None, true);
        assert_eq!(free.judge(f64::NAN), verdict(true, false));
        assert_eq!(free.judge(f64::INFINITY), verdict(true, false));
        let at_least_one = rule(Some(1.0), None, true);
        assert_eq!(at_least_one.judge(f64::NAN), verdict(true, true));
        assert_eq!(at_least_one.judge(f64::INFINITY), verdict(true, false));
        assert_eq!(at_least_one.judge(f64::NEG_INFINITY), verdict(true, true));
    }

    /// NaN 경계는 먼저 걸러 선언하지 않은 것으로 본다. 반대편에 유한한 경계가 있으면 그것으로 판정한다.
    #[test]
    fn a_nan_bound_is_dropped_before_comparing() {
        let nan_only = rule(Some(f64::NAN), None, false);
        assert_eq!(nan_only.judge(f64::NAN), verdict(false, false));
        assert_eq!(nan_only.judge(-1e300), verdict(false, false));
        let nan_and_ten = rule(Some(f64::NAN), Some(10.0), false);
        assert_eq!(nan_and_ten.judge(f64::NAN), verdict(false, true));
        assert_eq!(nan_and_ten.judge(20.0), verdict(false, true));
        assert_eq!(nan_and_ten.judge(5.0), verdict(false, false));
        assert_eq!(nan_and_ten.conform(20.0), Some(10.0));
        assert_eq!(nan_and_ten.conform(-20.0), Some(-20.0));
    }

    /// 무한 경계는 유효 경계로 남아 비교한다.
    #[test]
    fn an_infinite_bound_still_compares() {
        let r = rule(Some(f64::NEG_INFINITY), Some(f64::INFINITY), false);
        assert!(r.judge(1e300).fits());
        assert_eq!(r.judge(f64::NAN), verdict(false, true));
    }

    /// 정수 선언이면 0 쪽으로 자른 뒤 경계로 끌어온다. 정수 선언이 없으면 경계 맞춤만 한다.
    #[test]
    fn conforming_truncates_toward_zero_then_clamps() {
        let free = rule(None, None, true);
        assert_eq!(free.conform(6.5), Some(6.0));
        assert_eq!(free.conform(6.9), Some(6.0));
        assert_eq!(free.conform(-2.5), Some(-2.0));
        assert_eq!(free.conform(-2.9), Some(-2.0));
        assert_eq!(free.conform(6.4), Some(6.0));
        assert_eq!(
            free.conform(9_007_199_254_740_993.0),
            Some(9_007_199_254_740_992.0)
        );
        let one_to_ten = rule(Some(1.0), Some(10.0), true);
        assert_eq!(one_to_ten.conform(0.4), Some(1.0));
        assert_eq!(one_to_ten.conform(1.4), Some(1.0));
        assert_eq!(one_to_ten.conform(10.6), Some(10.0));
        assert_eq!(one_to_ten.conform(-0.9), Some(1.0));
        assert_eq!(rule(Some(1.0), None, false).conform(0.4), Some(1.0));
        assert_eq!(rule(None, Some(500.0), false).conform(9999.5), Some(500.0));
        assert_eq!(rule(None, None, false).conform(6.5), Some(6.5));
        assert_eq!(free.conform(f64::INFINITY), None);
        assert_eq!(free.conform(f64::NAN), None);
    }

    /// 유한한 값이면 판정에 이유가 없는 것과 맞춘 값이 원값과 같은 것이 같다.
    #[test]
    fn a_finite_value_fits_exactly_when_conforming_keeps_it() {
        let rules = [
            rule(None, None, false),
            rule(None, None, true),
            rule(Some(1.0), None, true),
            rule(None, Some(500.0), false),
            rule(Some(-3.0), Some(3.0), true),
            rule(Some(f64::NAN), Some(10.0), true),
        ];
        let values = [
            -1e12, -3.5, -2.5, -0.4, 0.0, 0.4, 1.0, 1.4, 2.0, 6.5, 9999.0, 1e15,
        ];
        for r in rules {
            for v in values {
                assert_eq!(r.judge(v).fits(), r.conform(v) == Some(v), "{r:?} {v}");
            }
        }
    }

    fn literal(value: f64) -> DeclaredNumber {
        DeclaredNumber {
            value,
            float_literal: true,
            integer: None,
        }
    }

    /// 선언 검증이 쓰는 확인은 default → min → max 순으로, 실수 꼴로 적었거나 정수가 아닌 첫 값을 낸다.
    #[test]
    fn the_declaration_check_names_the_first_float_or_non_whole_field() {
        let int = DeclaredNumber::from;
        assert_eq!(
            integer_declaration_problem(int(3.0), Some(int(1.0)), Some(int(10.0))),
            None
        );
        assert_eq!(integer_declaration_problem(int(0.0), None, None), None);
        let (field, value) =
            integer_declaration_problem(literal(12.0), None, None).expect("12.0 literal");
        assert_eq!((field, value.value()), ("default", 12.0));
        let (field, _) =
            integer_declaration_problem(int(3.0), Some(literal(1.0)), None).expect("1.0 literal");
        assert_eq!(field, "min");
        let (field, _) =
            integer_declaration_problem(int(3.0), None, Some(int(10.5))).expect("non-whole max");
        assert_eq!(field, "max");
        let (field, value) =
            integer_declaration_problem(int(3.0), Some(int(f64::NAN)), None).expect("nan min");
        assert_eq!(field, "min");
        assert!(value.value().is_nan());
    }

    /// 적은 꼴은 값 비교·출력에 들지 않는다.
    #[test]
    fn a_declared_number_compares_and_prints_by_value() {
        assert_eq!(literal(3.0), DeclaredNumber::from(3.0));
        assert!(literal(2.0) < DeclaredNumber::from(3.0));
        assert_eq!(literal(100.0).to_string(), "100");
        assert!(literal(1.0).float_literal());
        assert!(!DeclaredNumber::from(1.0).float_literal());
    }

    /// 아래로 열린 칸(`min` 없음·음수)은 숫자와 맨 앞 빼기 부호 하나만 남긴다. 남는 것이 없으면 빈 문자열이다.
    #[test]
    fn integer_fields_keep_only_digits_and_a_leading_minus() {
        for min in [None, Some(-5.0), Some(f64::NAN)] {
            for (typed, kept) in [
                ("12", "12"),
                ("-12", "-12"),
                ("-12.7", "-127"),
                ("12.7", "127"),
                ("12.0", "120"),
                ("-1e3", "-13"),
                ("1-2", "12"),
                ("--5", "-5"),
                ("x-5", "-5"),
                (" 7 px", "7"),
                ("-", "-"),
                ("１２", ""),
                ("abc", ""),
                ("", ""),
                ("inf", ""),
                ("NaN", ""),
            ] {
                assert_eq!(keep_integer_chars(typed, min), kept, "{min:?} {typed:?}");
            }
        }
    }

    /// `min` 이 0 이상인 칸은 맨 앞 빼기 부호도 다른 글자처럼 뺀다.
    #[test]
    fn integer_fields_with_a_non_negative_min_drop_every_minus() {
        for min in [Some(0.0), Some(1.0)] {
            for (typed, kept) in [
                ("12", "12"),
                ("-12", "12"),
                ("-12.7", "127"),
                ("1-2", "12"),
                ("--5", "5"),
                ("-", ""),
                ("-abc", ""),
            ] {
                assert_eq!(keep_integer_chars(typed, min), kept, "{min:?} {typed:?}");
            }
        }
    }

    /// number 항목만 규칙이 있다.
    #[test]
    fn only_number_items_have_a_rule() {
        let number = SettingsItemDecl::Number {
            id: "n".into(),
            label_key: "l".into(),
            storage_key: "n".into(),
            default: 3.0.into(),
            min: Some(1.0.into()),
            max: None,
            suffix_key: None,
            integer: true,
        };
        assert_eq!(number.number_rule(), Some(rule(Some(1.0), None, true)));
        let toggle = SettingsItemDecl::Toggle {
            id: "t".into(),
            label_key: "l".into(),
            storage_key: "t".into(),
            default: false,
        };
        assert_eq!(toggle.number_rule(), None);
    }

    /// 2^53 (이 위의 정수는 f64 로 모두 나타나지 않는다).
    const P53: i64 = 9_007_199_254_740_992;

    fn int_rule(min: Option<i64>, max: Option<i64>) -> IntegerRule {
        IntegerRule { min, max }
    }

    /// 정수 경로와 범위 1(f64)의 대조. 2^53 안에서 경계와 입력이 모두 f64 로 정확한 사례만 본다:
    /// 실수 맞춤 결과, 실수 판정, 정수 입력의 판정이 [`NumberRule`] 과 같다.
    #[test]
    fn the_integer_path_agrees_with_the_float_rule_inside_two_pow_53() {
        let bounds = [
            (None, None),
            (Some(1), Some(10)),
            (Some(-3), Some(3)),
            (Some(0), None),
            (None, Some(-5)),
            (Some(10), Some(1)),
            (Some(-P53), Some(P53)),
        ];
        let floats = [
            -1e15,
            -10.6,
            -3.5,
            -2.5,
            -0.9,
            -0.5,
            -0.0,
            0.0,
            0.4,
            1.0,
            1.4,
            9.9,
            10.0,
            10.6,
            6.5,
            1e15,
            -9_007_199_254_740_992.0,
            9_007_199_254_740_992.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        let ints = [
            -P53, -1_000_000, -11, -3, -1, 0, 1, 3, 10, 11, 1_000_000, P53,
        ];
        for (min, max) in bounds {
            let ir = int_rule(min, max);
            let fr = rule(min.map(|v| v as f64), max.map(|v| v as f64), true);
            for v in floats {
                assert_eq!(
                    ir.conform_float(v).map(|i| i as f64),
                    fr.conform(v),
                    "{ir:?} {v}"
                );
                assert_eq!(ir.judge_float(v), fr.judge(v), "{ir:?} {v}");
            }
            for v in ints {
                assert_eq!(
                    ir.conform(v) as f64,
                    fr.conform(v as f64).unwrap(),
                    "{ir:?} {v}"
                );
                assert_eq!(ir.judge(v), fr.judge(v as f64), "{ir:?} {v}");
            }
        }
    }

    /// 정수 경로의 정확한 기대값: 2^53 밖 정수, i64 양 끝, 한 칸 차이의 경계, 작은 입력에 걸리는 큰 경계.
    #[test]
    fn the_integer_path_keeps_exact_integers() {
        let free = int_rule(None, None);
        for v in [P53 + 1, -(P53 + 1), i64::MAX, i64::MIN, 0] {
            assert_eq!(free.conform(v), v);
            assert!(free.judge(v).fits());
        }
        let up_to = int_rule(None, Some(P53));
        assert_eq!(up_to.conform(P53 + 1), P53);
        assert_eq!(up_to.judge(P53 + 1), verdict(false, true));
        assert!(up_to.judge(P53).fits());
        let from = int_rule(Some(P53 + 2), None);
        assert_eq!(from.conform(P53 + 1), P53 + 2);
        assert_eq!(from.judge(P53 + 1), verdict(false, true));
        let far_below = int_rule(None, Some(-(P53 + 1)));
        assert_eq!(far_below.conform(0), -(P53 + 1));
        assert_eq!(far_below.conform_float(0.0), Some(-(P53 + 1)));
        assert_eq!(far_below.judge(0), verdict(false, true));
        let ends = int_rule(Some(i64::MIN), Some(i64::MAX));
        assert_eq!(ends.conform(i64::MAX), i64::MAX);
        assert_eq!(ends.conform(i64::MIN), i64::MIN);
    }

    /// 실수 저장값은 0 쪽으로 잘라 i64 끝값으로 포화한 뒤 맞춘다. 음의 0 은 남지 않는다. 경계와는 정확히 비교한다.
    #[test]
    fn a_float_value_saturates_to_i64_and_compares_exactly() {
        let free = int_rule(None, None);
        assert_eq!(free.conform_float(1e30), Some(i64::MAX));
        assert_eq!(free.conform_float(-1e30), Some(i64::MIN));
        assert_eq!(free.conform_float(-0.5), Some(0));
        assert_eq!(free.conform_float(f64::NAN), None);
        assert_eq!(free.conform_float(f64::NEG_INFINITY), None);
        assert_eq!(free.judge_float(1e30), verdict(false, false));
        assert_eq!(free.judge_float(f64::NAN), verdict(true, false));
        // f64 로는 같은 수(2^53)가 되는 경계 2^53+1 을 넘지 않는다.
        let up_to = int_rule(None, Some(P53 + 1));
        assert!(up_to.judge_float(9_007_199_254_740_992.0).fits());
        assert_eq!(
            up_to.judge_float(9_007_199_254_740_994.0),
            verdict(false, true)
        );
        let below = int_rule(None, Some(P53 - 1));
        assert_eq!(
            below.judge_float(9_007_199_254_740_992.0),
            verdict(false, true)
        );
        assert_eq!(
            int_rule(Some(-10), None).judge_float(-10.5),
            verdict(true, true)
        );
        assert_eq!(
            int_rule(None, Some(10)).judge_float(10.5),
            verdict(true, true)
        );
        assert_eq!(
            int_rule(None, Some(10)).judge_float(9.5),
            verdict(true, false)
        );
        assert_eq!(
            int_rule(Some(1), None).judge_float(f64::NAN),
            verdict(true, true)
        );
        // 범위 1 의 정수 맞춤도 음의 0 을 내지 않는다.
        let zero = rule(None, None, true).conform(-0.5).expect("finite");
        assert!(zero == 0.0 && zero.is_sign_positive());
    }

    /// 정수 선언의 경계는 적은 정수 그대로 규칙이 된다. 정수 선언이 아니면 정수 경로가 없다.
    #[test]
    fn an_integer_declaration_keeps_its_literal_bounds() {
        let number = |min: Option<DeclaredNumber>, max: Option<DeclaredNumber>, integer| {
            SettingsItemDecl::Number {
                id: "n".into(),
                label_key: "l".into(),
                storage_key: "n".into(),
                default: 0i64.into(),
                min,
                max,
                suffix_key: None,
                integer,
            }
        };
        let big = DeclaredNumber::from(P53 + 1);
        assert_eq!(big.integer(), Some(P53 + 1));
        assert_eq!(big.to_string(), "9007199254740993");
        assert_eq!(
            number(Some((-5i64).into()), Some(big), true).integer_rule(),
            Some(int_rule(Some(-5), Some(P53 + 1)))
        );
        assert_eq!(number(None, Some(big), false).integer_rule(), None);
        // 실수 꼴(검증을 거치지 않은 선언)은 범위 안쪽 정수로, NaN 은 없는 경계로 본다.
        assert_eq!(
            number(Some(literal(-0.5)), Some(literal(10.5)), true).integer_rule(),
            Some(int_rule(Some(0), Some(10)))
        );
        assert_eq!(
            number(Some(literal(f64::NAN)), Some(literal(f64::INFINITY)), true).integer_rule(),
            Some(int_rule(None, Some(i64::MAX)))
        );
        assert_eq!(DeclaredNumber::from(3.0).integer(), Some(3));
        assert_eq!(literal(3.0).integer(), None);
        assert_eq!(DeclaredNumber::from(1e19).integer(), None);
    }

    /// 친 글자: 정수 꼴은 정확히, 수 꼴은 잘라서 맞추고 친 수와 다른지 낸다. 수가 아니면 `None` 이다.
    #[test]
    fn typed_text_conforms_on_the_integer_path() {
        let up_to = int_rule(None, Some(P53 + 1));
        let typed = |r: IntegerRule, t: &str| r.conform_typed(t).map(|v| (v.value, v.adjusted));
        assert_eq!(typed(up_to, "9007199254740993"), Some((P53 + 1, false)));
        assert_eq!(typed(up_to, " 9007199254740994 "), Some((P53 + 1, true)));
        assert_eq!(typed(up_to, "12.0"), Some((12, false)));
        assert_eq!(typed(up_to, "12.7"), Some((12, true)));
        assert_eq!(typed(up_to, "-0.5"), Some((0, true)));
        let free = int_rule(None, None);
        assert_eq!(
            typed(free, "99999999999999999999999"),
            Some((i64::MAX, true))
        );
        assert_eq!(typed(free, "-9223372036854775808"), Some((i64::MIN, false)));
        assert_eq!(typed(free, "1e30"), Some((i64::MAX, true)));
        for not_a_number in [
            "", "-", ".", "-.", "1.2.3", "abc", "inf", "NaN", "infinity", "1e", "e5", "1e+",
            "1e5.0", ".e1", "1ee1",
        ] {
            assert_eq!(typed(free, not_a_number), None, "{not_a_number:?}");
        }
        assert_eq!(typed(free, ".5"), Some((0, true)));
        assert_eq!(typed(free, "+7."), Some((7, false)));
    }

    /// 2^53 밖 소수 꼴은 f64 로 반올림하지 않고 글자의 정수 부분을 0 쪽으로 자른다.
    #[test]
    fn a_typed_fraction_beyond_two_pow_53_truncates_exactly() {
        let typed = |r: IntegerRule, t: &str| r.conform_typed(t).map(|v| (v.value, v.adjusted));
        let free = int_rule(None, None);
        assert_eq!(typed(free, "9007199254740993.5"), Some((P53 + 1, true)));
        assert_eq!(typed(free, "-9007199254740993.9"), Some((-(P53 + 1), true)));
        assert_eq!(typed(free, "9007199254740993.000"), Some((P53 + 1, false)));
        let up_to = int_rule(None, Some(P53));
        assert_eq!(typed(up_to, "9007199254740993.5"), Some((P53, true)));
    }

    /// 지수 꼴도 f64 를 거치지 않는다: 지수로 소수점만 옮겨 정확한 정수 부분을 자르고, i64 밖은 지수 크기와
    /// 관계없이 끝값으로 포화한다. 보정 표시는 글자가 나타내는 정확한 수와 결과가 다를 때만 참이다.
    #[test]
    fn a_typed_exponent_converts_exactly() {
        let typed = |r: IntegerRule, t: &str| r.conform_typed(t).map(|v| (v.value, v.adjusted));
        let free = int_rule(None, None);
        assert_eq!(typed(free, "9007199254740993e0"), Some((P53 + 1, false)));
        assert_eq!(typed(free, "1.5e0"), Some((1, true)));
        assert_eq!(typed(free, "1e-5"), Some((0, true)));
        assert_eq!(typed(free, "1e999"), Some((i64::MAX, true)));
        assert_eq!(typed(free, "-1e999"), Some((i64::MIN, true)));
        assert_eq!(
            typed(free, "1e99999999999999999999999999999"),
            Some((i64::MAX, true))
        );
        assert_eq!(
            typed(free, "1e-99999999999999999999999999999"),
            Some((0, true))
        );
        assert_eq!(typed(free, "1.5E1"), Some((15, false)));
        assert_eq!(typed(free, "12e-1"), Some((1, true)));
        assert_eq!(typed(free, "-2.5e+0"), Some((-2, true)));
        assert_eq!(typed(free, "90071992547409930e-1"), Some((P53 + 1, false)));
        assert_eq!(typed(free, "0e999"), Some((0, false)));
        assert_eq!(typed(free, "-0.0e5"), Some((0, false)));
        assert_eq!(
            typed(free, "9223372036854775807e0"),
            Some((i64::MAX, false))
        );
        assert_eq!(typed(free, "9223372036854775808e0"), Some((i64::MAX, true)));
        assert_eq!(
            typed(free, "-9.223372036854775808e18"),
            Some((i64::MIN, false))
        );
        let bounded = int_rule(Some(-3), Some(10));
        assert_eq!(typed(bounded, "1e999"), Some((10, true)));
        assert_eq!(typed(bounded, "-1e999"), Some((-3, true)));
    }

    /// i128 로도 읽히지 않는 긴 정수 꼴은 표시값으로 되돌리지 않고 i64 끝값으로 포화한 뒤 경계에 맞춘다.
    #[test]
    fn a_typed_integer_beyond_i128_saturates() {
        let typed = |r: IntegerRule, t: &str| r.conform_typed(t).map(|v| (v.value, v.adjusted));
        let huge = format!("1{}", "0".repeat(309));
        let free = int_rule(None, None);
        assert_eq!(typed(free, &huge), Some((i64::MAX, true)));
        assert_eq!(typed(free, &format!("-{huge}")), Some((i64::MIN, true)));
        assert_eq!(typed(free, &format!("{huge}.5")), Some((i64::MAX, true)));
        let bounded = int_rule(Some(-3), Some(10));
        assert_eq!(typed(bounded, &huge), Some((10, true)));
        assert_eq!(typed(bounded, &format!("-{huge}")), Some((-3, true)));
        // 앞의 0 은 자릿수에 들지 않는다.
        assert_eq!(
            typed(free, &format!("{}12", "0".repeat(60))),
            Some((12, false))
        );
    }

    /// 정수 선언의 `default` 는 적은 정수 그대로고, 실수 꼴이면 잘라 맞춘다.
    #[test]
    fn the_integer_default_is_the_written_integer() {
        let number = |default: DeclaredNumber, max: Option<DeclaredNumber>, integer| {
            SettingsItemDecl::Number {
                id: "n".into(),
                label_key: "l".into(),
                storage_key: "n".into(),
                default,
                min: None,
                max,
                suffix_key: None,
                integer,
            }
        };
        let big = DeclaredNumber::from(P53 + 1);
        assert_eq!(number(big, None, true).integer_default(), Some(P53 + 1));
        assert_eq!(number(literal(6.5), None, true).integer_default(), Some(6));
        assert_eq!(
            number(literal(1e30), Some(10i64.into()), true).integer_default(),
            Some(10)
        );
        assert_eq!(number(big, None, false).integer_default(), None);
    }

    /// 선언 검증의 비교는 정수 선언에서 정확한 정수로, 그 밖은 f64 값으로 한다.
    #[test]
    fn the_declaration_compares_integers_exactly() {
        let a = DeclaredNumber::from(P53 + 1);
        let b = DeclaredNumber::from(P53);
        assert_eq!(cmp_declared(a, b, true), Some(Ordering::Greater));
        assert_eq!(cmp_declared(a, b, false), Some(Ordering::Equal));
        assert_eq!(cmp_declared(literal(f64::NAN), b, true), None);
    }
}

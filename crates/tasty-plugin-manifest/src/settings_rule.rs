//! number 설정 항목 한 개의 선언 규칙(범위·정수)으로 값을 판정하고, 저장값을 선언에 맞춘 값으로 바꾼다.
//! 원값 판정은 값을 바꾸지 않고 어긋난 이유를 돌려준다. 맞춤은 정수 선언이면 0 쪽으로 자른 뒤 선언한
//! 경계로 끌어온다. 키가 없거나 형이 다른 저장값을 어떤 수로 볼지는 호출자가 정한다.
//! 정수 칸에 넣을 글자를 거르는 함수도 둔다. 설정 값의 판정·변환 규칙은 쓰는 자리가 모두 이 모듈을 부른다.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Deserializer};

use crate::types::SettingsItemDecl;

/// 매니페스트의 number 항목에 적은 수(`default`·`min`·`max`). TOML 실수 꼴(`3.0`·`1e3`·`nan`)로
/// 적었는지 남겨, 정수 선언이 실수 꼴을 거절할 수 있게 한다. 비교·출력은 값으로만 한다.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeclaredNumber {
    value: f64,
    float_literal: bool,
}

impl DeclaredNumber {
    pub fn value(self) -> f64 {
        self.value
    }

    /// TOML 실수 꼴로 적었다. 코드에서 만든 값은 `false` 다.
    pub fn float_literal(self) -> bool {
        self.float_literal
    }
}

impl From<f64> for DeclaredNumber {
    fn from(value: f64) -> Self {
        Self {
            value,
            float_literal: false,
        }
    }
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
        self.value.fmt(f)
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
                Ok(DeclaredNumber::from(v as f64))
            }
            fn visit_u64<E>(self, v: u64) -> Result<DeclaredNumber, E> {
                Ok(DeclaredNumber::from(v as f64))
            }
            fn visit_f64<E>(self, v: f64) -> Result<DeclaredNumber, E> {
                Ok(DeclaredNumber {
                    value: v,
                    float_literal: true,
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
        let mut out = if self.integer { value.trunc() } else { value };
        if let Some(lo) = lo {
            out = out.max(lo);
        }
        if let Some(hi) = hi {
            out = out.min(hi);
        }
        Some(out)
    }
}

impl SettingsItemDecl {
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
}

//! 저장값을 선언에 맞추는 함수(`SettingsItemDecl::conform_stored`, `conform_pages`)의 시험. 판정 조건의 정본이다.

use std::collections::HashMap;

use super::*;
use crate::types::{SettingsItemDecl, SettingsPageContribute};

const P53: i64 = 1 << 53;

fn item(src: &str) -> SettingsItemDecl {
    toml::from_str(src).expect("item fixture")
}

fn number(extra: &str) -> SettingsItemDecl {
    item(&format!(
        "kind = \"number\"\nid = \"n\"\nlabel_key = \"x.n\"\nstorage_key = \"n\"\n{extra}"
    ))
}

fn toggle() -> SettingsItemDecl {
    item("kind = \"toggle\"\nid = \"t\"\nlabel_key = \"x.t\"\nstorage_key = \"t\"\ndefault = true")
}

fn select() -> SettingsItemDecl {
    item(
        r#"kind = "select"
id = "s"
label_key = "x.s"
storage_key = "s"
default = "a"
options = [{ value = "a", label_key = "x.a" }, { value = "b", label_key = "x.b" }]"#,
    )
}

fn conform(decl: &SettingsItemDecl, stored: SettingValue) -> Option<SettingValue> {
    decl.conform_stored(Some(&stored))
}

use SettingValue::{Bool, Float, Integer, String as Text};

fn text(s: &str) -> SettingValue {
    Text(s.to_string())
}

/// 같은 값 비교: 형까지 같아야 하고 같은 NaN 둘은 같다. 맞춤의 "바뀌었는가"와 본체의 비교 자리가 쓴다.
#[test]
fn same_value_needs_the_same_form_and_takes_two_nans_as_equal() {
    assert!(Float(f64::NAN).same_value(&Float(f64::NAN)));
    assert!(Float(f64::INFINITY).same_value(&Float(f64::INFINITY)));
    assert!(Float(0.0).same_value(&Float(-0.0)));
    assert!(!Float(f64::NAN).same_value(&Float(1.0)));
    assert!(!Integer(1).same_value(&Float(1.0)));
    assert!(Integer(P53 + 1).same_value(&Integer(P53 + 1)));
    assert!(!Integer(P53 + 1).same_value(&Integer(P53)));
    assert!(text("a").same_value(&text("a")));
    assert!(!Bool(true).same_value(&text("true")));
}

#[test]
fn a_missing_stored_value_is_left_missing() {
    for decl in [
        toggle(),
        select(),
        number("default = 1"),
        number("default = 1\ninteger = true"),
    ] {
        assert_eq!(decl.conform_stored(None), None);
    }
}

#[test]
fn a_toggle_of_another_type_takes_the_default() {
    let decl = toggle();
    assert_eq!(conform(&decl, Bool(false)), None);
    assert_eq!(conform(&decl, Integer(1)), Some(Bool(true)));
    assert_eq!(conform(&decl, text("true")), Some(Bool(true)));
    assert_eq!(conform(&decl, Float(f64::NAN)), Some(Bool(true)));
}

#[test]
fn a_select_outside_its_options_takes_the_default() {
    let decl = select();
    assert_eq!(conform(&decl, text("b")), None);
    assert_eq!(conform(&decl, text("c")), Some(text("a")));
    assert_eq!(conform(&decl, text("")), Some(text("a")));
    assert_eq!(conform(&decl, Bool(true)), Some(text("a")));
    assert_eq!(conform(&decl, Integer(1)), Some(text("a")));
}

#[test]
fn a_number_without_integer_is_clamped_and_unusable_values_take_the_default() {
    let decl = number("default = 50.0\nmin = 0.0\nmax = 100.0");
    assert_eq!(conform(&decl, Float(50.5)), None);
    assert_eq!(conform(&decl, Float(150.0)), Some(Float(100.0)));
    assert_eq!(conform(&decl, Float(-3.0)), Some(Float(0.0)));
    for unusable in [
        Float(f64::NAN),
        Float(f64::INFINITY),
        Float(f64::NEG_INFINITY),
        text("50"),
        Bool(true),
    ] {
        assert_eq!(
            conform(&decl, unusable.clone()),
            Some(Float(50.0)),
            "{unusable:?}"
        );
    }
    // 손으로 적은 TOML 정수는 경계 안이면 그 꼴 그대로, 밖이면 맞춘 수다.
    assert_eq!(conform(&decl, Integer(20)), None);
    assert_eq!(conform(&decl, Integer(120)), Some(Float(100.0)));
    assert_eq!(conform(&decl, Integer(-1)), Some(Float(0.0)));
}

#[test]
fn an_integer_declared_number_truncates_then_clamps_into_the_integer_form() {
    let decl = number("default = 3\nmin = -5\nmax = 10\ninteger = true");
    assert_eq!(conform(&decl, Integer(7)), None);
    assert_eq!(conform(&decl, Integer(20)), Some(Integer(10)));
    assert_eq!(conform(&decl, Integer(-9)), Some(Integer(-5)));
    assert_eq!(conform(&decl, Float(7.9)), Some(Integer(7)));
    assert_eq!(conform(&decl, Float(-4.9)), Some(Integer(-4)));
    assert_eq!(conform(&decl, Float(-7.9)), Some(Integer(-5)));
    assert_eq!(conform(&decl, Float(-0.5)), Some(Integer(0)));
    assert_eq!(conform(&decl, Float(12.0)), Some(Integer(10)));
    // 정수 값이라도 실수 꼴이면 정수 꼴로 바꾼다.
    assert_eq!(conform(&decl, Float(7.0)), Some(Integer(7)));
    for unusable in [
        Float(f64::NAN),
        Float(f64::INFINITY),
        text("7"),
        Bool(false),
    ] {
        assert_eq!(
            conform(&decl, unusable.clone()),
            Some(Integer(3)),
            "{unusable:?}"
        );
    }
}

#[test]
fn integer_values_keep_their_exact_value_beyond_two_pow_53() {
    let free = number("default = 0\ninteger = true");
    for kept in [P53 + 1, i64::MAX, i64::MIN, -(P53 + 1)] {
        assert_eq!(conform(&free, Integer(kept)), None, "{kept}");
    }
    assert_eq!(conform(&free, Float(1e30)), Some(Integer(i64::MAX)));
    assert_eq!(conform(&free, Float(-1e30)), Some(Integer(i64::MIN)));

    let capped = number("default = 0\nmax = 9007199254740993\ninteger = true");
    assert_eq!(conform(&capped, Integer(P53 + 1)), None);
    assert_eq!(conform(&capped, Integer(P53 + 2)), Some(Integer(P53 + 1)));
    let floored = number("default = 9007199254740993\nmin = 9007199254740993\ninteger = true");
    assert_eq!(conform(&floored, Integer(P53)), Some(Integer(P53 + 1)));
    assert_eq!(conform(&floored, Integer(P53 + 1)), None);
    assert_eq!(conform(&floored, text("x")), Some(Integer(P53 + 1)));
    let ends = number(&format!(
        "default = 0\nmin = {}\nmax = {}\ninteger = true",
        i64::MIN,
        i64::MAX
    ));
    assert_eq!(conform(&ends, Integer(i64::MIN)), None);
    assert_eq!(conform(&ends, Integer(i64::MAX)), None);

    // 정수 선언 없는 항목도 정수 꼴 저장값을 경계와 정확히 비교한다(f64 로는 같은 수다).
    let float_cap = number("default = 0.0\nmax = 9007199254740992.0");
    assert_eq!(conform(&float_cap, Integer(P53)), None);
    assert_eq!(
        conform(&float_cap, Integer(P53 + 1)),
        Some(Float(P53 as f64))
    );
}

/// 정수 선언 없는 number 에 TOML 정수로 적은 경계는 f64 로 바꾸지 않은 그 정수와 비교하고, 끌려오면 그 정수다.
/// `9007199254740993` 은 f64 로 `9007199254740992`, `9007199254740995` 는 `9007199254740996` 이 되는 경계다.
#[test]
fn a_toml_integer_bound_of_a_number_without_integer_is_compared_exactly() {
    let capped = number("default = 0\nmax = 9007199254740993");
    assert_eq!(conform(&capped, Integer(P53 + 1)), None);
    assert_eq!(conform(&capped, Integer(P53 + 2)), Some(Integer(P53 + 1)));
    let odd_cap = number("default = 0\nmax = 9007199254740995");
    assert_eq!(conform(&odd_cap, Integer(P53 + 3)), None);
    assert_eq!(conform(&odd_cap, Integer(P53 + 4)), Some(Integer(P53 + 3)));
    let floored = number("default = 9007199254740995\nmin = 9007199254740995");
    assert_eq!(conform(&floored, Integer(P53 + 3)), None);
    assert_eq!(conform(&floored, Integer(P53 + 2)), Some(Integer(P53 + 3)));
    // 실수 저장값은 그대로 실수 경로다.
    assert_eq!(
        conform(&odd_cap, Float(1e300)),
        Some(Float(9007199254740995_i64 as f64))
    );
    // 끌어온 정수는 다시 맞춰도 바뀌지 않는다.
    assert_eq!(conform(&odd_cap, Integer(P53 + 3)), None);
}

/// 맞춘 수(바뀌지 않았으면 저장값)를 f64 로.
fn conformed_number(stored: f64, after: Option<SettingValue>) -> f64 {
    match after {
        None => stored,
        Some(Float(v)) => v,
        Some(Integer(i)) => i as f64,
        Some(other) => panic!("수가 아닌 결과 {other:?}"),
    }
}

#[test]
fn the_number_branch_matches_number_rule_conform_inside_two_pow_53() {
    let decls = [
        number("default = 0.0"),
        number("default = 0.0\nmin = -2.5\nmax = 7.25"),
        number("default = 1\nmin = -3\nmax = 9\ninteger = true"),
        number("default = 1\ninteger = true"),
        number("default = 0\nmin = -9007199254740992\nmax = 9007199254740992\ninteger = true"),
    ];
    let values = [
        0.0,
        -0.0,
        0.5,
        -0.5,
        2.0,
        7.25,
        7.3,
        -2.5,
        -2.6,
        8.99,
        9.0,
        9.5,
        -3.0,
        -3.7,
        1e15 + 0.5,
        -1e15,
        9007199254740992.0,
        -9007199254740992.0,
    ];
    for decl in &decls {
        let rule = decl.number_rule().expect("number");
        for v in values {
            let want = rule.conform(v).expect("유한한 값");
            let got = conformed_number(v, conform(decl, Float(v)));
            assert_eq!(got, want, "{decl:?} {v}");
        }
    }
}

fn page(src: &str) -> SettingsPageContribute {
    toml::from_str(src).expect("page fixture")
}

/// 페이지 둘. 첫 페이지: toggle `t`, select `s`, number `n`(0~10), font_override(저장 키 `n`, 다른 슬롯).
/// 둘째 페이지: 첫 페이지와 같은 저장 키 `n` 을 쓰는 select, 정수 선언 number `i`.
fn pages() -> Vec<SettingsPageContribute> {
    vec![
        page(
            r#"id = "one"
title_key = "x.one"
category = "plugin"
[[items]]
kind = "toggle"
id = "t"
label_key = "x.t"
storage_key = "t"
default = true
[[items]]
kind = "select"
id = "s"
label_key = "x.s"
storage_key = "s"
default = "a"
options = [{ value = "a", label_key = "x.a" }, { value = "b", label_key = "x.b" }]
[[items]]
kind = "font_override"
id = "f"
label_key = "x.f"
storage_key = "n"
[[items]]
kind = "number"
id = "n"
label_key = "x.n"
storage_key = "n"
default = 5.0
min = 0.0
max = 10.0
"#,
        ),
        page(
            r#"id = "two"
title_key = "x.two"
category = "plugin"
[[items]]
kind = "select"
id = "dup"
label_key = "x.dup"
storage_key = "n"
default = "a"
options = [{ value = "a", label_key = "x.a" }]
[[items]]
kind = "number"
id = "i"
label_key = "x.i"
storage_key = "i"
default = 2
max = 4
integer = true
"#,
        ),
    ]
}

fn run(
    pages: &[SettingsPageContribute],
    values: &HashMap<String, SettingValue>,
) -> Vec<ConformedSetting> {
    conform_pages(pages, |key| values.get(key).cloned())
}

fn values(pairs: &[(&str, SettingValue)]) -> HashMap<String, SettingValue> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn changed(
    page: &str,
    item: &str,
    key: &str,
    before: SettingValue,
    after: SettingValue,
) -> ConformedSetting {
    ConformedSetting {
        page_id: page.to_string(),
        item_id: item.to_string(),
        storage_key: key.to_string(),
        before,
        after,
    }
}

#[test]
fn the_page_function_reports_only_changed_declared_items_in_declaration_order() {
    let pages = pages();
    let stored = values(&[
        ("t", Bool(false)),
        ("s", text("zzz")),
        ("n", Float(12.0)),
        ("i", Float(3.9)),
        ("undeclared", Float(f64::NAN)),
    ]);
    assert_eq!(
        run(&pages, &stored),
        vec![
            changed("one", "s", "s", text("zzz"), text("a")),
            changed("one", "n", "n", Float(12.0), Float(10.0)),
            changed("two", "i", "i", Float(3.9), Integer(3)),
        ]
    );
    let fitting = values(&[
        ("t", Bool(true)),
        ("s", text("b")),
        ("n", Float(7.0)),
        ("i", Integer(4)),
    ]);
    assert_eq!(run(&pages, &fitting), Vec::new());
    assert_eq!(run(&pages, &HashMap::new()), Vec::new());
}

#[test]
fn a_shared_storage_key_is_conformed_by_its_first_declaration_only() {
    let pages = pages();
    // 첫 선언(number `n`)에는 맞고 뒤 선언(select `dup`)에는 어긋나는 값: 바꾸지 않는다.
    assert_eq!(run(&pages, &values(&[("n", Float(5.0))])), Vec::new());
    // 첫 선언에 어긋나면 첫 선언으로 맞춘다.
    assert_eq!(
        run(&pages, &values(&[("n", text("a"))])),
        vec![changed("one", "n", "n", text("a"), Float(5.0))]
    );
}

/// 바뀐 항목을 저장값에 반영한다.
fn apply(values: &mut HashMap<String, SettingValue>, changes: &[ConformedSetting]) {
    for c in changes {
        values.insert(c.storage_key.clone(), c.after.clone());
    }
}

/// 유한하지 않은 경계·`default` 를 가진 정수 선언 없는 number 항목 넷(`a`~`d`).
fn non_finite_pages() -> Vec<SettingsPageContribute> {
    vec![page(
        r#"id = "p"
title_key = "x.p"
category = "plugin"
[[items]]
kind = "number"
id = "a"
label_key = "x.a"
storage_key = "a"
default = nan
min = inf
[[items]]
kind = "number"
id = "b"
label_key = "x.b"
storage_key = "b"
default = inf
[[items]]
kind = "number"
id = "c"
label_key = "x.c"
storage_key = "c"
default = 1.0
min = nan
max = nan
[[items]]
kind = "number"
id = "d"
label_key = "x.d"
storage_key = "d"
default = -inf
max = -inf
"#,
    )]
}

/// 다시 맞추기 시험의 한 경우: 선언 쪽과 저장값.
type Case = (
    Vec<SettingsPageContribute>,
    Vec<(&'static str, SettingValue)>,
);

#[test]
fn conforming_again_changes_nothing() {
    let non_finite = non_finite_pages();
    let cases: Vec<Case> = vec![
        (
            pages(),
            vec![
                ("t", Integer(3)),
                ("s", Bool(true)),
                ("n", Float(f64::NAN)),
                ("i", Float(1e300)),
            ],
        ),
        (pages(), vec![("n", text("b")), ("i", Integer(i64::MIN))]),
        (
            non_finite.clone(),
            vec![
                ("a", Float(5.0)),
                ("b", text("x")),
                ("c", Float(f64::INFINITY)),
                ("d", Float(-1.0)),
            ],
        ),
        (
            non_finite.clone(),
            vec![
                ("a", Float(f64::NAN)),
                ("b", Float(f64::INFINITY)),
                ("c", Float(3.0)),
            ],
        ),
    ];
    for (pages, start) in cases {
        let mut stored = values(&start);
        let first = run(&pages, &stored);
        apply(&mut stored, &first);
        assert_eq!(run(&pages, &stored), Vec::new(), "{start:?} → {first:?}");
    }
}

/// `min = inf, default = nan` 의 유한한 저장값은 첫 맞춤에서 바로 `default`(NaN) 에 닿는다.
#[test]
fn a_value_pulled_to_an_infinite_bound_takes_the_default_at_once() {
    let first = run(&non_finite_pages(), &values(&[("a", Float(5.0))]));
    assert_eq!(first.len(), 1);
    assert!(
        matches!(first[0].after, Float(v) if v.is_nan()),
        "{first:?}"
    );
}

/// 같은 유한하지 않은 값(NaN 끼리 포함)은 바뀐 것이 아니다.
#[test]
fn the_same_non_finite_value_is_not_a_change() {
    let pages = non_finite_pages();
    assert_eq!(run(&pages, &values(&[("a", Float(f64::NAN))])), Vec::new());
    assert_eq!(
        run(&pages, &values(&[("b", Float(f64::INFINITY))])),
        Vec::new()
    );
}

/// 저장 키를 함께 쓰면 처음 선언의 기본값이다.
#[test]
fn the_first_declaration_gives_the_default_of_a_storage_key() {
    let pages = [page(
        r#"
id = "p"
title_key = "x.p"
category = "plugin"

[[items]]
kind = "number"
id = "size"
label_key = "x.size"
storage_key = "size"
default = 14.0

[[items]]
kind = "toggle"
id = "first"
label_key = "x.first"
storage_key = "shared"
default = true

[[items]]
kind = "toggle"
id = "second"
label_key = "x.second"
storage_key = "shared"
default = false
"#,
    )];
    for (key, expected) in [
        ("size", Some(Float(14.0))),
        ("shared", Some(Bool(true))),
        ("undeclared", None),
    ] {
        assert_eq!(declared_default(&pages, key), expected, "{key}");
    }
}

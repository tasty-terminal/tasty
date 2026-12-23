//! 설정 페이지 관계 규칙(`[[contributes.settings_pages.rules]]`)의 읽기·선언 검증 시험.

use super::*;

fn parse(src: &str) -> anyhow::Result<Manifest> {
    let m: Manifest = toml::from_str(src)?;
    m.validate()?;
    Ok(m)
}

/// codex 설정 페이지 꼴: 정책 select 둘(`approval`·`sandbox`, 기본값 `inherit`), 우회 toggle
/// `auto_bypass`(기본값 거짓), 참조할 수 없는 number·font_override 항목 하나씩. `approval` 은
/// 항목 id 와 저장 키가 다르다. 페이지 id 는 `x` 다. 뒤에 규칙 줄을 붙인다.
fn relation_manifest(rules: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.tasty.x"
        name = "X"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.settings_pages]]
        id = "x"
        title_key = "settings.subtab.x"
        category = "plugin"

        [[contributes.settings_pages.items]]
        kind = "select"
        id = "approval"
        label_key = "x.approval"
        storage_key = "default_approval_policy"
        default = "inherit"
        options = [
            {{ value = "inherit", label_key = "x.inherit" }},
            {{ value = "on-request", label_key = "x.on_request" }},
            {{ value = "never", label_key = "x.never" }},
        ]

        [[contributes.settings_pages.items]]
        kind = "select"
        id = "sandbox"
        label_key = "x.sandbox"
        storage_key = "sandbox"
        default = "inherit"
        options = [
            {{ value = "inherit", label_key = "x.inherit" }},
            {{ value = "read-only", label_key = "x.read_only" }},
            {{ value = "workspace-write", label_key = "x.workspace_write" }},
            {{ value = "danger-full-access", label_key = "x.full" }},
        ]

        [[contributes.settings_pages.items]]
        kind = "toggle"
        id = "auto_bypass"
        label_key = "x.auto_bypass"
        storage_key = "auto_bypass"
        default = false

        [[contributes.settings_pages.items]]
        kind = "number"
        id = "warn"
        label_key = "x.warn"
        storage_key = "warn"
        default = 6.0
        min = 1.0

        [[contributes.settings_pages.items]]
        kind = "font_override"
        id = "font"
        label_key = "x.font"
        storage_key = "font"
{rules}
    "#
    )
}

/// codex 의 관계: 우회를 켜면 두 정책이 `inherit` 이어야 한다.
const CODEX_RULE: &str = r#"
        [[contributes.settings_pages.rules]]
        id = "bypass-needs-inherit"
        message_key = "x.rule.bypass"
        when = { item = "auto_bypass", equals = true }
        require = [
            { item = "approval", equals = "inherit" },
            { item = "sandbox", equals = "inherit" },
        ]
"#;

/// 규칙 하나를 `when`·`require` 줄로 만든다.
fn one_rule(when: &str, require: &str) -> String {
    format!(
        r#"
        [[contributes.settings_pages.rules]]
        id = "r"
        message_key = "x.rule"
        when = {when}
        require = {require}
"#
    )
}

fn rules_of(m: &Manifest) -> &[SettingsRuleDecl] {
    &m.contributes.settings_pages[0].rules
}

/// R-T1: codex 의 관계를 적은 페이지가 읽히고 검증을 통과한다.
#[test]
fn settings_pages_rules_codex_relation_parses_and_validates() {
    let m = parse(&relation_manifest(CODEX_RULE)).expect("codex relation should validate");
    let rules = rules_of(&m);
    assert_eq!(rules.len(), 1);
    let rule = &rules[0];
    assert_eq!(rule.id, "bypass-needs-inherit");
    assert_eq!(rule.message_key, "x.rule.bypass");
    assert_eq!(rule.when.item, "auto_bypass");
    assert_eq!(rule.when.equals, Some(toml::Value::Boolean(true)));
    assert!(rule.when.one_of.is_none());
    let required: Vec<_> = rule.require.iter().map(|c| c.item.as_str()).collect();
    assert_eq!(required, ["approval", "sandbox"]);
    assert_eq!(
        rule.require[0].equals,
        Some(toml::Value::String("inherit".into()))
    );
}

/// R-T2: `rules` 가 없는 기존 입력은 빈 목록으로 읽히고 그대로 통과한다.
#[test]
fn settings_pages_without_rules_read_an_empty_list() {
    let m = parse(&relation_manifest("")).expect("page without rules should validate");
    assert!(rules_of(&m).is_empty());
}

/// R-T3(읽기): 필수 필드가 없거나 꼴이 표·배열이 아니면 매니페스트 읽기(serde)에서 실패한다.
#[test]
fn settings_pages_rules_malformed_shapes_fail_to_read() {
    let when = r#"{ item = "auto_bypass", equals = true }"#;
    let require = r#"[{ item = "approval", equals = "inherit" }]"#;
    let cases = [
        (
            "missing id",
            format!(
                "\n        [[contributes.settings_pages.rules]]\n        message_key = \"k\"\n        when = {when}\n        require = {require}\n"
            ),
        ),
        (
            "missing message_key",
            format!(
                "\n        [[contributes.settings_pages.rules]]\n        id = \"r\"\n        when = {when}\n        require = {require}\n"
            ),
        ),
        (
            "missing when",
            format!(
                "\n        [[contributes.settings_pages.rules]]\n        id = \"r\"\n        message_key = \"k\"\n        require = {require}\n"
            ),
        ),
        (
            "missing require",
            format!(
                "\n        [[contributes.settings_pages.rules]]\n        id = \"r\"\n        message_key = \"k\"\n        when = {when}\n"
            ),
        ),
        (
            "require not an array",
            one_rule(when, r#"{ item = "approval", equals = "inherit" }"#),
        ),
        ("when not a table", one_rule(r#""auto_bypass""#, require)),
        (
            "require entry not a table",
            one_rule(when, r#"["approval"]"#),
        ),
        ("when without item", one_rule("{ equals = true }", require)),
        (
            "require entry without item",
            one_rule(when, r#"[{ equals = "inherit" }]"#),
        ),
    ];
    for (name, rules) in cases {
        let read = toml::from_str::<Manifest>(&relation_manifest(&rules));
        assert!(read.is_err(), "{name}: should fail to read");
    }
}

/// R-T3(검증): 읽기는 통과하고 `validate` 가 기존 꼴 문구(`contributes.settings_pages 'x' …`)로 거절한다.
/// 참조·형·선택지 검사는 `when` 과 `require` 에서 따로 거절한다.
#[test]
fn settings_pages_rules_invalid_declarations_fail_validation() {
    let bypass = r#"{ item = "auto_bypass", equals = true }"#;
    let inherit = r#"[{ item = "approval", equals = "inherit" }]"#;
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "bad rule id",
            CODEX_RULE.replace("bypass-needs-inherit", "Bypass"),
            "invalid contributes.settings_pages 'x' rule id 'Bypass'",
        ),
        (
            "duplicate rule id",
            format!("{CODEX_RULE}{CODEX_RULE}"),
            "rule 'bypass-needs-inherit' declared twice",
        ),
        (
            "empty message_key",
            CODEX_RULE.replace("\"x.rule.bypass\"", "\"\""),
            "rule 'bypass-needs-inherit': message_key must not be empty",
        ),
        (
            "empty require",
            one_rule(bypass, "[]"),
            "rule 'r': require must list at least one condition",
        ),
        (
            "when sets both",
            one_rule(
                r#"{ item = "auto_bypass", equals = true, one_of = [true] }"#,
                inherit,
            ),
            "rule 'r': when must set only one of equals and one_of",
        ),
        (
            "require sets neither",
            one_rule(bypass, r#"[{ item = "approval" }]"#),
            "rule 'r': require[0] must set equals or one_of",
        ),
        (
            "when sets neither",
            one_rule(r#"{ item = "auto_bypass" }"#, inherit),
            "rule 'r': when must set equals or one_of",
        ),
        (
            "empty one_of in require",
            one_rule(bypass, r#"[{ item = "approval", one_of = [] }]"#),
            "rule 'r': require[0] one_of must not be empty",
        ),
        (
            "boolean one_of in when",
            one_rule(r#"{ item = "auto_bypass", one_of = true }"#, inherit),
            "rule 'r': when one_of must be an array",
        ),
        (
            "string one_of in require",
            one_rule(bypass, r#"[{ item = "approval", one_of = "inherit" }]"#),
            "rule 'r': require[0] one_of must be an array",
        ),
        (
            "unknown item in when",
            one_rule(r#"{ item = "nope", equals = true }"#, inherit),
            "rule 'r': when refers to item 'nope', which is not on this page",
        ),
        (
            "unknown item in require",
            one_rule(
                bypass,
                r#"[{ item = "default_approval_policy", equals = "inherit" }]"#,
            ),
            "rule 'r': require[0] refers to item 'default_approval_policy', which is not on this page",
        ),
        (
            "number in when",
            one_rule(r#"{ item = "warn", equals = 6.0 }"#, inherit),
            "rule 'r': when refers to item 'warn'; a rule may refer only to toggle and select items",
        ),
        (
            "number in require",
            one_rule(bypass, r#"[{ item = "warn", equals = 6.0 }]"#),
            "rule 'r': require[0] refers to item 'warn'; a rule may refer only to toggle and select items",
        ),
        (
            "font_override in when",
            one_rule(r#"{ item = "font", equals = "x" }"#, inherit),
            "rule 'r': when refers to item 'font'; a rule may refer only to toggle and select items",
        ),
        (
            "font_override in require",
            one_rule(bypass, r#"[{ item = "font", equals = "x" }]"#),
            "rule 'r': require[0] refers to item 'font'; a rule may refer only to toggle and select items",
        ),
        (
            "string for toggle in when",
            one_rule(r#"{ item = "auto_bypass", equals = "true" }"#, inherit),
            "rule 'r': when value \"true\" for toggle item 'auto_bypass' must be a boolean",
        ),
        (
            "string for toggle in require",
            one_rule(
                r#"{ item = "approval", equals = "never" }"#,
                r#"[{ item = "auto_bypass", one_of = [false, "no"] }]"#,
            ),
            "rule 'r': require[0] value \"no\" for toggle item 'auto_bypass' must be a boolean",
        ),
        (
            "boolean for select in when",
            one_rule(
                r#"{ item = "approval", equals = true }"#,
                r#"[{ item = "auto_bypass", equals = false }]"#,
            ),
            "rule 'r': when value true for select item 'approval' must be a string",
        ),
        (
            "boolean for select in require",
            one_rule(bypass, r#"[{ item = "approval", equals = true }]"#),
            "rule 'r': require[0] value true for select item 'approval' must be a string",
        ),
        (
            "value outside the options in when",
            one_rule(
                r#"{ item = "approval", one_of = ["never", "sometimes"] }"#,
                r#"[{ item = "auto_bypass", equals = false }]"#,
            ),
            "rule 'r': when value 'sometimes' is not among the options of select item 'approval'",
        ),
        (
            "value outside the options in require",
            one_rule(bypass, r#"[{ item = "sandbox", equals = "" }]"#),
            "rule 'r': require[0] value '' is not among the options of select item 'sandbox'",
        ),
        (
            "when and require on the same item",
            one_rule(
                r#"{ item = "approval", equals = "never" }"#,
                r#"[{ item = "sandbox", equals = "inherit" }, { item = "approval", equals = "inherit" }]"#,
            ),
            "rule 'r': require[1] refers to item 'approval', the same item as when",
        ),
        (
            "defaults break the rule",
            one_rule(
                r#"{ item = "auto_bypass", equals = false }"#,
                r#"[{ item = "sandbox", equals = "inherit" }, { item = "approval", one_of = ["never", "on-request"] }]"#,
            ),
            "rule 'r': the declared defaults break the rule (require on approval)",
        ),
    ];
    for (name, rules, expected) in cases {
        let text = relation_manifest(&rules);
        let m = toml::from_str::<Manifest>(&text)
            .unwrap_or_else(|e| panic!("{name}: should read, got {e}"));
        let err = m
            .validate()
            .expect_err(&format!("{name}: should fail validation"))
            .to_string();
        assert!(
            err.contains("contributes.settings_pages 'x' ") && err.contains(expected),
            "{name}: unexpected error: {err}"
        );
    }
}

/// R-T4: `equals`·`one_of` 각각, 여러 `require`, 여러 규칙이 통과한다.
#[test]
fn settings_pages_rules_valid_declarations_pass() {
    let one_of = one_rule(
        r#"{ item = "approval", one_of = ["never", "on-request"] }"#,
        r#"[{ item = "sandbox", one_of = ["inherit", "read-only"] }]"#,
    );
    let toggle_one_of = one_rule(
        r#"{ item = "sandbox", equals = "danger-full-access" }"#,
        r#"[{ item = "auto_bypass", one_of = [false] }]"#,
    );
    let two_rules = format!(
        "{CODEX_RULE}{}",
        one_rule(
            r#"{ item = "approval", equals = "never" }"#,
            r#"[{ item = "sandbox", one_of = ["read-only", "inherit"] }, { item = "auto_bypass", equals = false }]"#,
        )
    );
    for (name, rules, count) in [
        ("equals with two requires", CODEX_RULE.to_string(), 1),
        ("one_of on select", one_of, 1),
        ("one_of on toggle", toggle_one_of, 1),
        ("two rules", two_rules, 2),
    ] {
        let m = parse(&relation_manifest(&rules)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(rules_of(&m).len(), count, "{name}");
    }
}

// ── 저장값 판정(`judge_relations`) ──

fn s(v: &str) -> SettingValue {
    SettingValue::String(v.into())
}

fn b(v: bool) -> SettingValue {
    SettingValue::Bool(v)
}

/// 저장 키 → 원 저장값 조회. 목록에 없는 키는 없다.
fn store(pairs: &[(&str, SettingValue)]) -> impl Fn(&str) -> Option<SettingValue> + use<> {
    let map: std::collections::HashMap<String, SettingValue> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    move |key| map.get(key).cloned()
}

fn first_page(m: &Manifest) -> &SettingsPageContribute {
    &m.contributes.settings_pages[0]
}

fn item<'m>(m: &'m Manifest, id: &str) -> &'m SettingsItemDecl {
    first_page(m)
        .items
        .iter()
        .find(|i| i.common().0 == id)
        .expect("item on page")
}

fn unmet(found: &[RelationMismatch]) -> Vec<(&str, Vec<&str>)> {
    found
        .iter()
        .map(|r| {
            (
                r.rule_id.as_str(),
                r.unmet_items.iter().map(String::as_str).collect(),
            )
        })
        .collect()
}

/// R-T5: 유효 값은 키 없음·형 불일치면 `default`, select 선택지 밖 문자열은 그대로다. 관계 판정은 원
/// 저장값 조회만 받아 이 규칙으로 판정한다(호출자가 기본값을 넣지 않는다).
#[test]
fn effective_values_fall_back_to_defaults_only_for_missing_or_mistyped_values() {
    let m = parse(&relation_manifest(CODEX_RULE)).expect("valid");
    let toggle = item(&m, "auto_bypass");
    let select = item(&m, "approval");
    let number = item(&m, "warn");
    let font = item(&m, "font");
    assert_eq!(toggle.effective_value(None), Some(b(false)));
    assert_eq!(toggle.effective_value(Some(&s("true"))), Some(b(false)));
    assert_eq!(toggle.effective_value(Some(&b(true))), Some(b(true)));
    assert_eq!(select.effective_value(None), Some(s("inherit")));
    assert_eq!(select.effective_value(Some(&b(true))), Some(s("inherit")));
    assert_eq!(select.effective_value(Some(&s(""))), Some(s("")));
    assert_eq!(select.effective_value(Some(&s("never"))), Some(s("never")));
    assert_eq!(number.effective_value(None), Some(SettingValue::Float(6.0)));
    assert_eq!(
        number.effective_value(Some(&SettingValue::Integer(3))),
        Some(SettingValue::Integer(3))
    );
    assert_eq!(
        number.effective_value(Some(&s("3"))),
        Some(SettingValue::Float(6.0))
    );
    assert_eq!(font.effective_value(Some(&s("x"))), None);

    let page = first_page(&m);
    // 우회만 켜고 정책은 키 없음·형 불일치: 둘 다 기본값 inherit 으로 판정되어 맞다.
    let fits = judge_relations(
        page,
        store(&[("auto_bypass", b(true)), ("sandbox", b(true))]),
    );
    assert!(fits.is_empty(), "{fits:?}");
    // 선택지 밖 빈 문자열은 그대로 판정되어 어긋난다.
    let found = judge_relations(
        page,
        store(&[("auto_bypass", b(true)), ("default_approval_policy", s(""))]),
    );
    assert_eq!(unmet(&found), [("bypass-needs-inherit", vec!["approval"])]);
}

/// R-T5: 정수 선언 number 의 기본값은 적은 정수 그대로다. 2^53 + 1 은 f64 로 바꾸면 2^53 이 되므로,
/// 매니페스트 읽기·검증을 거친 선언에서 키 없음·형 불일치 둘 다 원래 정수를 얻는지 본다.
#[test]
fn a_big_integer_default_stays_exact_for_missing_or_mistyped_values() {
    const BIG: i64 = 9_007_199_254_740_993;
    let m = parse(
        r#"
        manifest_version = 1
        id = "com.tasty.x"
        name = "X"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.settings_pages]]
        id = "x"
        title_key = "settings.subtab.x"
        category = "plugin"

        [[contributes.settings_pages.items]]
        kind = "number"
        id = "count"
        label_key = "settings.x.count"
        storage_key = "count"
        integer = true
        default = 9007199254740993
        "#,
    )
    .expect("valid");
    let count = item(&m, "count");
    assert_eq!(
        count.effective_value(None),
        Some(SettingValue::Integer(BIG))
    );
    assert_eq!(
        count.effective_value(Some(&s("1"))),
        Some(SettingValue::Integer(BIG))
    );
    assert_eq!(
        count.effective_value(Some(&b(true))),
        Some(SettingValue::Integer(BIG))
    );
}

/// R-T6: codex 선언에 24 조합(승인 3 × 샌드박스 4 × 우회 2)을 모두 넣어 조합마다 결과와 거짓인
/// require 항목을 대조한다. 어긋남 11, 맞음 13.
#[test]
fn every_codex_combination_is_judged_on_its_own() {
    let m = parse(&relation_manifest(CODEX_RULE)).expect("valid");
    let page = first_page(&m);
    let approvals = ["inherit", "on-request", "never"];
    let sandboxes = [
        "inherit",
        "read-only",
        "workspace-write",
        "danger-full-access",
    ];
    let mut broken = 0;
    let mut kept = 0;
    for approval in approvals {
        for sandbox in sandboxes {
            for bypass in [false, true] {
                let found = judge_relations(
                    page,
                    store(&[
                        ("default_approval_policy", s(approval)),
                        ("sandbox", s(sandbox)),
                        ("auto_bypass", b(bypass)),
                    ]),
                );
                let mut expected = Vec::new();
                if bypass && approval != "inherit" {
                    expected.push("approval");
                }
                if bypass && sandbox != "inherit" {
                    expected.push("sandbox");
                }
                let case = format!("{approval} {sandbox} {bypass}");
                if expected.is_empty() {
                    assert!(found.is_empty(), "{case}: {found:?}");
                    kept += 1;
                } else {
                    assert_eq!(
                        unmet(&found),
                        [("bypass-needs-inherit", expected)],
                        "{case}"
                    );
                    broken += 1;
                }
            }
        }
    }
    assert_eq!((broken, kept), (11, 13));
}

/// 같은 저장 키 `shared` 를 쓰는 두 toggle(`a` 기본값 거짓, `b` 기본값 참)과 규칙
/// "`b` 가 참이면 `a` 는 거짓".
const SHARED_KEY_PAGE: &str = r#"
        manifest_version = 1
        id = "com.tasty.x"
        name = "X"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.settings_pages]]
        id = "x"
        title_key = "settings.subtab.x"
        category = "plugin"

        [[contributes.settings_pages.items]]
        kind = "toggle"
        id = "a"
        label_key = "x.a"
        storage_key = "shared"
        default = false

        [[contributes.settings_pages.items]]
        kind = "toggle"
        id = "b"
        label_key = "x.b"
        storage_key = "shared"
        default = true

        [[contributes.settings_pages.rules]]
        id = "b-needs-not-a"
        message_key = "x.rule"
        when = { item = "b", equals = true }
        require = [{ item = "a", equals = false }]
"#;

/// R-T7: 키가 일부만 없는 조합, 항목 id 와 저장 키가 다른 항목의 조회, 같은 저장 키를 쓰는 두 항목의
/// 항목별 유효 값.
#[test]
fn values_are_looked_up_by_storage_key_and_resolved_per_item() {
    let m = parse(&relation_manifest(CODEX_RULE)).expect("valid");
    let page = first_page(&m);
    // 승인은 키 없음(기본값 inherit), 샌드박스는 저장값: 샌드박스만 어긋난다.
    let found = judge_relations(
        page,
        store(&[("auto_bypass", b(true)), ("sandbox", s("read-only"))]),
    );
    assert_eq!(unmet(&found), [("bypass-needs-inherit", vec!["sandbox"])]);
    // 승인 항목의 저장값은 저장 키로 찾는다. 항목 id 와 같은 키의 값은 보지 않는다.
    let found = judge_relations(
        page,
        store(&[
            ("auto_bypass", b(true)),
            ("default_approval_policy", s("never")),
            ("approval", s("inherit")),
        ]),
    );
    assert_eq!(unmet(&found), [("bypass-needs-inherit", vec!["approval"])]);

    // Validate external declarations before use. The lower-level evaluator also
    // handles unchecked pages supplied directly by a caller.
    assert!(parse(SHARED_KEY_PAGE).is_err());
    let m: Manifest = toml::from_str(SHARED_KEY_PAGE).unwrap();
    let page = first_page(&m);
    // 키 없음과 형 불일치: a 는 거짓, b 는 참(각자 기본값)이라 맞다.
    assert!(judge_relations(page, store(&[])).is_empty());
    assert!(judge_relations(page, store(&[("shared", s("on"))])).is_empty());
    // 정상 저장값은 두 항목이 함께 본다.
    assert_eq!(
        unmet(&judge_relations(page, store(&[("shared", b(true))]))),
        [("b-needs-not-a", vec!["a"])]
    );
    assert!(judge_relations(page, store(&[("shared", b(false))])).is_empty());
}

/// R-T8: 규칙 없는 페이지는 빈 결과, 다른 페이지의 같은 항목 id·저장 키는 섞이지 않는다. 결과는 선언
/// 순서이고, 값 사본은 그 규칙에 든 항목의 유효 값이다.
#[test]
fn results_follow_declaration_order_and_copy_the_rule_values() {
    let none = parse(&relation_manifest("")).expect("valid");
    assert!(
        judge_relations(
            first_page(&none),
            store(&[("auto_bypass", b(true)), ("sandbox", s("read-only"))])
        )
        .is_empty()
    );

    // 규칙 id 순서와 반대로 선언한 두 규칙.
    let rules = format!(
        "{}{CODEX_RULE}",
        r#"
        [[contributes.settings_pages.rules]]
        id = "z-never-needs-read-only"
        message_key = "x.rule.z"
        when = { item = "approval", equals = "never" }
        require = [{ item = "sandbox", one_of = ["read-only", "inherit"] }]
"#
    );
    let m = parse(&relation_manifest(&rules)).expect("valid");
    let page = first_page(&m);
    let found = judge_relations(
        page,
        store(&[
            ("auto_bypass", b(true)),
            ("default_approval_policy", s("never")),
            ("sandbox", s("workspace-write")),
        ]),
    );
    assert_eq!(
        unmet(&found),
        [
            ("z-never-needs-read-only", vec!["sandbox"]),
            ("bypass-needs-inherit", vec!["approval", "sandbox"]),
        ]
    );
    assert_eq!(found[0].message_key, "x.rule.z");
    assert_eq!(
        found[0].values,
        [
            ("approval".to_string(), s("never")),
            ("sandbox".to_string(), s("workspace-write")),
        ]
    );
    // 키가 없던 우회 항목도 유효 값(저장값 참)으로 사본에 든다. 승인은 저장 키의 값이다.
    assert_eq!(
        found[1].values,
        [
            ("auto_bypass".to_string(), b(true)),
            ("approval".to_string(), s("never")),
            ("sandbox".to_string(), s("workspace-write")),
        ]
    );
    // 같은 규칙이 다른 값으로 어긋나면 사본이 달라진다.
    let again = judge_relations(
        page,
        store(&[("auto_bypass", b(true)), ("sandbox", s("read-only"))]),
    );
    assert_eq!(unmet(&again), [("bypass-needs-inherit", vec!["sandbox"])]);
    assert_eq!(
        again[0].values,
        [
            ("auto_bypass".to_string(), b(true)),
            ("approval".to_string(), s("inherit")),
            ("sandbox".to_string(), s("read-only")),
        ]
    );
    assert_ne!(again[0].values, found[1].values);

    // 같은 항목 id와 다른 저장 키를 쓰는 다른 페이지는 자기 조회로만 판정한다.
    let two_pages = format!(
        "{}{}",
        relation_manifest(CODEX_RULE),
        r#"
        [[contributes.settings_pages]]
        id = "y"
        title_key = "settings.subtab.y"
        category = "plugin"

        [[contributes.settings_pages.items]]
        kind = "toggle"
        id = "auto_bypass"
        label_key = "y.auto_bypass"
        storage_key = "other_bypass"
        default = false
"#
    );
    let m = parse(&two_pages).expect("two pages validate");
    let bypassed = store(&[("auto_bypass", b(true)), ("sandbox", s("read-only"))]);
    assert_eq!(m.contributes.settings_pages.len(), 2);
    assert!(judge_relations(&m.contributes.settings_pages[1], &bypassed).is_empty());
    assert_eq!(
        unmet(&judge_relations(
            &m.contributes.settings_pages[0],
            &bypassed
        )),
        [("bypass-needs-inherit", vec!["sandbox"])]
    );
}

#[test]
fn settings_reject_non_finite_number_declarations() {
    for field in ["default", "min", "max"] {
        for value in ["nan", "inf", "-inf"] {
            let src = relation_manifest("").replace(
                "default = 6.0\n        min = 1.0",
                &format!("{field} = {value}"),
            );
            let manifest: Manifest = toml::from_str(&src).unwrap();
            let error = manifest.validate().unwrap_err().to_string();
            assert!(error.contains(field) && error.contains("finite"), "{error}");
        }
    }
}

#[test]
fn settings_reject_reused_storage_keys_within_and_across_pages() {
    let src = relation_manifest("");
    let duplicate = src.replace("storage_key = \"warn\"", "storage_key = \"auto_bypass\"");
    let extra = r#"
[[contributes.settings_pages]]
id = "other"
title_key = "x.other"
category = "plugin"
[[contributes.settings_pages.items]]
kind = "toggle"
id = "other"
label_key = "x.other"
storage_key = "auto_bypass"
default = false
"#;
    for doc in [duplicate, format!("{src}{extra}")] {
        let manifest: Manifest = toml::from_str(&doc).unwrap();
        let error = manifest.validate().unwrap_err().to_string();
        assert!(
            error.contains("storage_key") && error.contains("auto_bypass"),
            "{error}"
        );
    }
}

// ── 어긋난 규칙의 항목을 기본값으로 돌리기(`reset_broken_relations`) ──

/// toggle 항목 `(id, default)` 과 규칙 `(when 이 참, require 항목, 그 값)` 으로 만든 페이지.
fn toggles(items: &[(&str, bool)], rules: &[(&str, &str, bool)]) -> SettingsPageContribute {
    let mut text = String::from("id = \"p\"\ntitle_key = \"x.p\"\ncategory = \"plugin\"\n");
    for (id, default) in items {
        text += &format!(
            "[[items]]\nkind = \"toggle\"\nid = \"{id}\"\nlabel_key = \"x\"\nstorage_key = \"k_{id}\"\ndefault = {default}\n"
        );
    }
    for (when, item, value) in rules {
        text += &format!(
            "[[rules]]\nid = \"{when}-{item}\"\nmessage_key = \"x\"\nwhen = {{ item = \"{when}\", equals = true }}\nrequire = [{{ item = \"{item}\", equals = {value} }}]\n"
        );
    }
    let page = toml::from_str(&text).expect("page");
    crate::settings_rule::check_relation_rules(&page).expect("the defaults keep every rule");
    page
}

#[test]
fn only_the_unmet_items_of_a_broken_rule_go_back_to_their_defaults() {
    let m = parse(&relation_manifest(CODEX_RULE)).expect("valid");
    let stored = store(&[
        ("auto_bypass", b(true)),
        ("default_approval_policy", s("never")),
        ("warn", SettingValue::Integer(9)),
    ]);
    let reset = reset_broken_relations(first_page(&m), stored);
    let expected = [("default_approval_policy".to_owned(), s("inherit"))];
    assert_eq!(reset.into_iter().collect::<Vec<_>>(), expected);
    // 맞는 규칙은 아무것도 돌리지 않는다.
    let sound = store(&[("default_approval_policy", s("never"))]);
    assert!(reset_broken_relations(first_page(&m), sound).is_empty());
}

#[test]
fn a_rule_broken_by_a_reset_is_followed() {
    // on → safe, safe → log. safe 를 돌리면 log 가 꺼진 값이라 두 번째 규칙이 새로 어긋난다.
    let page = toggles(
        &[("on", false), ("safe", true), ("log", true)],
        &[("on", "safe", true), ("safe", "log", true)],
    );
    let stored = store(&[("k_on", b(true)), ("k_safe", b(false)), ("k_log", b(false))]);
    let reset = reset_broken_relations(&page, stored);
    let expected = [
        ("k_log".to_owned(), b(true)),
        ("k_safe".to_owned(), b(true)),
    ];
    assert_eq!(reset.into_iter().collect::<Vec<_>>(), expected);
}

/// `require` 의 기본값이 조건과 다르면 `when` 의 항목도 돌린다. 다른 규칙의 `when` 은 그대로다.
#[test]
fn when_goes_back_only_if_the_required_defaults_do_not_satisfy_the_rule() {
    let page = toggles(
        &[
            ("fast", false),
            ("cache", false),
            ("on", false),
            ("safe", true),
        ],
        &[("fast", "cache", true), ("on", "safe", true)],
    );
    let stored = store(&[
        ("k_fast", b(true)),
        ("k_cache", b(false)),
        ("k_on", b(true)),
        ("k_safe", b(false)),
    ]);
    let reset = reset_broken_relations(&page, stored);
    let expected = [
        ("k_fast".to_owned(), b(false)),
        ("k_safe".to_owned(), b(true)),
    ];
    assert_eq!(reset.into_iter().collect::<Vec<_>>(), expected);
}

/// 규칙 하나를 고치면 맞던 규칙이 깨지고, 그 규칙은 `when` 까지 돌려야 풀린다.
#[test]
fn a_rule_broken_by_fixing_another_can_need_its_when_reset() {
    let page = toggles(
        &[("a", false), ("b", false), ("x", true)],
        &[("a", "x", true), ("b", "x", false)],
    );
    let stored = store(&[("k_a", b(true)), ("k_b", b(true)), ("k_x", b(false))]);
    assert_eq!(
        unmet(&judge_relations(&page, &stored)),
        [("a-x", vec!["x"])]
    );
    let reset = reset_broken_relations(&page, stored);
    let expected = [("k_b".to_owned(), b(false)), ("k_x".to_owned(), b(true))];
    assert_eq!(reset.into_iter().collect::<Vec<_>>(), expected);
}

/// 기본값이 모든 규칙에 맞는 선언이면 저장값이 무엇이든 끝난 뒤 어긋난 규칙이 없다. 규칙 셋이 항목을 나눠 쓴다.
#[test]
fn every_combination_ends_with_all_rules_kept() {
    let ids = ["a", "b", "c", "d"];
    let conditions = [("a", "b", true), ("b", "c", false), ("c", "d", true)];
    for defaults in 0..16u32 {
        let bit = |bits: u32, i: usize| bits >> i & 1 == 1;
        let of = |id: &str| bit(defaults, ids.iter().position(|i| *i == id).expect("id"));
        if conditions.iter().any(|(w, r, v)| of(w) && of(r) != *v) {
            continue;
        }
        let items: Vec<_> = ids.iter().map(|id| (*id, of(id))).collect();
        let page = toggles(&items, &conditions);
        for values in 0..16u32 {
            let key = |id: &str| format!("k_{id}");
            let mut stored: std::collections::BTreeMap<String, SettingValue> =
                (0..4).map(|i| (key(ids[i]), b(bit(values, i)))).collect();
            let reset = reset_broken_relations(&page, |k| stored.get(k).cloned());
            assert!(reset.iter().all(|(k, v)| *v == b(of(&k[2..]))));
            stored.extend(reset);
            let left = judge_relations(&page, |k| stored.get(k).cloned());
            assert!(left.is_empty(), "{defaults:04b} {values:04b} {left:?}");
        }
    }
}

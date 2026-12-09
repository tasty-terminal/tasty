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

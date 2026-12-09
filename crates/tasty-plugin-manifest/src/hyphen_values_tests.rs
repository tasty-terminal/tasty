//! CLI 인자의 `allow_hyphen_values` 선언 검사.

use super::*;

/// `g` arg group 한 개를 가진 매니페스트를 파싱하고 검증한다.
fn manifest_with_group(group: &str) -> anyhow::Result<Manifest> {
    let src = format!(
        r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "ex"

        [[contributes.cli]]
        name = "ex"
        subcommands = [{{ name = "run", ipc_method = "ex.run", args = "g" }}]

        [contributes.cli.arg_groups.g]
        {group}
    "#
    );
    let m: Manifest = toml::from_str(&src)?;
    m.validate()?;
    Ok(m)
}

/// 필드를 적지 않은 기존 선언은 그대로 통과하고 기본값은 false다.
#[test]
fn a_cli_arg_without_the_field_does_not_allow_hyphen_values() {
    let m = manifest_with_group(
        r#"positional = [{ name = "text", type = "string" }]
        flags = [{ name = "prompt", type = "string", flag = "--prompt" }]"#,
    )
    .expect("기존 선언은 통과한다");
    let g = &m.contributes.cli[0].arg_groups["g"];
    assert!(!g.positional[0].allow_hyphen_values);
    assert!(!g.flags[0].allow_hyphen_values);
}

/// 값을 받는 인자는 켤 수 있고, flag는 `reject_repeat`와 함께 켤 수 있다.
#[test]
fn a_value_taking_arg_may_allow_hyphen_values() {
    for ty in ["string", "u32", "i64"] {
        let group = format!(
            r#"positional = [{{ name = "text", type = "{ty}", allow_hyphen_values = true }}]
            flags = [{{ name = "prompt", type = "{ty}", flag = "--prompt", allow_hyphen_values = true, reject_repeat = true }}]"#
        );
        let m = manifest_with_group(&group).unwrap_or_else(|e| panic!("{group}: {e}"));
        let g = &m.contributes.cli[0].arg_groups["g"];
        assert!(g.positional[0].allow_hyphen_values);
        assert!(g.flags[0].allow_hyphen_values);
    }
}

/// 값을 받지 않는 bool 인자에 켜면 인자 이름과 함께 거절한다.
/// 통과시키면 clap 인자에 설정이 걸려 debug 빌드 CLI가 멈춘다.
#[test]
fn a_bool_arg_must_not_allow_hyphen_values() {
    for group in [
        r#"flags = [{ name = "opt", type = "bool", flag = "--opt", allow_hyphen_values = true }]"#,
        r#"positional = [{ name = "opt", type = "bool", allow_hyphen_values = true }]"#,
    ] {
        let err = manifest_with_group(group).expect_err(group).to_string();
        assert!(
            err.contains("'opt'") && err.contains("allow_hyphen_values"),
            "{group}: {err}"
        );
    }
}

/// positional을 켜면 같은 group의 값을 받는 flag도 모두 켜야 한다.
/// clap은 켠 positional을 기다리는 동안 끈 flag의 값 자리에도 `-` 토큰을 넣는다.
#[test]
fn an_opted_in_positional_requires_every_value_flag_to_opt_in() {
    for off in ["string", "u32", "i64"] {
        let group = format!(
            r#"positional = [{{ name = "text", type = "string", allow_hyphen_values = true }}]
            flags = [
              {{ name = "prompt", type = "string", flag = "--prompt", allow_hyphen_values = true }},
              {{ name = "name", type = "{off}", flag = "--name" }},
            ]"#
        );
        let err = manifest_with_group(&group).expect_err(&group).to_string();
        assert!(
            err.contains("'text'") && err.contains("'name'"),
            "{group}: {err}"
        );
    }
    // flag만 켠 group은 다른 flag에 영향을 주지 않는다.
    manifest_with_group(
        r#"flags = [
          { name = "prompt", type = "string", flag = "--prompt", allow_hyphen_values = true },
          { name = "name", type = "string", flag = "--name" },
        ]"#,
    )
    .expect("flag 만 켠 선언은 통과한다");
}

/// positional을 켠 group에서도 값을 받지 않는 bool flag는 켜지 않아도 된다.
#[test]
fn a_bool_flag_need_not_opt_in_beside_an_opted_in_positional() {
    manifest_with_group(
        r#"positional = [{ name = "text", type = "string", allow_hyphen_values = true }]
        flags = [
          { name = "name", type = "string", flag = "--name", allow_hyphen_values = true },
          { name = "timeout", type = "u32", flag = "--timeout", allow_hyphen_values = true },
          { name = "force", type = "bool", flag = "--force" },
        ]"#,
    )
    .expect("값 flag 를 모두 켠 선언은 통과한다");
}

/// positional에서 `reject_repeat`와 함께 켜면 거절한다.
/// 둘을 함께 켠 positional은 뒤따르는 알려진 flag까지 값으로 받는다.
#[test]
fn a_positional_must_not_combine_allow_hyphen_values_with_reject_repeat() {
    let err = manifest_with_group(
        r#"positional = [{ name = "text", type = "string", allow_hyphen_values = true, reject_repeat = true }]"#,
    )
    .expect_err("positional 반복 거절과 함께 켤 수 없다")
    .to_string();
    assert!(
        err.contains("'text'") && err.contains("reject_repeat"),
        "{err}"
    );
}

/// group 안의 positional 하나라도 켜면 그 group의 어떤 positional도 `reject_repeat`를 켤 수 없다.
/// Append인 앞 positional이 뒤 positional의 `-` 값 자리를 빼앗는다.
#[test]
fn a_group_with_an_opted_in_positional_must_not_have_a_repeat_rejecting_positional() {
    for group in [
        r#"positional = [
          { name = "prefix", type = "string", required = true, reject_repeat = true },
          { name = "text", type = "string", required = true, allow_hyphen_values = true },
        ]"#,
        r#"positional = [
          { name = "text", type = "string", required = true, allow_hyphen_values = true },
          { name = "prefix", type = "string", required = true, reject_repeat = true },
        ]"#,
    ] {
        let err = manifest_with_group(group).expect_err(group).to_string();
        assert!(
            err.contains("'text'") && err.contains("'prefix'") && err.contains("reject_repeat"),
            "{group}: {err}"
        );
    }
    // 반복 거절이 없으면 positional 하나만 켜도 통과한다.
    manifest_with_group(
        r#"positional = [
          { name = "prefix", type = "string", required = true },
          { name = "text", type = "string", required = true, allow_hyphen_values = true },
        ]"#,
    )
    .expect("반복 거절 없는 여러 positional 은 통과한다");
    // flag의 반복 거절은 그대로 허용한다.
    manifest_with_group(
        r#"positional = [{ name = "text", type = "string", allow_hyphen_values = true }]
        flags = [{ name = "prompt", type = "string", flag = "--prompt", allow_hyphen_values = true, reject_repeat = true }]"#,
    )
    .expect("flag 의 반복 거절은 허용한다");
}

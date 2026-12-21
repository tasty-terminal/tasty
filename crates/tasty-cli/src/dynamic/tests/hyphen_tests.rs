//! 인자 선언의 `allow_hyphen_values`가 공백 뒤 `-` 값을 받는 범위를 확인한다.
//! 켠 인자와 끈 인자를 같은 입력으로 비교하고, 끈 인자는 전과 같은 clap 오류를 내야 한다.

use super::build::build_augmented_cli;
use super::request::matches_to_request;
use super::*;
use clap::ArgMatches;
use clap::error::ErrorKind;
use tasty_plugin_manifest::{CliArg, CliArgGroup, CliArgType, CliSubcommandDecl};

fn arg(name: &str, ty: CliArgType, flag: bool, hyphen: bool, repeat: bool) -> CliArg {
    CliArg {
        name: name.into(),
        ty,
        flag: flag.then(|| format!("--{name}")),
        required: !flag,
        default: None,
        help: None,
        help_i18n_key: None,
        stdin_field: None,
        path_kind: None,
        reject_repeat: repeat,
        allow_hyphen_values: hyphen,
    }
}

fn subcommand(name: &str, args: &str) -> CliSubcommandDecl {
    CliSubcommandDecl {
        name: name.into(),
        ipc_method: format!("codex.{name}"),
        args: args.into(),
        description: None,
        description_i18n_key: None,
        stdin_json: false,
        internal: false,
        polling: None,
        auto_wait: None,
        output: None,
    }
}

/// `spawn`: `--prompt`(필드는 `hyphen`, 반복 거절은 `repeat`), 끈 `--name`, bool `--force`.
/// `broadcast`: positional `text`, `--name`, `--timeout`. 셋 다 필드는 `hyphen`이다.
/// positional을 켜면 값 flag도 모두 켜야 한다는 검증 규칙을 따른다.
fn entry(hyphen: bool, repeat: bool) -> Vec<PluginCliEntry> {
    entries_with(hyphen, repeat, hyphen)
}

/// `broadcast_flags`는 `broadcast`의 값 flag(`--name`, `--timeout`)의 필드 값이다.
fn entries_with(hyphen: bool, repeat: bool, broadcast_flags: bool) -> Vec<PluginCliEntry> {
    let mut arg_groups = HashMap::new();
    arg_groups.insert(
        "spawn_args".to_string(),
        CliArgGroup {
            positional: vec![],
            flags: vec![
                arg("prompt", CliArgType::String, true, hyphen, repeat),
                arg("name", CliArgType::String, true, false, false),
                arg("force", CliArgType::Bool, true, false, false),
            ],
        },
    );
    arg_groups.insert(
        "broadcast_args".to_string(),
        CliArgGroup {
            positional: vec![arg("text", CliArgType::String, false, hyphen, false)],
            flags: vec![
                arg("name", CliArgType::String, true, broadcast_flags, false),
                arg("timeout", CliArgType::U32, true, broadcast_flags, false),
            ],
        },
    );
    vec![PluginCliEntry {
        cli: CliCommandDecl {
            name: "codex".into(),
            description: None,
            description_i18n_key: None,
            help_group: None,
            subcommands: vec![
                subcommand("spawn", "spawn_args"),
                subcommand("broadcast", "broadcast_args"),
            ],
            arg_groups,
        },
        strict_caller_contexts: Vec::new(),
        remote_methods: Vec::new(),
    }]
}

fn try_parse(entries: &[PluginCliEntry], args: &[&str]) -> Result<ArgMatches, clap::Error> {
    build_augmented_cli(entries)
        .try_get_matches_from(["tasty", "codex"].into_iter().chain(args.iter().copied()))
}

/// 파싱과 요청 변환이 모두 성공해야 하는 입력의 params.
fn params(entries: &[PluginCliEntry], args: &[&str]) -> Map<String, Value> {
    let m = try_parse(entries, args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
    let (req, _polling, _auto) = matches_to_request(entries, &[], &m, &mut |_| false)
        .unwrap_or_else(|e| panic!("{args:?}: {e}"));
    req.params.as_object().cloned().expect("params object")
}

fn err_kind(entries: &[PluginCliEntry], args: &[&str]) -> ErrorKind {
    match try_parse(entries, args) {
        Ok(m) => panic!("{args:?} 는 파싱에 실패해야 한다: {m:?}"),
        Err(e) => e.kind(),
    }
}

/// 켠 string flag는 공백 뒤 `-` 값을 받고, 끈 flag는 전처럼 모르는 인자로 거절한다.
#[test]
fn an_opted_in_string_flag_takes_a_hyphen_value_after_a_space() {
    let on = entry(true, false);
    let off = entry(false, false);
    for (args, want) in [
        (&["spawn", "--prompt", "-x"][..], "-x"),
        (&["spawn", "--prompt", "--task x"][..], "--task x"),
    ] {
        assert_eq!(params(&on, args)["prompt"], Value::from(want), "{args:?}");
        assert_eq!(err_kind(&off, args), ErrorKind::UnknownArgument, "{args:?}");
    }
    for entries in [&on, &off] {
        let p = params(entries, &["spawn", "--prompt=-x"]);
        assert_eq!(p["prompt"], Value::from("-x"));
    }
    // 같은 group의 끈 flag는 영향을 받지 않는다.
    assert_eq!(
        err_kind(&on, &["spawn", "--name", "-x"]),
        ErrorKind::UnknownArgument
    );
}

/// 켠 flag는 값을 빠뜨리면 다음 토큰을 값으로 받는다(문서화한 부작용).
/// 끈 flag는 전처럼 값 없음 오류다. 끝에서 값을 빠뜨리면 둘 다 값 없음 오류다.
#[test]
fn an_opted_in_flag_with_a_missing_value_takes_the_next_token() {
    let on = entry(true, false);
    let off = entry(false, false);
    for next in ["--help", "--"] {
        let args = ["spawn", "--prompt", next];
        assert_eq!(params(&on, &args)["prompt"], Value::from(next), "{args:?}");
        assert_eq!(err_kind(&off, &args), ErrorKind::InvalidValue, "{args:?}");
    }
    let args = ["spawn", "--prompt", "--force"];
    let p = params(&on, &args);
    assert_eq!(p["prompt"], Value::from("--force"));
    assert_ne!(p.get("force"), Some(&Value::Bool(true)));
    assert_eq!(err_kind(&off, &args), ErrorKind::InvalidValue);
    for entries in [&on, &off] {
        assert_eq!(
            err_kind(entries, &["spawn", "--prompt"]),
            ErrorKind::InvalidValue
        );
    }
}

/// 켠 positional은 `-` 값을 받되 알려진 flag(`--help`)가 먼저다. `--` 뒤 값은 둘 다 받는다.
#[test]
fn an_opted_in_positional_takes_a_hyphen_value_but_known_flags_win() {
    let on = entry(true, false);
    let off = entry(false, false);
    assert_eq!(params(&on, &["broadcast", "-x"])["text"], Value::from("-x"));
    assert_eq!(
        err_kind(&off, &["broadcast", "-x"]),
        ErrorKind::UnknownArgument
    );
    for entries in [&on, &off] {
        assert_eq!(
            err_kind(entries, &["broadcast", "--help"]),
            ErrorKind::DisplayHelp
        );
        let p = params(entries, &["broadcast", "--", "-x"]);
        assert_eq!(p["text"], Value::from("-x"));
    }
    let p = params(&on, &["broadcast", "-x", "--timeout", "3"]);
    assert_eq!(p["text"], Value::from("-x"));
    assert_eq!(p["timeout"], Value::from(3_u32));
    let p = params(&on, &["broadcast", "--name", "-x", "hello"]);
    assert_eq!(
        (&p["name"], &p["text"]),
        (&Value::from("-x"), &Value::from("hello"))
    );
    assert_eq!(
        err_kind(&off, &["broadcast", "--name", "-x", "hello"]),
        ErrorKind::UnknownArgument
    );
}

/// 검증이 막는 선언(켠 positional + 끈 값 flag)에서 clap이 끈 flag에도 `-` 값을 넣는 것을 고정한다.
/// 이 동작 때문에 매니페스트 검증이 positional을 켠 group의 값 flag를 모두 켜게 한다.
#[test]
fn clap_gives_a_hyphen_value_to_an_opted_out_flag_while_an_opted_in_positional_waits() {
    let mixed = entries_with(true, false, false);
    for (args, want) in [
        (&["broadcast", "--name", "-x", "hello"][..], "-x"),
        (
            &["broadcast", "--name", "--unknown", "hello"][..],
            "--unknown",
        ),
    ] {
        let p = params(&mixed, args);
        assert_eq!(p["name"], Value::from(want), "{args:?}");
        assert_eq!(p["text"], Value::from("hello"), "{args:?}");
    }
}

/// flag에서 `reject_repeat`와 함께 켜면 한 번은 받고 반복은 요청 변환이 거절한다.
#[test]
fn an_opted_in_flag_with_reject_repeat_still_rejects_a_repeat() {
    tasty_i18n::init("en");
    let entries = entry(true, true);
    assert_eq!(
        params(&entries, &["spawn", "--prompt", "-x"])["prompt"],
        Value::from("-x")
    );
    let m = try_parse(&entries, &["spawn", "--prompt", "-x", "--prompt", "-y"])
        .expect("clap 은 반복을 Append 로 받는다");
    let err = matches_to_request(&entries, &[], &m, &mut |_| false)
        .expect_err("반복은 요청 변환이 거절한다")
        .to_string();
    assert!(err.contains("--prompt was specified 2 times"), "{err}");
}

/// 켠 u32 flag는 `-` 값을 clap에서 받고 숫자 변환에서 거절한다.
#[test]
fn an_opted_in_number_flag_rejects_a_hyphen_value_in_number_conversion() {
    tasty_i18n::init("en");
    let on = entry(true, false);
    let m = try_parse(&on, &["broadcast", "--timeout", "-x", "hi"])
        .expect("켠 u32 flag 는 clap 에서 '-x' 를 값으로 받는다");
    let err = matches_to_request(&on, &[], &m, &mut |_| false)
        .expect_err("숫자가 아니면 요청을 만들지 않는다")
        .to_string();
    assert!(
        err.contains("--timeout value '-x' is not a number"),
        "{err}"
    );
}

/// `run`: positional `prefix`(반복 거절은 `prefix_repeat`)와 켠 positional `text`.
fn two_positionals(prefix_repeat: bool) -> Vec<PluginCliEntry> {
    let mut arg_groups = HashMap::new();
    arg_groups.insert(
        "run_args".to_string(),
        CliArgGroup {
            positional: vec![
                arg("prefix", CliArgType::String, false, false, prefix_repeat),
                arg("text", CliArgType::String, false, true, false),
            ],
            flags: vec![],
        },
    );
    vec![PluginCliEntry {
        cli: CliCommandDecl {
            name: "codex".into(),
            description: None,
            description_i18n_key: None,
            help_group: None,
            subcommands: vec![subcommand("run", "run_args")],
            arg_groups,
        },
        strict_caller_contexts: Vec::new(),
        remote_methods: Vec::new(),
    }]
}

/// 여러 positional 중 뒤 하나만 켜면 앞 값과 뒤 `-` 값이 각자 자리에 들어간다.
#[test]
fn an_opted_in_positional_after_a_plain_positional_takes_a_hyphen_value() {
    let p = params(&two_positionals(false), &["run", "hello", "-x"]);
    assert_eq!(p["prefix"], Value::from("hello"));
    assert_eq!(p["text"], Value::from("-x"));
}

/// 검증이 막는 선언(앞 positional의 반복 거절 + 뒤 positional 켬)에서 clap이 `-` 값을 받지 못하는 것을 고정한다.
/// Append인 앞 positional의 설정으로 다음 토큰을 판단해 `hello`를 뒤 자리에 넣고 `-x`를 남긴다.
#[test]
fn clap_cannot_give_a_hyphen_value_to_a_positional_after_an_appending_one() {
    assert_eq!(
        err_kind(&two_positionals(true), &["run", "hello", "-x"]),
        ErrorKind::UnknownArgument
    );
}

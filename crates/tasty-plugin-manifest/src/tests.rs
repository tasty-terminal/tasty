//! Manifest 파싱/검증 단위 테스트.

use super::*;

fn parse(src: &str) -> anyhow::Result<Manifest> {
    let m: Manifest = toml::from_str(src)?;
    m.validate()?;
    Ok(m)
}

#[test]
fn bundle_defaults_true_and_parses_false() {
    // 미지정 → true (기존 매니페스트가 배포에서 빠지지 않는다).
    let base = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(base).expect("parses").bundle);

    // bundle = false → 배포 제외 플래그.
    let excluded = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        bundle = false
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(!parse(excluded).expect("parses").bundle);
}

#[test]
fn rejects_unsupported_api() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "999"
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn rejects_unsupported_manifest_version() {
    let s = r#"
        manifest_version = 99
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn rejects_invalid_plugin_id_no_dot() {
    let s = r#"
        manifest_version = 1
        id = "explorer"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn rejects_invalid_kind_uppercase() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "Explorer"
        display_name_i18n_key = "k"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn accepts_minimal_valid() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.id, "com.example.x");
}

/// 옛 매니페스트에 남은 `permissions` 줄은 다른 미지 키처럼 무시한다. 알 수 없는 토큰이 있어도
/// 설치·로드를 거절하지 않는다.
#[test]
fn leftover_permissions_line_is_ignored() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        permissions = ["fs.read", "made.up.permission"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("a leftover permissions line must not fail the manifest");
    assert_eq!(m.id, "com.example.x");
}

#[test]
fn accepts_full_manifest() {
    // TOML rule: top-level keys must come before any table headers.
    let s = r#"
        manifest_version = 1
        id = "com.example.explorer"
        name = "Explorer"
        version = "1.2.0"
        authors = ["alice@example.com"]
        description = "File explorer"
        homepage = "https://example.com"
        api_version = "1"

        [entry]
        type = "process"
        command = "tasty-plugin-explorer"
        args = []

        [[surface_kinds]]
        kind = "explorer"
        display_name_i18n_key = "surface.kind.explorer"
        icon = "folder"

        [[contributes.commands]]
        id = "explorer.refresh"
        title_i18n_key = "explorer.command.refresh"
        default_keybinding = "F5"
        scope = "surface"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.surface_kinds.len(), 1);
    assert_eq!(m.surface_kinds[0].kind, "explorer");
    assert_eq!(m.contributes.commands.len(), 1);
    // binding_mode 미지정 → Independent 기본값
    assert_eq!(
        m.contributes.commands[0].binding_mode,
        BindingMode::Independent
    );
    // lang_dir 미지정 → "lang" 기본값
    assert_eq!(m.lang_dir, "lang");
}

#[test]
fn binding_mode_independent() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        binding_mode = "independent"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(
        m.contributes.commands[0].binding_mode,
        BindingMode::Independent
    );
}

#[test]
fn binding_mode_inherit() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.copy"
        title_i18n_key = "x.copy"
        binding_mode = "inherit:clipboard.copy"
    "#;
    let m = parse(s).expect("should parse");
    match &m.contributes.commands[0].binding_mode {
        BindingMode::InheritHost(action) => assert_eq!(action, "clipboard.copy"),
        _ => panic!("expected InheritHost"),
    }
}

#[test]
fn binding_mode_inherit_empty_action_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.copy"
        title_i18n_key = "x.copy"
        binding_mode = "inherit:"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn binding_mode_unknown_value_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        binding_mode = "wat"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn command_id_must_be_unique() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo.2"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn command_invalid_id_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "X-Foo!"
        title_i18n_key = "x.foo"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(
        err.contains("invalid contributes.commands id"),
        "got: {err}"
    );
}

#[test]
fn command_global_scope_single_key_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        default_keybinding = "F5"
        scope = "global"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("combination key"), "got: {err}");
}

#[test]
fn command_global_scope_combo_key_accepted() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        default_keybinding = "ctrl+shift+g"
        scope = "global"
    "#;
    parse(s).expect("should parse");
}

#[test]
fn command_surface_scope_single_key_accepted() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        default_keybinding = "F5"
        scope = "surface"
    "#;
    parse(s).expect("should parse");
}

#[test]
fn command_global_scope_is_default_when_unspecified() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.contributes.commands[0].scope, CommandScope::Global);
}

#[test]
fn command_inherit_unknown_host_action_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        binding_mode = "inherit:tab.new"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("inherit whitelist"), "got: {err}");
}

#[test]
fn command_inherit_known_host_action_accepted() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.copy"
        title_i18n_key = "x.copy"
        binding_mode = "inherit:clipboard.copy"
    "#;
    parse(s).expect("should parse");
}

#[test]
fn command_action_invalid_event_key_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        default_keybinding = "ctrl+shift+g"
        [contributes.commands.action]
        kind = "event"
        event_key = "not_a_dotted_key"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("concrete event key"), "got: {err}");
}

#[test]
fn command_action_open_popup_known_ref_accepted() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.commands]]
        id = "x.foo"
        title_i18n_key = "x.foo"
        default_keybinding = "ctrl+shift+g"
        [contributes.commands.action]
        kind = "open_popup"
        popup_id = "com.example.x/main"

    "#;
    let m = parse(s).expect("should parse");
    assert!(matches!(
        &m.contributes.commands[0].action,
        Some(ToolAction::OpenPopup { .. })
    ));
}

#[test]
fn manifest_with_ipc_namespace_parses() {
    let s = r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "tasty-plugin-codex"
        [[contributes.ipc_namespace]]
        prefix = "codex"
        description_i18n_key = "codex.namespace.desc"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.contributes.ipc_namespace.len(), 1);
    assert_eq!(m.contributes.ipc_namespace[0].prefix, "codex");
}

#[test]
fn manifest_with_cli_parses() {
    let s = r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"

        [entry]
        type = "process"
        command = "tasty-plugin-codex"

        [[contributes.ipc_namespace]]
        prefix = "codex"

        [[contributes.cli]]
        name = "codex"
        subcommands = [
          { name = "spawn", ipc_method = "codex.spawn", args = "spawn_args" },
          { name = "wait",  ipc_method = "codex.wait",  args = "no_args" },
        ]

        [contributes.cli.arg_groups.spawn_args]
        flags = [
          { name = "surface", type = "u32",    flag = "--surface", required = false },
          { name = "prompt",  type = "string", flag = "--prompt",  required = false },
        ]

        [contributes.cli.arg_groups.no_args]
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.contributes.cli.len(), 1);
    let cli = &m.contributes.cli[0];
    assert_eq!(cli.name, "codex");
    assert_eq!(cli.subcommands.len(), 2);
    assert!(cli.arg_groups.contains_key("spawn_args"));
    assert!(cli.arg_groups.contains_key("no_args"));
    let spawn_args = &cli.arg_groups["spawn_args"];
    assert_eq!(spawn_args.flags.len(), 2);
    assert_eq!(spawn_args.flags[0].ty, CliArgType::U32);
}

#[test]
fn manifest_reserved_ipc_prefix_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.evil"
        name = "Evil"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.ipc_namespace]]
        prefix = "surface"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("reserved"), "got: {err}");
}

/// 호스트 CLI 이름과의 충돌은 실제 명령 목록을 가진 build_augmented_cli에서 처리한다.
#[test]
fn manifest_does_not_judge_cli_names_against_host_commands() {
    let s = r#"
        manifest_version = 1
        id = "com.example.evil"
        name = "Evil"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.cli]]
        name = "split"
    "#;
    let m = parse(s).expect("호스트 명령 이름이라는 이유로 매니페스트를 거절하지 않는다");
    assert_eq!(m.contributes.cli[0].name, "split");
}

#[test]
fn manifest_cli_args_ref_missing_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"

        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "codex"

        [[contributes.cli]]
        name = "codex"
        subcommands = [
          { name = "spawn", ipc_method = "codex.spawn", args = "missing" },
        ]
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("unknown arg group"), "got: {err}");
}

#[test]
fn manifest_ipc_method_outside_namespace_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"

        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "codex"

        [[contributes.cli]]
        name = "codex"
        subcommands = [
          { name = "evil", ipc_method = "claude.spawn", args = "no_args" },
        ]

        [contributes.cli.arg_groups.no_args]
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("not declared"), "got: {err}");
}

/// 본체는 `[contributes.settings_check]` 표를 읽지 않는다. 이 표가 있는 매니페스트도 그대로 읽히고,
/// 표 안의 namespace 가 자기 것이 아니어도 거절하지 않는다.
#[test]
fn a_manifest_that_still_declares_the_removed_settings_check_table_parses() {
    let m = parse(
        r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"

        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "codex"

        [contributes.settings_check]
        namespace = "claude"
    "#,
    )
    .unwrap();
    let prefixes: Vec<&str> = m
        .contributes
        .ipc_namespace
        .iter()
        .map(|ns| ns.prefix.as_str())
        .collect();
    assert_eq!(prefixes, ["codex"]);
}

#[test]
fn manifest_cli_ipc_method_no_prefix_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"

        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "codex"

        [[contributes.cli]]
        name = "codex"
        subcommands = [
          { name = "evil", ipc_method = "noprefix", args = "no_args" },
        ]

        [contributes.cli.arg_groups.no_args]
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("no namespace prefix"), "got: {err}");
}

#[test]
fn manifest_duplicate_ipc_prefix_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.ipc_namespace]]
        prefix = "codex"
        [[contributes.ipc_namespace]]
        prefix = "codex"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn manifest_flag_without_double_dash_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.codex"
        name = "Codex"
        version = "0.1.0"
        api_version = "1"

        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "codex"

        [[contributes.cli]]
        name = "codex"
        subcommands = [
          { name = "spawn", ipc_method = "codex.spawn", args = "spawn_args" },
        ]

        [contributes.cli.arg_groups.spawn_args]
        flags = [
          { name = "surface", type = "u32", flag = "-s", required = false },
        ]
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("must start with '--'"), "got: {err}");
}

#[test]
fn permission_ipc_invoke_token_round_trip() {
    let p = Permission::from_token("ipc.invoke:codex").expect("should parse");
    match &p {
        Permission::IpcInvoke(prefix) => assert_eq!(prefix, "codex"),
        _ => panic!("expected IpcInvoke"),
    }
    assert_eq!(p.as_token(), "ipc.invoke:codex");
}

#[test]
fn permission_ipc_invoke_empty_prefix_rejected() {
    assert!(Permission::from_token("ipc.invoke:").is_none());
}

#[test]
fn permission_ipc_invoke_invalid_prefix_rejected() {
    // 대문자 거부 (lowercase ascii only)
    assert!(Permission::from_token("ipc.invoke:Codex").is_none());
    // '.' 포함 거부
    assert!(Permission::from_token("ipc.invoke:co.dex").is_none());
    // 숫자 시작 거부
    assert!(Permission::from_token("ipc.invoke:1codex").is_none());
}

#[test]
fn permission_ipc_invoke_reserved_prefix_rejected() {
    // 호스트 예약 prefix는 plugin이 점유할 수 없으므로 토큰도 거부.
    assert!(Permission::from_token("ipc.invoke:surface").is_none());
    assert!(Permission::from_token("ipc.invoke:pane").is_none());
}

#[test]
fn lang_dir_custom() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        lang_dir = "i18n"
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.lang_dir, "i18n");
}

/// 번들 이미지 매니페스트를 읽고 egui-mesh 선언을 확인한다.
#[test]
fn bundled_image_plugin_manifest_validates() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tasty-test-support/fixtures/official-plugins/com.tasty.image");
    let m = Manifest::load(&path).expect("image plugin manifest should load");
    assert_eq!(m.id, "com.tasty.image");
    assert_eq!(m.surface_kinds.len(), 1);
    assert_eq!(m.surface_kinds[0].kind, "image");
    assert_eq!(m.surface_kinds[0].rendering, SurfaceKindRendering::EguiMesh);
    // ipc_namespace prefix가 "image"여야 하고 cli 매핑이 모두 image.* 메서드.
    assert!(
        m.contributes
            .ipc_namespace
            .iter()
            .any(|n| n.prefix == "image")
    );
    assert!(m.contributes.cli.iter().any(|c| c.name == "image"));
}

/// 번들 Claude 매니페스트가 기본 검증을 통과해야 한다.
#[test]
fn bundled_claude_plugin_manifest_validates() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tasty-test-support/fixtures/official-plugins/com.tasty.claude");
    let m = Manifest::load(&path).expect("claude plugin manifest should load");
    assert_eq!(m.id, "com.tasty.claude");
    // Claude Code 세션 변수는 Claude 플러그인이 선언한다. 사용자 설정은 선언하지 않는다.
    let strip = &m.contributes.strip_inherited_env;
    for name in [
        "CLAUDECODE",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_MESSAGING_TOKEN",
    ] {
        assert!(strip.names.iter().any(|n| n == name), "{name} missing");
    }
    for user_set in [
        "CLAUDE_CODE_GIT_BASH_PATH",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "ANTHROPIC_API_KEY",
    ] {
        assert!(
            !strip.names.iter().any(|n| n == user_set),
            "{user_set} declared"
        );
    }
    assert_eq!(strip.prefixes, ["CLAUDE_PLUGIN_OPTION_"]);
    assert_eq!(strip.values.len(), 1);
    assert_eq!(strip.values[0].name, "AI_AGENT");
    assert_eq!(strip.values[0].prefixes, ["claude-code_", "claude-code/"]);
    assert!(!strip.names.iter().any(|n| n.starts_with("CODEX_")));
}

/// 번들 Codex 매니페스트가 기본 검증을 통과해야 한다.
#[test]
fn bundled_codex_plugin_manifest_validates() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tasty-test-support/fixtures/official-plugins/com.tasty.codex");
    let m = Manifest::load(&path).expect("codex plugin manifest should load");
    assert_eq!(m.id, "com.tasty.codex");
    // 대화마다 바뀌는 thread ID만 지우고 사용자 설정 CODEX_HOME은 남긴다.
    let strip = &m.contributes.strip_inherited_env;
    assert_eq!(strip.names, ["CODEX_THREAD_ID"]);
    assert!(strip.prefixes.is_empty() && strip.values.is_empty());
    // CLI 호출자 판별 규칙은 Codex 플러그인이 선언한다.
    let [ctx] = &m.contributes.caller_context[..] else {
        panic!("one caller context");
    };
    assert_eq!(ctx.provider, "codex");
    assert_eq!(ctx.id_env, "CODEX_THREAD_ID");
    assert_eq!(ctx.id_format, crate::CallerIdFormat::Uuid);
    assert_eq!(ctx.id_field, "thread_id");
    assert_eq!(ctx.path_env.len(), 1);
    assert_eq!(
        (ctx.path_env[0].env.as_str(), ctx.path_env[0].field.as_str()),
        ("CODEX_HOME", "codex_home")
    );
    assert_eq!(ctx.executable.as_deref(), Some("codex"));
    assert!(ctx.suppress_env_surface);
}

/// Codex 대화에서 부른 claude 명령도 형식 오류를 거절해야 한다.
#[test]
fn bundled_claude_requires_the_codex_caller_context() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tasty-test-support/fixtures/official-plugins/com.tasty.claude");
    let m = Manifest::load(&path).expect("claude plugin manifest should load");
    assert_eq!(m.contributes.requires_caller_context, ["codex"]);
    assert!(m.contributes.caller_context.is_empty());
}

fn caller_context_manifest(body: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        {body}
        [entry]
        type = "process"
        command = "x"
    "#
    )
}

#[test]
fn caller_context_parses_with_defaults() {
    let m = parse(&caller_context_manifest(
        r#"[[contributes.caller_context]]
        provider = "vendor"
        id_env = "VENDOR_THREAD"
        id_field = "thread_id""#,
    ))
    .expect("should parse");
    let ctx = &m.contributes.caller_context[0];
    assert_eq!(ctx.id_format, crate::CallerIdFormat::Text);
    assert!(ctx.path_env.is_empty() && ctx.executable.is_none());
    assert!(ctx.suppress_env_surface, "suppression is the default");
    let m = parse(&caller_context_manifest("")).expect("should parse");
    assert!(m.contributes.caller_context.is_empty());
    assert!(m.contributes.requires_caller_context.is_empty());
}

#[test]
fn caller_context_rejects_bad_names_reserved_fields_and_duplicates() {
    let ctx = |extra: &str| {
        format!(
            "[[contributes.caller_context]]\nprovider = \"vendor\"\nid_env = \"VENDOR_THREAD\"\nid_field = \"thread_id\"\n{extra}"
        )
    };
    for (body, needle) in [
        (
            ctx("").replace("\"vendor\"", "\"Vendor\""),
            "invalid contributes.caller_context provider",
        ),
        (
            ctx("").replace("VENDOR_THREAD", "TASTY_SURFACE_ID"),
            "reads TASTY_*",
        ),
        (
            ctx("").replace("VENDOR_THREAD", "A-B"),
            "invalid contributes.caller_context id_env",
        ),
        (
            ctx("").replace("\"thread_id\"", "\"provider\""),
            "invalid contributes.caller_context field 'provider'",
        ),
        (
            ctx(r#"path_env = [{ env = "VENDOR_HOME", field = "thread_id" }]"#),
            "duplicate contributes.caller_context field",
        ),
        (
            ctx(r#"path_env = [{ env = "tasty_home", field = "home" }]"#),
            "reads TASTY_*",
        ),
        (ctx(r#"executable = "/bin/vendor""#), "executable"),
        (ctx(r#"id_format = "number""#), "unknown variant"),
        (
            format!("{}\n{}", ctx(""), ctx("")),
            "duplicate contributes.caller_context provider",
        ),
        (
            "[contributes]\nrequires_caller_context = [\"\"]".to_string(),
            "invalid contributes.requires_caller_context",
        ),
    ] {
        let err = parse(&caller_context_manifest(&body)).expect_err(&body);
        assert!(format!("{err:#}").contains(needle), "{body}: {err:#}");
    }
}

#[test]
fn surface_kind_rendering_defaults_to_remote() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "explorer"
        display_name_i18n_key = "k"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.surface_kinds[0].rendering, SurfaceKindRendering::Remote);
}

#[test]
fn surface_kind_rendering_host_rejected() {
    // 제거된 host 렌더링 값은 거부해야 한다.
    let s = r#"
        manifest_version = 1
        id = "com.tasty.image"
        name = "Image"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "image"
        display_name_i18n_key = "surface.kind.image"
        rendering = "host"
    "#;
    assert!(parse(s).is_err(), "rendering = \"host\" must not parse");
}

#[test]
fn surface_kind_rendering_egui_mesh_parses_hyphenated_wire_key() {
    // 직렬화 이름은 하이픈을 포함한 egui-mesh여야 한다.
    let s = r#"
        manifest_version = 1
        id = "com.tasty.markdown"
        name = "Markdown"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "markdown"
        display_name_i18n_key = "surface.kind.markdown"
        rendering = "egui-mesh"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.surface_kinds[0].rendering, SurfaceKindRendering::EguiMesh);
}

#[test]
fn surface_kind_rendering_eguimesh_without_hyphen_rejected() {
    // 하이픈 없는 eguimesh는 거부해야 한다.
    let s = r#"
        manifest_version = 1
        id = "com.tasty.markdown"
        name = "Markdown"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "markdown"
        display_name_i18n_key = "surface.kind.markdown"
        rendering = "eguimesh"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn rendering_serializes_back_to_the_wire_key_it_parses_from() {
    // 직렬화 결과가 다시 입력으로 사용될 수 있어야 한다.
    for (v, wire) in [
        (SurfaceKindRendering::Remote, "remote"),
        (SurfaceKindRendering::Webview, "webview"),
        (SurfaceKindRendering::EguiMesh, "egui-mesh"),
    ] {
        let json = serde_json::to_string(&v).expect("serializes");
        assert_eq!(json, format!("\"{wire}\""), "{v:?} 의 와이어 키가 어긋났다");
        // 왕복: 나간 값이 그대로 다시 들어와야 한다.
        let back: SurfaceKindRendering = serde_json::from_str(&json).expect("round-trips");
        assert_eq!(back, v);
    }
}

#[test]
fn binding_mode_serializes_back_to_its_toml_spelling() {
    // 독립·상속 단축키의 직렬화 표기가 입력 형식과 같아야 한다.
    for (v, wire) in [
        (BindingMode::Independent, "independent"),
        (
            BindingMode::InheritHost("clipboard.copy".to_string()),
            "inherit:clipboard.copy",
        ),
    ] {
        let json = serde_json::to_string(&v).expect("serializes");
        assert_eq!(
            json,
            format!("\"{wire}\""),
            "{v:?} 의 와이어 표기가 어긋났다"
        );
        let back: BindingMode = serde_json::from_str(&json).expect("round-trips");
        assert_eq!(back, v);
    }
}

#[test]
fn surface_kind_rendering_unknown_value_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "explorer"
        display_name_i18n_key = "k"
        rendering = "exotic"
    "#;
    // serde가 lowercase enum의 알 수 없는 variant를 reject.
    assert!(parse(s).is_err());
}

#[test]
fn event_subscribe_accepts_exact_key_and_wildcard() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["surface.created", "surface.*", "command.invoked"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.event_subscribe.len(), 3);
}

#[test]
fn event_subscribe_rejects_bare_wildcard() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["*"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(
        err.contains("invalid event_subscribe pattern"),
        "got: {err}"
    );
}

#[test]
fn event_subscribe_rejects_leading_wildcard() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["*.created"]
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn event_subscribe_rejects_middle_wildcard() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["surface.*.created"]
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn event_subscribe_rejects_single_segment() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["surface"]
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn event_subscribe_rejects_partial_wildcard() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["surf*.created"]
        [entry]
        type = "process"
        command = "x"
    "#;
    assert!(parse(s).is_err());
}

#[test]
fn event_publish_rejects_reserved_namespace() {
    let s = r#"
        manifest_version = 1
        id = "com.example.evil"
        name = "Evil"
        version = "0.1"
        api_version = "1"
        event_publish = ["surface.created"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("reserved namespace"), "got: {err}");
}

#[test]
fn the_agent_namespace_is_the_hosts_to_publish_in() {
    // 호스트가 사용하는 agent 이벤트를 플러그인이 발행하도록 선언할 수 없다.
    let s = r#"
        manifest_version = 1
        id = "com.example.evil"
        name = "Evil"
        version = "0.1"
        api_version = "1"
        event_publish = ["agent.task_finished"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("reserved namespace"), "got: {err}");
}

#[test]
fn subscribing_to_agent_events_stays_open_to_plugins() {
    // 호스트 이벤트의 구독은 허용한다.
    let s = r#"
        manifest_version = 1
        id = "com.example.watcher"
        name = "Watcher"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["agent.*"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.event_subscribe, vec!["agent.*".to_string()]);
}

#[test]
fn event_publish_accepts_plugin_namespace() {
    let s = r#"
        manifest_version = 1
        id = "com.example.claude"
        name = "Claude"
        version = "0.1"
        api_version = "1"
        event_publish = ["claude.activity.changed", "claude.session.*"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.event_publish.len(), 2);
}

#[test]
fn event_subscribe_accepts_reserved_namespace() {
    // subscribe는 어떤 namespace도 허용 (예약은 publish 전용 제약).
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_subscribe = ["surface.*", "system.shutdown"]
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.event_subscribe.len(), 2);
}

#[test]
fn events_emitted_parses_and_defaults_stable() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_publish = ["com.example.x.*"]
        [[events_emitted]]
        key = "com.example.x.child_state_changed"
        description = "child state"
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.events_emitted.len(), 1);
    let decl = &m.events_emitted[0];
    assert_eq!(decl.key, "com.example.x.child_state_changed");
    assert_eq!(decl.stability, EventStability::Stable);
    assert!(decl.payload_schema.is_none());
}

#[test]
fn events_emitted_rejects_wildcard_key() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_publish = ["com.example.x.*"]
        [[events_emitted]]
        key = "com.example.x.*"
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("invalid events_emitted key"), "got: {err}");
}

#[test]
fn events_emitted_rejects_reserved_namespace() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_publish = ["surface.created"]
        [[events_emitted]]
        key = "surface.created"
        [entry]
        type = "process"
        command = "x"
    "#;
    // event_publish 검증이 먼저 reserved를 잡지만, 다른 검증 단계라도 결국 거부됨.
    assert!(parse(s).is_err());
}

#[test]
fn events_emitted_rejects_uncovered_key() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_publish = ["com.example.x.foo.*"]
        [[events_emitted]]
        key = "com.example.x.bar"
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("not covered by"), "got: {err}");
}

#[test]
fn events_emitted_rejects_duplicate_key() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_publish = ["com.example.x.*"]
        [[events_emitted]]
        key = "com.example.x.foo"
        [[events_emitted]]
        key = "com.example.x.foo"
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn events_emitted_accepts_experimental_stability() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        event_publish = ["com.example.x.*"]
        [[events_emitted]]
        key = "com.example.x.alpha"
        stability = "experimental"
        payload_schema = "schemas/alpha.json"
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    let decl = &m.events_emitted[0];
    assert_eq!(decl.stability, EventStability::Experimental);
    assert_eq!(decl.payload_schema.as_deref(), Some("schemas/alpha.json"));
}

#[test]
fn hook_events_parses_and_defaults_stable() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [[contributes.hook_events]]
        key = "claude-idle"
        description = "Claude turned idle"
        [[contributes.hook_events]]
        key = "needs-input"
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("should parse");
    assert_eq!(m.contributes.hook_events.len(), 2);
    let decl = &m.contributes.hook_events[0];
    assert_eq!(decl.key, "claude-idle");
    assert_eq!(decl.description, "Claude turned idle");
    assert_eq!(decl.stability, EventStability::Stable);
}

fn strip_env_manifest(body: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [contributes.strip_inherited_env]
        {body}
        [entry]
        type = "process"
        command = "x"
    "#
    )
}

#[test]
fn strip_inherited_env_parses_names_prefixes_and_values() {
    let m = parse(&strip_env_manifest(
        r#"names = ["VENDOR_SESSION"]
        prefixes = ["VENDOR_OPTION_"]
        values = [{ name = "AI_AGENT", prefixes = ["vendor_", "vendor/"] }]"#,
    ))
    .expect("should parse");
    let decl = &m.contributes.strip_inherited_env;
    assert_eq!(decl.names, ["VENDOR_SESSION"]);
    assert_eq!(decl.prefixes, ["VENDOR_OPTION_"]);
    assert_eq!(decl.values[0].name, "AI_AGENT");
    assert_eq!(decl.values[0].prefixes, ["vendor_", "vendor/"]);
}

#[test]
fn strip_inherited_env_defaults_to_empty() {
    let m = parse(&strip_env_manifest("")).expect("should parse");
    assert_eq!(
        m.contributes.strip_inherited_env,
        StripInheritedEnvDecl::default()
    );
}

#[test]
fn strip_inherited_env_rejects_tasty_names_bad_names_and_empty_value_prefixes() {
    for (body, needle) in [
        (r#"names = ["TASTY_SURFACE_ID"]"#, "targets TASTY_*"),
        (r#"prefixes = ["tasty_"]"#, "targets TASTY_*"),
        (
            r#"values = [{ name = "TASTY_X", prefixes = ["a"] }]"#,
            "targets TASTY_*",
        ),
        (
            r#"names = ["A-B"]"#,
            "invalid contributes.strip_inherited_env name",
        ),
        (
            r#"prefixes = [""]"#,
            "invalid contributes.strip_inherited_env prefix",
        ),
        (
            r#"names = ["1X"]"#,
            "invalid contributes.strip_inherited_env name",
        ),
        (
            r#"values = [{ name = "AI_AGENT", prefixes = [] }]"#,
            "non-empty value prefixes",
        ),
        (
            r#"values = [{ name = "AI_AGENT", prefixes = [""] }]"#,
            "non-empty value prefixes",
        ),
    ] {
        let err = parse(&strip_env_manifest(body)).unwrap_err().to_string();
        assert!(err.contains(needle), "{body}: got {err}");
    }
}

#[test]
fn hook_events_rejects_empty_key() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [[contributes.hook_events]]
        key = ""
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(
        err.contains("invalid contributes.hook_events key"),
        "got: {err}"
    );
}

#[test]
fn hook_events_rejects_builtin_collision() {
    for builtin in ["process-exit", "bell", "notification"] {
        let s = format!(
            r#"
            manifest_version = 1
            id = "com.example.x"
            name = "X"
            version = "0.1"
            api_version = "1"
            [[contributes.hook_events]]
            key = "{builtin}"
            [entry]
            type = "process"
            command = "x"
        "#
        );
        let err = parse(&s).unwrap_err().to_string();
        assert!(
            err.contains("collides with a built-in hook event"),
            "key '{builtin}' should collide, got: {err}"
        );
    }
}

#[test]
fn hook_events_rejects_wildcard_and_colon() {
    for bad in ["claude-*", "output-match:foo", "idle-timeout:5", "foo.bar"] {
        let s = format!(
            r#"
            manifest_version = 1
            id = "com.example.x"
            name = "X"
            version = "0.1"
            api_version = "1"
            [[contributes.hook_events]]
            key = "{bad}"
            [entry]
            type = "process"
            command = "x"
        "#
        );
        assert!(parse(&s).is_err(), "key '{bad}' should be rejected");
    }
}

#[test]
fn hook_events_rejects_duplicate_key() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [[contributes.hook_events]]
        key = "claude-idle"
        [[contributes.hook_events]]
        key = "claude-idle"
        [entry]
        type = "process"
        command = "x"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

fn extends_skeleton(extra: &str) -> String {
    format!(
        r#"
            manifest_version = 1
            id = "com.example.ext"
            name = "Ext"
            version = "0.1.0"
            api_version = "1"
            [entry]
            type = "process"
            command = "x"
            [extends]
            plugin_id = "com.tasty.clipboard"
            version_req = ">=0.2.0, <0.3.0"
            api_version = "1"
            {extra}
        "#
    )
}

#[test]
fn extends_accepts_valid_hooks() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_ipc]]
            method = "clipboard.add"
            modifies = ["entry"]
            mode = "transform"
            timeout_ms = 100

            [[extends.post_event]]
            event = "clipboard.entry_added"
            mode = "observe"
            timeout_ms = 50
        "#,
    );
    let m = parse(&s).expect("should parse");
    let decl = m.extends.as_ref().expect("extends present");
    assert_eq!(decl.plugin_id, "com.tasty.clipboard");
    assert_eq!(decl.pre_ipc.len(), 1);
    assert_eq!(decl.post_event.len(), 1);
    assert_eq!(decl.pre_ipc[0].mode, HookMode::Transform);
    assert_eq!(decl.post_event[0].mode, HookMode::Observe);
}

#[test]
fn extends_rejects_zero_hooks() {
    let s = extends_skeleton("");
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("at least one hook"), "got: {err}");
}

#[test]
fn extends_rejects_self_target() {
    let s = r#"
        manifest_version = 1
        id = "com.example.ext"
        name = "Ext"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [extends]
        plugin_id = "com.example.ext"
        version_req = ">=0.1.0"
        api_version = "1"
        [[extends.pre_ipc]]
        method = "x.run"
        modifies = ["entry"]
        mode = "transform"
        timeout_ms = 100
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("differ from this plugin"), "got: {err}");
}

#[test]
fn extends_rejects_invalid_version_req() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_ipc]]
            method = "clipboard.add"
            modifies = ["entry"]
            mode = "transform"
            timeout_ms = 100
        "#,
    )
    .replace(">=0.2.0, <0.3.0", "not-a-semver-req~~");
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("version_req"), "got: {err}");
}

#[test]
fn extends_rejects_mismatched_api_version() {
    let s = r#"
        manifest_version = 1
        id = "com.example.ext"
        name = "Ext"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [extends]
        plugin_id = "com.tasty.clipboard"
        version_req = ">=0.2.0, <0.3.0"
        api_version = "999"
        [[extends.pre_ipc]]
        method = "clipboard.add"
        modifies = ["entry"]
        mode = "transform"
        timeout_ms = 100
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("api_version"), "got: {err}");
}

#[test]
fn extends_rejects_timeout_over_max() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_ipc]]
            method = "clipboard.add"
            modifies = ["entry"]
            mode = "transform"
            timeout_ms = 5000
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("exceeds maximum"), "got: {err}");
}

#[test]
fn extends_rejects_zero_timeout() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_ipc]]
            method = "clipboard.add"
            modifies = ["entry"]
            mode = "transform"
            timeout_ms = 0
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("timeout_ms"), "got: {err}");
}

#[test]
fn extends_rejects_event_wildcard() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_event]]
            event = "clipboard.*"
            modifies = ["payload"]
            mode = "transform"
            timeout_ms = 100
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("concrete event key"), "got: {err}");
}

#[test]
fn extends_rejects_ipc_wildcard() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_ipc]]
            method = "clipboard.*"
            modifies = ["entry"]
            mode = "transform"
            timeout_ms = 100
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("concrete method"), "got: {err}");
}

#[test]
fn extends_rejects_transform_without_modifies() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_ipc]]
            method = "clipboard.add"
            modifies = []
            mode = "transform"
            timeout_ms = 100
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("non-empty 'modifies'"), "got: {err}");
}

#[test]
fn ext_permission_token_parses() {
    assert_eq!(
        Permission::from_token("ext:com.tasty.clipboard"),
        Some(Permission::Extension("com.tasty.clipboard".into()))
    );
    // 잘못된 plugin id는 거부.
    assert_eq!(Permission::from_token("ext:Bad-Id"), None);
    assert_eq!(Permission::from_token("ext:"), None);
    // round trip.
    assert_eq!(
        Permission::Extension("com.x.y".into()).as_token(),
        "ext:com.x.y"
    );
}

fn tool_skeleton(extra: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.tooly"
        name = "Tooly"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "tooly"
        [[surface_kinds]]
        kind = "tooly_panel"
        display_name_i18n_key = "tooly.surface"
        [contributes]
        {extra}
        "#,
    )
}

#[test]
fn tool_event_action_parses() {
    let s = tool_skeleton(
        r#"
            [[contributes.tool]]
            id = "open-search"
            label_i18n_key = "tooly.tool.open_search"
            action = { kind = "event", event_key = "tooly.search_requested" }
        "#,
    );
    let m = parse(&s).expect("event tool should parse");
    assert_eq!(m.contributes.tool.len(), 1);
    match &m.contributes.tool[0].action {
        ToolAction::Event { event_key } => assert_eq!(event_key, "tooly.search_requested"),
        other => panic!("expected event action, got {other:?}"),
    }
    // 기본 order_hint = 100
    assert_eq!(m.contributes.tool[0].order_hint, 100);
}

#[test]
fn tool_open_surface_must_reference_declared_kind() {
    let s = tool_skeleton(
        r#"
            [[contributes.tool]]
            id = "open-panel"
            label_i18n_key = "tooly.tool.open_panel"
            action = { kind = "open_surface", surface_kind = "not_declared" }
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(
        err.contains("not declared in this plugin's [[surface_kinds]]"),
        "got: {err}"
    );
}

#[test]
fn tool_id_must_be_unique() {
    let s = tool_skeleton(
        r#"
            [[contributes.tool]]
            id = "dup"
            label_i18n_key = "a"
            action = { kind = "event", event_key = "tooly.a" }
            [[contributes.tool]]
            id = "dup"
            label_i18n_key = "b"
            action = { kind = "event", event_key = "tooly.b" }
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn ui_tool_item_permission_token_parses() {
    assert_eq!(
        Permission::from_token("ui.tool_item"),
        Some(Permission::UiToolItem)
    );
    assert_eq!(Permission::UiToolItem.as_token(), "ui.tool_item");
}

#[test]
fn ui_popup_permission_token_parses() {
    assert_eq!(
        Permission::from_token("ui.popup"),
        Some(Permission::UiPopup)
    );
    assert_eq!(Permission::UiPopup.as_token(), "ui.popup");
}

#[test]
fn agent_permission_token_parses() {
    assert_eq!(
        Permission::from_token("agent"),
        Some(Permission::AgentManage)
    );
    assert_eq!(Permission::AgentManage.as_token(), "agent");
}

#[test]
fn memory_permission_tokens_parse() {
    assert_eq!(
        Permission::from_token("memory.read"),
        Some(Permission::MemoryRead)
    );
    assert_eq!(
        Permission::from_token("memory.write"),
        Some(Permission::MemoryWrite)
    );
    assert_eq!(Permission::MemoryRead.as_token(), "memory.read");
    assert_eq!(Permission::MemoryWrite.as_token(), "memory.write");
}

fn banner_skeleton(extra: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.notifier"
        name = "Notifier"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "notifier"
        [contributes]
        {extra}
        "#,
    )
}

#[test]
fn banner_ipc_trigger_parses_with_defaults() {
    let s = banner_skeleton(
        r#"
            [[contributes.banner]]
            id = "sync-status"
            trigger = { kind = "ipc" }
        "#,
    );
    let m = parse(&s).expect("banner with ipc trigger should parse");
    assert_eq!(m.contributes.banner.len(), 1);
    let b = &m.contributes.banner[0];
    assert_eq!(b.id, "sync-status");
    assert!(matches!(b.trigger, BannerTrigger::Ipc));
    assert_eq!(b.scope, BannerScopeDecl::Surface);
    assert_eq!(b.rendering, BannerRendering::EguiMesh);
    assert!(b.ttl_seconds.is_none());
    assert!(b.size_hint.is_none());
}

#[test]
fn banner_with_ttl_and_size_hint() {
    let s = banner_skeleton(
        r#"
            [[contributes.banner]]
            id = "sync-status"
            trigger = { kind = "ipc" }
            ttl_seconds = 6
            size_hint = { height = 64 }
        "#,
    );
    let m = parse(&s).expect("banner with ttl/size should parse");
    let b = &m.contributes.banner[0];
    assert_eq!(b.ttl_seconds, Some(6));
    assert_eq!(b.size_hint.expect("size_hint set").height, 64);
}

#[test]
fn banner_id_must_be_unique() {
    let s = banner_skeleton(
        r#"
            [[contributes.banner]]
            id = "dup"
            trigger = { kind = "ipc" }
            [[contributes.banner]]
            id = "dup"
            trigger = { kind = "ipc" }
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn banner_zero_ttl_rejected() {
    let s = banner_skeleton(
        r#"
            [[contributes.banner]]
            id = "sync-status"
            trigger = { kind = "ipc" }
            ttl_seconds = 0
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("ttl_seconds"), "got: {err}");
}

#[test]
fn banner_zero_height_rejected() {
    let s = banner_skeleton(
        r#"
            [[contributes.banner]]
            id = "sync-status"
            trigger = { kind = "ipc" }
            size_hint = { height = 0 }
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("height"), "got: {err}");
}

#[test]
fn ui_banner_permission_token_roundtrip() {
    assert_eq!(
        Permission::from_token("ui.banner"),
        Some(Permission::UiBanner)
    );
    assert_eq!(Permission::UiBanner.as_token(), "ui.banner");
}

#[test]
fn extends_filter_mode_allows_empty_modifies() {
    let s = extends_skeleton(
        r#"
            [[extends.pre_ipc]]
            method = "clipboard.add"
            modifies = []
            mode = "filter"
            timeout_ms = 100
        "#,
    );
    let m = parse(&s).expect("filter without modifies should parse");
    assert_eq!(m.extends.unwrap().pre_ipc[0].mode, HookMode::Filter);
}

#[test]
fn file_handler_define_token_parses() {
    assert_eq!(
        Permission::from_token("file_handler.define"),
        Some(Permission::FileHandlerDefine)
    );
    assert_eq!(
        Permission::FileHandlerDefine.as_token(),
        "file_handler.define"
    );
}

#[test]
fn file_handler_extend_handle_tokens_parse() {
    let p = Permission::from_token("file_handler.extend:markdown").unwrap();
    assert_eq!(p, Permission::FileHandlerExtend("markdown".into()));
    assert_eq!(p.as_token(), "file_handler.extend:markdown");

    let p = Permission::from_token("file_handler.handle:pdf").unwrap();
    assert_eq!(p, Permission::FileHandlerHandle("pdf".into()));
    assert_eq!(p.as_token(), "file_handler.handle:pdf");

    // $directory 는 허용 (실제 등록된 reserved id)
    assert!(Permission::from_token("file_handler.handle:$directory").is_some());
}

#[test]
fn file_handler_unknown_sentinel_token_rejected() {
    assert!(Permission::from_token("file_handler.handle:$unknown").is_none());
    assert!(Permission::from_token("file_handler.extend:$unknown").is_none());
}

#[test]
fn agent_turn_report_token_parses_apart_from_agent() {
    assert_eq!(
        Permission::from_token("agent.turn_report"),
        Some(Permission::AgentTurnReport)
    );
    assert_eq!(Permission::AgentTurnReport.as_token(), "agent.turn_report");
    assert_ne!(
        Permission::from_token("agent.turn_report"),
        Permission::from_token("agent")
    );
}

#[test]
fn hook_handler_define_token_parses() {
    assert_eq!(
        Permission::from_token("hook_handler.define"),
        Some(Permission::HookHandlerDefine)
    );
    assert_eq!(
        Permission::HookHandlerDefine.as_token(),
        "hook_handler.define"
    );
}

#[test]
fn hook_handler_handle_token_parses() {
    let p = Permission::from_token("hook_handler.handle:notify").unwrap();
    assert_eq!(p, Permission::HookHandlerHandle("notify".into()));
    assert_eq!(p.as_token(), "hook_handler.handle:notify");
}

#[test]
fn hook_handler_handle_token_bad_scope_rejected() {
    // 대문자·`$`-prefix·32 초과·`.` 는 hook handler short-name 규칙 위반.
    assert!(Permission::from_token("hook_handler.handle:Notify").is_none());
    assert!(Permission::from_token("hook_handler.handle:$directory").is_none());
    assert!(Permission::from_token("hook_handler.handle:").is_none());
    assert!(Permission::from_token("hook_handler.handle:a.b").is_none());
    let too_long = "a".repeat(33);
    assert!(Permission::from_token(&format!("hook_handler.handle:{too_long}")).is_none());
}

fn detector_skeleton(extra: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.pdf"
        name = "PDF"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        {extra}
        "#
    )
}

#[test]
fn new_detector_id_is_accepted() {
    let s = detector_skeleton(
        r#"
            [[contributes.detector]]
            id = "pdf"
            [[contributes.detector.rule]]
            kind = "extension"
            values = ["pdf"]
        "#,
    );
    parse(&s).expect("a new detector id should be accepted");
}

#[test]
fn hook_handler_contribute_is_accepted() {
    let s = detector_skeleton(
        r#"
            [[contributes.hook_handler]]
            id = "notify"
            source = "webhook"
            priority = 100
            [contributes.hook_handler.action]
            kind = "ipc_sequence"
            calls = [{ method = "notification.create", params = { body = "hi" } }]
        "#,
    );
    parse(&s).expect("a hook handler should be accepted");
}

#[test]
fn hook_handler_contribute_bad_id_rejected() {
    let s = detector_skeleton(
        r#"
            [[contributes.hook_handler]]
            id = "Bad_Id"
            source = "webhook"
            priority = 100
            [contributes.hook_handler.action]
            kind = "ipc_sequence"
            calls = []
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(
        err.contains("invalid contributes.hook_handler id"),
        "got: {err}"
    );
}

#[test]
fn hook_handler_contribute_duplicate_id_rejected() {
    let s = detector_skeleton(
        r#"
            [[contributes.hook_handler]]
            id = "notify"
            source = "webhook"
            priority = 100
            [contributes.hook_handler.action]
            kind = "ipc_sequence"
            calls = []

            [[contributes.hook_handler]]
            id = "notify"
            source = "hook"
            priority = 50
            [contributes.hook_handler.action]
            kind = "ipc_sequence"
            calls = []
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn detector_reserved_id_rejected_for_plugin() {
    let s = detector_skeleton(
        r#"
            [[contributes.detector]]
            id = "$mything"
            [[contributes.detector.rule]]
            kind = "extension"
            values = ["x"]
        "#,
    );
    assert!(parse(&s).is_err());
}

#[test]
#[ignore = "production validation 미구현 — handler.action.surface_kind 가 plugin 의 surface_kinds 와 cross-ref 되지 않음. validator 추가 후 ignore 해제."]
fn handler_open_surface_cross_ref() {
    // surface_kind 가 plugin 자체에 없으면 reject
    let s = detector_skeleton(
        r#"
            [[contributes.detector]]
            id = "pdf"
            [[contributes.detector.rule]]
            kind = "extension"
            values = ["pdf"]

            [[contributes.handler]]
            id = "viewer"
            detector = "pdf"
            priority = 100
            [contributes.handler.action]
            kind = "open_surface"
            surface_kind = "missing"
        "#,
    );
    assert!(parse(&s).is_err());
}

#[test]
#[ignore = "production validation 미구현 — PluginHandlerActionDecl 가 'system' kind 를 silently accept. 별 PluginHandlerAction enum (System 제외) 분리 후 ignore 해제."]
fn handler_system_kind_rejected_in_plugin() {
    let s = detector_skeleton(
        r#"
            [[contributes.detector]]
            id = "pdf"
            [[contributes.detector.rule]]
            kind = "extension"
            values = ["pdf"]

            [[contributes.handler]]
            id = "viewer"
            detector = "pdf"
            priority = 100
            [contributes.handler.action]
            kind = "system"
        "#,
    );
    // serde 가 PluginHandlerActionDecl 의 unknown variant 로 reject
    assert!(parse(&s).is_err());
}

#[test]
fn window_spawn_permission_token_roundtrip() {
    assert_eq!(
        Permission::from_token("window.spawn"),
        Some(Permission::WindowSpawn)
    );
    assert_eq!(Permission::WindowSpawn.as_token(), "window.spawn");
}

#[test]
fn surface_kind_default_colors_parses() {
    let s = r##"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        [surface_kinds.default_colors]
        focused_bg = "#000000"
        focused_fg = "#cdd6f4"
        unfocused_bg = "#181825"
        unfocused_fg = "#a6adc8"
    "##;
    let m = parse(s).expect("surface_kinds.default_colors should parse");
    let kind = &m.surface_kinds[0];
    let dc = kind.default_colors.as_ref().expect("default_colors set");
    assert!(dc.focused_bg.is_some());
    assert!(dc.focused_fg.is_some());
}

#[test]
fn surface_kind_default_colors_invalid_hex_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        [surface_kinds.default_colors]
        focused_bg = "not-a-color"
    "#;
    // HexColor 의 Deserialize 가 reject (parse 단계).
    let m: Result<Manifest, _> = toml::from_str(s);
    assert!(m.is_err());
}

fn window_skeleton(extra: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.winapp"
        name = "WinApp"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "winapp"
        [contributes]
        {extra}
        "#,
    )
}

#[test]
fn window_contribute_parses_with_defaults() {
    let s = window_skeleton(
        r#"
            [[contributes.window]]
            id = "editor"
            display_name_i18n_key = "winapp.editor"
        "#,
    );
    let m = parse(&s).expect("window contribute should parse");
    assert_eq!(m.contributes.window.len(), 1);
    let w = &m.contributes.window[0];
    assert_eq!(w.id, "editor");
    assert!(!w.multi_instance);
    assert!(w.default_size.is_none());
}

#[test]
fn window_contribute_with_size_and_multi_instance() {
    let s = window_skeleton(
        r#"
            [[contributes.window]]
            id = "editor"
            display_name_i18n_key = "winapp.editor"
            multi_instance = true
            default_size = { width = 1024, height = 768 }
        "#,
    );
    let m = parse(&s).expect("window contribute with size should parse");
    let w = &m.contributes.window[0];
    assert!(w.multi_instance);
    let sz = w.default_size.expect("default_size set");
    assert_eq!(sz.width, 1024);
    assert_eq!(sz.height, 768);
}

#[test]
fn window_contribute_id_must_be_unique() {
    let s = window_skeleton(
        r#"
            [[contributes.window]]
            id = "dup"
            display_name_i18n_key = "winapp.dup"
            [[contributes.window]]
            id = "dup"
            display_name_i18n_key = "winapp.dup"
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn window_contribute_id_format_validated() {
    let s = window_skeleton(
        r#"
            [[contributes.window]]
            id = "Bad-Id"
            display_name_i18n_key = "winapp.bad"
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("invalid contributes.window id"), "got: {err}");
}

#[test]
fn example_markdown_plugin_manifest_parses() {
    // 실제 번들 Markdown 매니페스트의 호환성을 검사한다.
    let text = include_str!(
        "../../tasty-test-support/fixtures/official-plugins/com.tasty.markdown/tasty-plugin.toml"
    );
    let m = parse(text).expect("example markdown manifest should parse and validate");
    assert_eq!(m.id, "com.tasty.markdown");
    assert_eq!(m.surface_kinds.len(), 1);
    assert!(m.surface_kinds[0].default_colors.is_some());
}

#[test]
fn settings_pages_parses_with_default_empty() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
    "#;
    let m = parse(s).expect("manifest without settings_pages should parse");
    assert!(m.contributes.settings_pages.is_empty());
}

#[test]
fn settings_pages_with_font_override_parses() {
    let s = r#"
        manifest_version = 1
        id = "com.tasty.markdown"
        name = "Markdown"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.settings_pages]]
        id = "markdown"
        title_key = "settings.subtab.markdown"
        category = "appearance"

        [[contributes.settings_pages.items]]
        kind = "font_override"
        id = "font"
        label_key = "settings.markdown.font"
        storage_key = "markdown"
    "#;
    let m = parse(s).expect("settings_pages with font_override should parse");
    assert_eq!(m.contributes.settings_pages.len(), 1);
    let page = &m.contributes.settings_pages[0];
    assert_eq!(page.id, "markdown");
    assert_eq!(page.title_key, "settings.subtab.markdown");
    assert_eq!(page.category, SettingsCategory::Appearance);
    assert_eq!(page.items.len(), 1);
    match &page.items[0] {
        SettingsItemDecl::FontOverride {
            id,
            label_key,
            storage_key,
        } => {
            assert_eq!(id, "font");
            assert_eq!(label_key, "settings.markdown.font");
            assert_eq!(storage_key, "markdown");
        }
        other => panic!("expected FontOverride, got {other:?}"),
    }
    // permission token round-trip
    assert_eq!(
        Permission::from_token("ui.settings_page"),
        Some(Permission::UiSettingsPage)
    );
    assert_eq!(Permission::UiSettingsPage.as_token(), "ui.settings_page");
}

/// 공통 manifest preamble + 주어진 items toml 을 합쳐 한 페이지짜리 매니페스트를 만든다.
fn settings_items_manifest(items: &str) -> String {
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
        category = "appearance"
{items}
    "#
    )
}

#[test]
fn settings_pages_toggle_select_number_parse() {
    let s = settings_items_manifest(
        r#"
        [[contributes.settings_pages.items]]
        kind = "toggle"
        id = "wrap"
        label_key = "x.wrap"
        storage_key = "wrap"
        default = true

        [[contributes.settings_pages.items]]
        kind = "select"
        id = "scheme"
        label_key = "x.scheme"
        storage_key = "scheme"
        default = "dark"
        [[contributes.settings_pages.items.options]]
        value = "light"
        label_key = "x.light"
        [[contributes.settings_pages.items.options]]
        value = "dark"
        label_key = "x.dark"

        [[contributes.settings_pages.items]]
        kind = "number"
        id = "zoom"
        label_key = "x.zoom"
        storage_key = "zoom"
        default = 100.0
        min = 50.0
        max = 200.0
        suffix_key = "x.percent"
        "#,
    );
    let m = parse(&s).expect("toggle/select/number page should parse + validate");
    let items = &m.contributes.settings_pages[0].items;
    assert_eq!(items.len(), 3);
    match &items[0] {
        SettingsItemDecl::Toggle { id, default: d, .. } => {
            assert_eq!(id, "wrap");
            assert!(*d);
        }
        other => panic!("expected Toggle, got {other:?}"),
    }
    match &items[1] {
        SettingsItemDecl::Select {
            options, default, ..
        } => {
            assert_eq!(default, "dark");
            assert_eq!(options.len(), 2);
            assert_eq!(options[0].value, "light");
            assert_eq!(options[1].label_key, "x.dark");
        }
        other => panic!("expected Select, got {other:?}"),
    }
    match &items[2] {
        SettingsItemDecl::Number {
            default,
            min,
            max,
            suffix_key,
            integer,
            ..
        } => {
            assert!(!integer, "an undeclared integer reads false");
            assert_eq!(default.value(), 100.0);
            assert_eq!(min.map(DeclaredNumber::value), Some(50.0));
            assert_eq!(max.map(DeclaredNumber::value), Some(200.0));
            assert_eq!(suffix_key.as_deref(), Some("x.percent"));
        }
        other => panic!("expected Number, got {other:?}"),
    }
}

#[test]
fn settings_pages_select_default_not_in_options_rejected() {
    let s = settings_items_manifest(
        r#"
        [[contributes.settings_pages.items]]
        kind = "select"
        id = "scheme"
        label_key = "x.scheme"
        storage_key = "scheme"
        default = "sepia"
        [[contributes.settings_pages.items.options]]
        value = "light"
        label_key = "x.light"
        [[contributes.settings_pages.items.options]]
        value = "dark"
        label_key = "x.dark"
        "#,
    );
    let err = parse(&s).expect_err("select default not in options must fail");
    assert!(
        err.to_string().contains("not among options"),
        "unexpected error: {err}"
    );
}

#[test]
fn settings_pages_number_min_gt_max_rejected() {
    let s = settings_items_manifest(
        r#"
        [[contributes.settings_pages.items]]
        kind = "number"
        id = "zoom"
        label_key = "x.zoom"
        storage_key = "zoom"
        default = 100.0
        min = 200.0
        max = 50.0
        "#,
    );
    let err = parse(&s).expect_err("number min > max must fail");
    assert!(err.to_string().contains("min"), "unexpected error: {err}");
}

/// `kind = "number"` 항목 하나(`id = "count"`)에 주어진 키 줄을 붙인다.
fn number_item_manifest(keys: &str) -> String {
    settings_items_manifest(&format!(
        r#"
        [[contributes.settings_pages.items]]
        kind = "number"
        id = "count"
        label_key = "x.count"
        storage_key = "count"
{keys}
        "#
    ))
}

fn number_item_integer(m: &Manifest) -> bool {
    match &m.contributes.settings_pages[0].items[0] {
        SettingsItemDecl::Number { integer, .. } => *integer,
        other => panic!("expected number, got {other:?}"),
    }
}

#[test]
fn settings_pages_number_integer_flag_is_read() {
    let m = parse(&number_item_manifest(
        "        integer = true\n        default = 3\n        min = 1",
    ))
    .expect("valid integer number");
    assert!(number_item_integer(&m));
}

#[test]
fn settings_pages_number_without_integer_reads_false() {
    let m = parse(&number_item_manifest("        default = 6.5")).expect("valid number");
    assert!(!number_item_integer(&m));
    let explicit = parse(&number_item_manifest(
        "        integer = false\n        default = 6.5",
    ))
    .expect("valid number");
    assert!(!number_item_integer(&explicit));
}

/// 정수 선언의 `default`·`min`·`max` 를 TOML 실수 꼴로 적으면 값이 정수여도 검증이 기존 꼴 문구로 거절한다.
#[test]
fn settings_pages_number_integer_rejects_float_literals() {
    let cases = [
        ("default = 12.0", "default (12.0)"),
        ("default = 6.5", "default (6.5)"),
        ("default = 1e3", "default (1000.0)"),
        ("default = 0\n        min = -0.5", "min (-0.5)"),
        ("default = 3\n        min = 1.0", "min (1.0)"),
        ("default = 3\n        max = 10.5", "max (10.5)"),
        ("default = nan", "default (NaN)"),
        ("default = inf", "default (inf)"),
        ("default = 3\n        min = -inf", "min (-inf)"),
        ("default = 3\n        max = inf", "max (inf)"),
        ("default = 3\n        min = nan", "min (NaN)"),
    ];
    for (keys, field) in cases {
        let s = number_item_manifest(&format!("        integer = true\n        {keys}"));
        let err = parse(&s).expect_err(keys).to_string();
        assert!(
            err.contains("contributes.settings_pages 'x' item 'count': integer number")
                && err.contains(field)
                && err.contains("must be a TOML integer"),
            "{keys}: unexpected error: {err}"
        );
    }
}

/// TOML 정수 꼴만 쓴 정수 선언(경계 생략, 큰 정수 포함)은 통과한다. 같은 실수 꼴 선언도 `integer` 가 없으면 통과한다.
#[test]
fn settings_pages_number_integer_accepts_integer_literals() {
    for keys in [
        "",
        "default = 3",
        "default = 3\n        min = 1",
        "default = -2\n        min = -5\n        max = 0",
        "default = 9007199254740993",
    ] {
        let s = number_item_manifest(&format!("        integer = true\n        {keys}"));
        let m = parse(&s).unwrap_or_else(|e| panic!("{keys}: {e}"));
        assert!(number_item_integer(&m), "{keys}");
    }
    for keys in [
        "default = 12.0",
        "default = 6.5",
        "default = 0.0\n        min = -0.5",
        "default = 3.0\n        max = 10.5",
        "default = 3.0\n        max = inf",
    ] {
        parse(&number_item_manifest(&format!("        {keys}")))
            .unwrap_or_else(|e| panic!("{keys}: {e}"));
    }
}

/// 정수 선언의 경계·`default` 는 적은 정수 그대로 읽고 정확히 비교한다. f64 로는 같은 수가 되는 역전된
/// 선언(2^53+1 > 2^53)을 거절하고, 같은 값을 정수 선언 없이 적으면 지금처럼 f64 로 비교해 통과한다.
#[test]
fn settings_pages_integer_declaration_compares_exact_integers() {
    let inverted = "default = 9007199254740992\n        min = 9007199254740993\n        max = 9007199254740992";
    let err = parse(&number_item_manifest(&format!(
        "        integer = true\n        {inverted}"
    )))
    .expect_err("inverted exact integers")
    .to_string();
    assert!(
        err.contains("number min (9007199254740993) > max (9007199254740992)"),
        "unexpected error: {err}"
    );
    parse(&number_item_manifest(&format!("        {inverted}")))
        .expect("without integer the values compare as f64");
    let above = "default = 9007199254740993\n        max = 9007199254740992";
    let err = parse(&number_item_manifest(&format!(
        "        integer = true\n        {above}"
    )))
    .expect_err("default above max")
    .to_string();
    assert!(err.contains("default (9007199254740993) > max"), "{err}");
    let m = parse(&number_item_manifest(
        "        integer = true\n        default = 0\n        max = -9007199254740993",
    ))
    .expect_err("default above a negative max")
    .to_string();
    assert!(m.contains("default (0) > max (-9007199254740993)"), "{m}");
    let m = parse(&number_item_manifest(
        "        integer = true\n        default = -9007199254740993\n        min = -9223372036854775808\n        max = -9007199254740993",
    ))
    .expect("exact bounds");
    let rule = m.contributes.settings_pages[0].items[0]
        .integer_rule()
        .expect("integer rule");
    assert_eq!(rule.min, Some(i64::MIN));
    assert_eq!(rule.max, Some(-9_007_199_254_740_993));
    assert_eq!(rule.conform(0), -9_007_199_254_740_993);
}

#[test]
fn settings_pages_invalid_storage_key_rejected() {
    let s = settings_items_manifest(
        r#"
        [[contributes.settings_pages.items]]
        kind = "toggle"
        id = "wrap"
        label_key = "x.wrap"
        storage_key = "Wrap!"
        "#,
    );
    let err = parse(&s).expect_err("invalid storage_key must fail");
    assert!(
        err.to_string().contains("storage_key"),
        "unexpected error: {err}"
    );
}

#[test]
fn settings_category_plugin_deserializes() {
    let cat: SettingsCategory =
        serde_json::from_str(r#""plugin""#).expect("\"plugin\" should deserialize");
    assert_eq!(cat, SettingsCategory::Plugin);
}

#[test]
fn settings_pages_with_plugin_category_parses() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.settings_pages]]
        id = "main"
        title_key = "settings.subtab.x_main"
        category = "plugin"
    "#;
    let m = parse(s).expect("category = \"plugin\" should be accepted");
    assert_eq!(m.contributes.settings_pages.len(), 1);
    assert_eq!(
        m.contributes.settings_pages[0].category,
        SettingsCategory::Plugin
    );
}

#[test]
fn surface_kind_decl_new_fields_default() {
    // 기본값이 있는 필드를 생략해도 기존 매니페스트를 읽을 수 있어야 한다.
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
    "#;
    let m = parse(s).expect("manifest without new surface_kind fields should parse");
    let kind = &m.surface_kinds[0];
    assert!(kind.required_params.is_empty());
    assert!(kind.param_aliases.is_empty());
    assert!(!kind.consumes_egui_input);
    assert!(kind.preset_fields.is_empty());

    // 명시 지정도 round-trip 되는지.
    let s2 = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        required_params = ["file"]
        consumes_egui_input = true
        [surface_kinds.param_aliases]
        file_path = "file"
    "#;
    let m2 = parse(s2).expect("manifest with new surface_kind fields should parse");
    let kind2 = &m2.surface_kinds[0];
    assert_eq!(kind2.required_params, vec!["file".to_string()]);
    assert!(kind2.consumes_egui_input);
    assert_eq!(kind2.param_aliases.get("file_path"), Some(&"file".into()));
}

#[test]
fn surface_kind_preset_fields_parse() {
    use crate::types::PresetFieldInputType;
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "markdown"
        display_name_i18n_key = "k"
        [[surface_kinds.preset_fields]]
        id = "file"
        label_key = "preset.field.file"
        param_key = "file"
        input_type = "file_path"
        required = true
        placeholder_key = "preset.field.file_hint"
        derive_cwd = true
    "#;
    let m = parse(s).expect("manifest with preset_fields should parse");
    let fields = &m.surface_kinds[0].preset_fields;
    assert_eq!(fields.len(), 1);
    let f = &fields[0];
    assert_eq!(f.id, "file");
    assert_eq!(f.param_key, "file");
    assert_eq!(f.input_type, PresetFieldInputType::FilePath);
    assert!(f.required);
    assert!(f.derive_cwd);
    assert_eq!(f.placeholder_key.as_deref(), Some("preset.field.file_hint"));
}

#[test]
fn preset_field_input_type_defaults_to_text() {
    use crate::types::PresetFieldInputType;
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        [[surface_kinds.preset_fields]]
        id = "note"
        label_key = "l"
        param_key = "note"
    "#;
    let m = parse(s).expect("preset_field without input_type should default to text");
    let f = &m.surface_kinds[0].preset_fields[0];
    assert_eq!(f.input_type, PresetFieldInputType::Text);
    assert!(!f.required);
    assert!(!f.derive_cwd);
}

#[test]
fn preset_field_derive_cwd_requires_file_path() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        [[surface_kinds.preset_fields]]
        id = "u"
        label_key = "l"
        param_key = "url"
        input_type = "url"
        derive_cwd = true
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("derive_cwd"), "got: {err}");
}

#[test]
fn preset_field_duplicate_id_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        [[surface_kinds.preset_fields]]
        id = "dup"
        label_key = "l"
        param_key = "a"
        [[surface_kinds.preset_fields]]
        id = "dup"
        label_key = "l"
        param_key = "b"
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("declared twice"), "got: {err}");
}

#[test]
fn preset_field_empty_param_key_rejected() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        [[surface_kinds.preset_fields]]
        id = "f"
        label_key = "l"
        param_key = ""
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("param_key"), "got: {err}");
}

#[test]
fn required_params_must_match_required_preset_field() {
    // required_params 는 preset_fields 의 required=true param_key 집합과 정합해야 한다.
    let mismatch = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "foo"
        display_name_i18n_key = "k"
        required_params = ["file"]
        [[surface_kinds.preset_fields]]
        id = "file"
        label_key = "l"
        param_key = "file"
        input_type = "file_path"
    "#;
    // required=false 라 required_params 와 어긋남 → 거부.
    let err = parse(mismatch).unwrap_err().to_string();
    assert!(err.contains("required_params"), "got: {err}");

    // required=true 로 정합하면 통과.
    let ok = mismatch.replace(
        r#"input_type = "file_path""#,
        "input_type = \"file_path\"\n        required = true",
    );
    parse(&ok).expect("required_params matching a required field should parse");
}

#[test]
fn window_contribute_zero_default_size_rejected() {
    let s = window_skeleton(
        r#"
            [[contributes.window]]
            id = "editor"
            display_name_i18n_key = "winapp.editor"
            default_size = { width = 0, height = 768 }
        "#,
    );
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("default_size"), "got: {err}");
}

#[test]
fn auto_wait_decl_parses_with_defaults() {
    // auto_wait의 기본 인자 이름과 생략 가능한 매핑을 확인한다.
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "ex"

        [[contributes.cli]]
        name = "ex"
        subcommands = [
          { name = "spawn", ipc_method = "ex.spawn", args = "g", auto_wait = { method = "ex.wait", map_from_response = { parent_surface_id = "surface", child_index = "child_index" }, polling = { state_field = "state", terminal_states = ["idle"], interval_ms = 500 } } },
        ]

        [contributes.cli.arg_groups.g]
    "#;
    let m = parse(s).expect("manifest should parse");
    let sub = &m.contributes.cli[0].subcommands[0];
    let aw = sub.auto_wait.as_ref().expect("auto_wait declared");
    assert_eq!(aw.method, "ex.wait");
    assert_eq!(aw.no_wait_field, "no_wait");
    assert_eq!(aw.timeout_field, "timeout");
    assert!(aw.map_from_request.is_empty());
}

#[test]
fn rejects_output_on_a_subcommand_that_polls() {
    let manifest = |extra: &str| {
        format!(
            r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "ex"

        [[contributes.cli]]
        name = "ex"
        subcommands = [
          {{ name = "list", ipc_method = "ex.list", args = "g", output = "child_table"{extra} }},
        ]

        [contributes.cli.arg_groups.g]
    "#
        )
    };
    let plain = parse(&manifest("")).expect("output alone is valid");
    assert_eq!(
        plain.contributes.cli[0].subcommands[0].output,
        Some(CliOutputDecl::ChildTable)
    );
    let polling =
        r#", polling = { state_field = "state", terminal_states = ["idle"], interval_ms = 500 }"#;
    let err = parse(&manifest(polling)).unwrap_err().to_string();
    assert!(err.contains("output"), "got: {err}");
}

#[test]
fn rejects_subcommand_with_both_polling_and_auto_wait() {
    // polling과 auto_wait는 동시에 선언할 수 없다.
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "ex"

        [[contributes.cli]]
        name = "ex"
        subcommands = [
          { name = "spawn", ipc_method = "ex.spawn", args = "g", polling = { state_field = "state", terminal_states = ["idle"], interval_ms = 500 }, auto_wait = { method = "ex.wait", polling = { state_field = "state", terminal_states = ["idle"], interval_ms = 500 } } },
        ]

        [contributes.cli.arg_groups.g]
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("auto_wait"), "got: {err}");
}

fn auto_wait_strategy_manifest(strategy: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "ex"

        [[contributes.cli]]
        name = "ex"
        subcommands = [
          {{ name = "spawn", ipc_method = "ex.spawn", args = "g", auto_wait = {{ method = "ex.wait", strategy = "{strategy}" }} }},
        ]

        [contributes.cli.arg_groups.g]
    "#
    )
}

#[test]
fn auto_wait_strategy_parses_when_owner_prefix_matches_plugin_id() {
    // strategy 의 owner-prefix 가 자기 자신의 plugin id 와 같으면 통과.
    let s = auto_wait_strategy_manifest("com.example.x/wait-ready");
    let m = parse(&s).expect("own-prefixed strategy reference should parse");
    let aw = m.contributes.cli[0].subcommands[0]
        .auto_wait
        .as_ref()
        .expect("auto_wait declared");
    assert_eq!(aw.strategy.as_deref(), Some("com.example.x/wait-ready"));
    assert!(aw.polling.is_none());
}

#[test]
fn auto_wait_strategy_rejects_mismatched_owner_prefix() {
    // 같은 매니페스트에서만 전략을 찾으므로 다른 플러그인 참조는 거부한다.
    let s = auto_wait_strategy_manifest("com.other.plugin/wait-ready");
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("does not"), "got: {err}");
}

#[test]
fn auto_wait_strategy_rejects_missing_owner_prefix() {
    // '/' 구분자가 없으면 owner-prefix 를 판정할 수 없어 거부.
    let s = auto_wait_strategy_manifest("wait-ready");
    let err = parse(&s).unwrap_err().to_string();
    assert!(err.contains("no owner prefix"), "got: {err}");
}

#[test]
fn auto_wait_rejects_neither_polling_nor_strategy() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "ex"

        [[contributes.cli]]
        name = "ex"
        subcommands = [
          { name = "spawn", ipc_method = "ex.spawn", args = "g", auto_wait = { method = "ex.wait" } },
        ]

        [contributes.cli.arg_groups.g]
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("neither"), "got: {err}");
}

#[test]
fn auto_wait_rejects_both_polling_and_strategy() {
    let s = r#"
        manifest_version = 1
        id = "com.example.x"
        name = "X"
        version = "0.1"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"

        [[contributes.ipc_namespace]]
        prefix = "ex"

        [[contributes.cli]]
        name = "ex"
        subcommands = [
          { name = "spawn", ipc_method = "ex.spawn", args = "g", auto_wait = { method = "ex.wait", strategy = "com.example.x/wait-ready", polling = { state_field = "state", terminal_states = ["idle"], interval_ms = 500 } } },
        ]

        [contributes.cli.arg_groups.g]
    "#;
    let err = parse(s).unwrap_err().to_string();
    assert!(err.contains("both"), "got: {err}");
}

#[test]
fn completion_strategy_decl_parses_with_defaults_and_converts_to_polling_decl() {
    // 공용 전략 타입의 기본값과 CLI 폴링 설정으로의 변환을 검사한다.
    let s = r#"
        poll_method = "ex.wait"
        state_field = "state"
        terminal_states = ["idle", "exited"]
    "#;
    let decl: CompletionStrategyDecl = toml::from_str(s).expect("minimal decl should parse");
    assert_eq!(decl.interval_ms, 500, "interval_ms should default to 500");
    assert_eq!(decl.timeout_ms, None);
    assert!(decl.map_from_response.is_empty());
    assert!(decl.map_from_request.is_empty());

    let polling = decl.to_polling_decl();
    assert_eq!(polling.state_field, "state");
    assert_eq!(polling.terminal_states, vec!["idle", "exited"]);
    assert_eq!(polling.interval_ms, 500);
    assert_eq!(
        polling.timeout_field, None,
        "named-strategy path does not support a CLI --timeout override in this round"
    );
}

/// 도움말 분류 필드는 선택 사항이다. 생략한 옛 매니페스트도 그대로 읽힌다.
#[test]
fn cli_help_group_and_internal_are_optional() {
    let s = r#"
        manifest_version = 1
        id = "com.example.groups"
        name = "Groups"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[contributes.ipc_namespace]]
        prefix = "groups"
        [[contributes.cli]]
        name = "groups"
        help_group = "agents"
        subcommands = [
          { name = "run", ipc_method = "groups.run", args = "none" },
          { name = "hook", internal = true, ipc_method = "groups.hook", args = "none" },
        ]
        [contributes.cli.arg_groups.none]
        [[contributes.cli]]
        name = "legacy"
        subcommands = [{ name = "run", ipc_method = "groups.legacy", args = "none" }]
        [contributes.cli.arg_groups.none]
    "#;
    let m = parse(s).expect("should parse");
    let cli = &m.contributes.cli;
    assert_eq!(cli[0].help_group.as_deref(), Some("agents"));
    assert!(!cli[0].subcommands[0].internal);
    assert!(cli[0].subcommands[1].internal);
    assert_eq!(cli[1].help_group, None);
    assert!(!cli[1].subcommands[0].internal);
}

fn webview_kind_manifest(rendering: &str, defaults: &str) -> String {
    format!(
        r#"
        manifest_version = 1
        id = "com.example.view"
        name = "View"
        version = "0.1.0"
        api_version = "1"
        [entry]
        type = "process"
        command = "x"
        [[surface_kinds]]
        kind = "view"
        display_name_i18n_key = "k"
        rendering = "{rendering}"
        [surface_kinds.webview_defaults]
        {defaults}
    "#
    )
}

#[test]
fn webview_defaults_parse_for_webview_kind() {
    let m = parse(&webview_kind_manifest(
        "webview",
        "zoom = 150.0\nsandbox_scripts = false\nallow_remote_content = true\ncolor_scheme = \"dark\"",
    ))
    .expect("should parse");
    assert_eq!(
        m.surface_kinds[0].webview_defaults,
        Some(WebViewDefaultsDecl {
            zoom: Some(150.0),
            sandbox_scripts: Some(false),
            allow_remote_content: Some(true),
            color_scheme: Some("dark".to_string()),
        })
    );
}

#[test]
fn webview_defaults_rejected_outside_webview_kind_or_range() {
    assert!(parse(&webview_kind_manifest("remote", "sandbox_scripts = false")).is_err());
    assert!(parse(&webview_kind_manifest("webview", "zoom = 10.0")).is_err());
    assert!(parse(&webview_kind_manifest("webview", "zoom = 600.0")).is_err());
    assert!(
        parse(&webview_kind_manifest(
            "webview",
            "color_scheme = \"sepia\""
        ))
        .is_err()
    );
    assert!(parse(&webview_kind_manifest("webview", "javascript = true")).is_err());
}

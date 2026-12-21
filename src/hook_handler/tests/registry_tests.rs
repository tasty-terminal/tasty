//! 훅 핸들러 병합·정렬·바인딩 제한·사용자 설정 저장과 재로딩 검사.

use super::*;
use crate::hook_handler::types::{HookHandlerId, IpcCall, validate_binding};

fn load_host(reg: &HookHandlerRegistry) {
    reg.install_host_defaults(include_str!("../defaults/default-hook-handlers.toml"));
}

const HOST_NOTIFY_ID: &str = "host/webhook-notify";
const HOST_COMMAND_COMPLETED_ID: &str = "host/command-completed";

fn plugin_ipc(
    short: &str,
    source: HookSource,
    priority: i32,
    method: &str,
) -> HookHandlerDecl<PluginHookHandlerActionDecl> {
    HookHandlerDecl::<PluginHookHandlerActionDecl> {
        id: short.into(),
        source,
        priority,
        display_name_i18n_key: None,
        disabled: false,
        action: PluginHookHandlerActionDecl::IpcSequence {
            calls: vec![IpcCall {
                method: method.into(),
                params: serde_json::json!({}),
            }],
        },
    }
}

fn write_user_toml(dir: &tempfile::TempDir, body: &str) -> std::path::PathBuf {
    let p = dir.path().join_local("hook-handlers.toml");
    std::fs::write(&p, body).unwrap();
    p
}

#[test]
fn host_defaults_load() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let h = reg
        .get(&HookHandlerId::new(HOST_NOTIFY_ID))
        .expect("host handler");
    assert_eq!(h.source, HookSource::Webhook);
    assert_eq!(h.owner, HookHandlerOwner::Host);
    assert!(matches!(h.action, HookHandlerAction::IpcSequence { .. }));
    assert!(reg.contains(&HookHandlerId::new(HOST_NOTIFY_ID)));
}

#[test]
fn all_handlers_returns_every_enabled() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    assert_eq!(reg.all_handlers().len(), 2);
    assert_eq!(
        reg.list_handlers(),
        vec![
            HookHandlerId::new(HOST_COMMAND_COMPLETED_ID),
            HookHandlerId::new(HOST_NOTIFY_ID),
        ]
    );
}

#[test]
fn all_handlers_including_disabled_shows_disabled() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    reg.set_user_handler_disabled(&HookHandlerId::new(HOST_NOTIFY_ID), true);
    reg.set_user_handler_disabled(&HookHandlerId::new(HOST_COMMAND_COMPLETED_ID), true);
    assert!(reg.all_handlers().is_empty());
    let full = reg.all_handlers_including_disabled();
    assert_eq!(full.len(), 2);
    assert!(full.iter().all(|h| h.disabled));
    assert!(
        full.iter()
            .any(|h| h.id == HookHandlerId::new(HOST_NOTIFY_ID))
    );
    assert!(
        full.iter()
            .any(|h| h.id == HookHandlerId::new(HOST_COMMAND_COMPLETED_ID))
    );
}

#[test]
fn plugin_install_and_lower_priority_sorts_first() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    reg.install_plugin_handlers(
        "com.example.hook",
        &[plugin_ipc(
            "relay",
            HookSource::Webhook,
            10,
            "notification.create",
        )],
    );
    let v = reg.handlers_for_source(TriggerSource::Webhook);
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].id.as_str(), "com.example.hook/relay");
    assert_eq!(v[1].id.as_str(), HOST_NOTIFY_ID);
}

#[test]
fn uninstall_plugin_removes_only_its_handlers() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    reg.install_plugin_handlers(
        "com.example.hook",
        &[plugin_ipc(
            "relay",
            HookSource::Any,
            20,
            "notification.create",
        )],
    );
    assert_eq!(reg.all_handlers().len(), 3);
    reg.uninstall_plugin("com.example.hook");
    let v = reg.all_handlers();
    assert_eq!(v.len(), 2);
    assert!(v.iter().any(|h| h.id.as_str() == HOST_NOTIFY_ID));
    assert!(v.iter().any(|h| h.id.as_str() == HOST_COMMAND_COMPLETED_ID));
}

#[test]
fn plugin_reinstall_is_idempotent() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let decls = [plugin_ipc(
        "relay",
        HookSource::Any,
        30,
        "notification.create",
    )];
    reg.install_plugin_handlers("com.example.hook", &decls);
    reg.install_plugin_handlers("com.example.hook", &decls);
    assert_eq!(reg.all_handlers().len(), 3);
}

#[test]
fn owner_tiebreak_user_gt_plugin_gt_host() {
    let reg = HookHandlerRegistry::new();
    reg.install_host_defaults(
        r#"
        [[handler]]
        id = "same"
        source = "any"
        priority = 50
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]
        "#,
    );
    reg.install_plugin_handlers(
        "com.example.hook",
        &[plugin_ipc(
            "same",
            HookSource::Any,
            50,
            "notification.create",
        )],
    );
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        r#"
        [[handler]]
        id = "user/same"
        source = "any"
        priority = 50
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]
        "#,
    );
    reg.install_user_config(&p);

    let v = reg.handlers_for_source(TriggerSource::Hook);
    let ids: Vec<&str> = v.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids[0], "user/same");
    assert_eq!(ids[1], "com.example.hook/same");
    assert_eq!(ids[2], "host/same");
}

/// plugin 설치 순서나 재시작과 무관하게 사용자 설정이 우선해야 한다.
const PLUGIN_PATCH_ID: &str = "com.example.hookp/notify";

fn user_patch_for_plugin(dir: &tempfile::TempDir) -> std::path::PathBuf {
    write_user_toml(
        dir,
        &format!(
            r#"
            [[handler]]
            id = "{PLUGIN_PATCH_ID}"
            priority = 10
            display_name_i18n_key = "user.key"
            "#
        ),
    )
}

fn plugin_notify() -> HookHandlerDecl<PluginHookHandlerActionDecl> {
    let mut d = plugin_ipc("notify", HookSource::Webhook, 50, "notification.create");
    d.display_name_i18n_key = Some("plugin.key".into());
    d
}

#[test]
fn a_user_patch_wins_over_a_plugin_installed_after_the_boot_load() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let dir = tempfile::tempdir().unwrap();
    reg.install_user_config(&user_patch_for_plugin(&dir));
    reg.install_plugin_handlers("com.example.hookp", &[plugin_notify()]);
    let h = reg.get(&HookHandlerId::new(PLUGIN_PATCH_ID)).unwrap();
    assert_eq!(h.priority, 10);
    assert_eq!(h.display_name_i18n_key.as_deref(), Some("user.key"));
    assert_eq!(h.owner, HookHandlerOwner::User);
    assert_eq!(h.source, HookSource::Webhook);
}

#[test]
fn a_user_patch_wins_over_a_plugin_that_contributes_later_without_a_reload() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    reg.install_plugin_handlers("com.example.hookp", &[plugin_notify()]);
    let dir = tempfile::tempdir().unwrap();
    reg.reload_user_config(&user_patch_for_plugin(&dir));
    assert_eq!(
        reg.get(&HookHandlerId::new(PLUGIN_PATCH_ID))
            .unwrap()
            .priority,
        10
    );
    reg.uninstall_plugin("com.example.hookp");
    reg.install_plugin_handlers("com.example.hookp", &[plugin_notify()]);
    let h = reg.get(&HookHandlerId::new(PLUGIN_PATCH_ID)).unwrap();
    assert_eq!(h.priority, 10);
    assert_eq!(h.display_name_i18n_key.as_deref(), Some("user.key"));
    assert_eq!(h.owner, HookHandlerOwner::User);
}

#[test]
fn user_can_disable_host_handler() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        &format!(
            r#"
            [[handler]]
            id = "{HOST_NOTIFY_ID}"
            disabled = true
            "#
        ),
    );
    reg.install_user_config(&p);
    assert!(reg.handlers_for_source(TriggerSource::Webhook).is_empty());
    let h = reg.get(&HookHandlerId::new(HOST_NOTIFY_ID)).unwrap();
    assert!(h.disabled);
    assert_eq!(h.owner, HookHandlerOwner::User);
    assert!(matches!(h.action, HookHandlerAction::IpcSequence { .. }));
}

#[test]
fn user_patch_overrides_priority_only() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        &format!(
            r#"
            [[handler]]
            id = "{HOST_NOTIFY_ID}"
            priority = 5
            "#
        ),
    );
    reg.install_user_config(&p);
    let h = reg.get(&HookHandlerId::new(HOST_NOTIFY_ID)).unwrap();
    assert_eq!(h.priority, 5);
    assert!(matches!(h.action, HookHandlerAction::IpcSequence { .. }));
}

#[test]
fn upsert_user_handler_adds_user_origin() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    reg.upsert_user_handler(UserHookHandlerUpsertDecl {
        id: "user/my-hook".into(),
        source: Some(HookSource::Any),
        priority: Some(15),
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHookHandlerActionDecl::IpcSequence {
            calls: vec![IpcCall {
                method: "notification.create".into(),
                params: serde_json::json!({ "body": "hi" }),
            }],
        }),
    })
    .expect("upsert ok");
    let h = reg.get(&HookHandlerId::new("user/my-hook")).unwrap();
    assert_eq!(h.owner, HookHandlerOwner::User);
    assert_eq!(h.priority, 15);
}

/// 일부 필드 편집이 나머지 사용자 값을 지우지 않는지 확인한다.
#[test]
fn upsert_user_handler_keeps_fields_the_patch_did_not_mention() {
    let reg = HookHandlerRegistry::new();
    reg.upsert_user_handler(UserHookHandlerUpsertDecl {
        id: "user/keep".into(),
        source: Some(HookSource::Webhook),
        priority: Some(5),
        display_name_i18n_key: Some("k".into()),
        disabled: Some(false),
        action: Some(UserHookHandlerActionDecl::IpcSequence {
            calls: vec![IpcCall {
                method: "notification.create".into(),
                params: serde_json::json!({ "body": "one" }),
            }],
        }),
    })
    .expect("create ok");

    reg.upsert_user_handler(UserHookHandlerUpsertDecl {
        id: "user/keep".into(),
        source: None,
        priority: None,
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHookHandlerActionDecl::IpcSequence {
            calls: vec![
                IpcCall {
                    method: "notification.create".into(),
                    params: serde_json::json!({ "body": "one" }),
                },
                IpcCall {
                    method: "notification.create".into(),
                    params: serde_json::json!({ "body": "two" }),
                },
            ],
        }),
    })
    .expect("edit ok");

    let h = reg
        .get(&HookHandlerId::new("user/keep"))
        .expect("편집한 핸들러가 조회에서 사라지면 안 된다");
    assert_eq!(h.source, HookSource::Webhook, "안 준 source 가 지워졌다");
    assert_eq!(h.priority, 5, "안 준 priority 가 지워졌다");
    assert_eq!(h.display_name_i18n_key.as_deref(), Some("k"));
    match &h.action {
        HookHandlerAction::IpcSequence { calls } => {
            assert_eq!(calls.len(), 2, "새 action이 반영돼야 한다")
        }
        other => panic!("expected ipc_sequence, got {other:?}"),
    }

    let toml = reg.export_user_config();
    assert!(
        toml.contains("webhook"),
        "영속 텍스트에 source 가 없다:\n{toml}"
    );
    assert!(
        toml.contains("priority"),
        "영속 텍스트에 priority 가 없다:\n{toml}"
    );
}

/// 기존 source를 유지한 채 셸 명령만 수정할 수 있어야 한다.
#[test]
fn upsert_user_handler_shell_edit_keeps_its_hook_source() {
    let reg = HookHandlerRegistry::new();
    reg.upsert_user_handler(UserHookHandlerUpsertDecl {
        id: "user/shell".into(),
        source: Some(HookSource::Hook),
        priority: None,
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHookHandlerActionDecl::ShellCommand {
            command: "echo one".into(),
            args: Vec::new(),
        }),
    })
    .expect("create ok");

    reg.upsert_user_handler(UserHookHandlerUpsertDecl {
        id: "user/shell".into(),
        source: None,
        priority: None,
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHookHandlerActionDecl::ShellCommand {
            command: "echo two".into(),
            args: Vec::new(),
        }),
    })
    .expect("source 를 다시 안 적어도 hook 이 이어져야 한다");

    let h = reg
        .get(&HookHandlerId::new("user/shell"))
        .expect("수정한 핸들러가 조회돼야 한다");
    assert_eq!(h.source, HookSource::Hook);
}

#[test]
fn upsert_user_handler_rejects_missing_owner_prefix() {
    let reg = HookHandlerRegistry::new();
    let err = reg
        .upsert_user_handler(UserHookHandlerUpsertDecl {
            id: "no-slash".into(),
            source: Some(HookSource::Any),
            priority: None,
            display_name_i18n_key: None,
            disabled: None,
            action: None,
        })
        .expect_err("missing prefix must reject");
    assert!(matches!(err, HookHandlerDeclError::InvalidShortName(_)));
}

#[test]
fn remove_and_clear_user_override() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    reg.set_user_handler_disabled(&HookHandlerId::new(HOST_NOTIFY_ID), true);
    assert!(
        reg.get(&HookHandlerId::new(HOST_NOTIFY_ID))
            .unwrap()
            .disabled
    );
    reg.clear_user_handler_override(&HookHandlerId::new(HOST_NOTIFY_ID));
    assert!(
        !reg.get(&HookHandlerId::new(HOST_NOTIFY_ID))
            .unwrap()
            .disabled
    );
}

#[test]
fn patched_defaults_lists_only_host_rows_with_a_user_patch() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let id = HookHandlerId::new(HOST_NOTIFY_ID);
    assert!(reg.patched_defaults().is_empty());
    reg.set_user_handler_disabled(&id, true);
    reg.upsert_user_handler(UserHookHandlerUpsertDecl {
        id: "user/mine".into(),
        source: Some(HookSource::Hook),
        priority: None,
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHookHandlerActionDecl::ShellCommand {
            command: "true".into(),
            args: Vec::new(),
        }),
    })
    .unwrap();
    let defaults = reg.patched_defaults();
    assert_eq!(defaults.keys().collect::<Vec<_>>(), vec![&id]);
    let default = &defaults[&id];
    assert!(matches!(default.owner, HookHandlerOwner::Host));
    assert!(!default.disabled);
    // 병합 결과는 사용자 patch 를 따르고 owner 도 User 로 바뀐다 — 그래서 기본값을 따로 읽는다.
    let merged = reg.get(&id).unwrap();
    assert!(merged.disabled);
    assert!(matches!(merged.owner, HookHandlerOwner::User));
    reg.remove_user_handler(&id);
    assert!(reg.patched_defaults().is_empty());
}

#[test]
fn reload_user_config_replaces_user_keeps_host() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        &format!(
            r#"
            [[handler]]
            id = "{HOST_NOTIFY_ID}"
            priority = 5
            "#
        ),
    );
    reg.install_user_config(&p);
    assert_eq!(
        reg.get(&HookHandlerId::new(HOST_NOTIFY_ID))
            .unwrap()
            .priority,
        5
    );

    std::fs::write(
        &p,
        r#"
        [[handler]]
        id = "user/fresh"
        source = "any"
        priority = 20
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]
        "#,
    )
    .unwrap();
    reg.reload_user_config(&p);

    assert_eq!(
        reg.get(&HookHandlerId::new(HOST_NOTIFY_ID))
            .unwrap()
            .priority,
        100
    );
    assert!(reg.contains(&HookHandlerId::new("user/fresh")));
}

#[test]
fn reload_parse_error_keeps_previous_state() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        r#"
        [[handler]]
        id = "user/fresh"
        source = "any"
        priority = 20
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]
        "#,
    );
    reg.install_user_config(&p);
    assert!(reg.contains(&HookHandlerId::new("user/fresh")));

    std::fs::write(&p, "[[handler\n id = broken").unwrap();
    reg.reload_user_config(&p);
    assert!(reg.contains(&HookHandlerId::new("user/fresh")));
}

#[test]
fn handlers_for_source_gates_by_source() {
    let reg = HookHandlerRegistry::new();
    reg.install_host_defaults(
        r#"
        [[handler]]
        id = "hook-only"
        source = "hook"
        priority = 100
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]

        [[handler]]
        id = "webhook-only"
        source = "webhook"
        priority = 100
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]

        [[handler]]
        id = "both"
        source = "any"
        priority = 100
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]
        "#,
    );
    let hook_ids: Vec<String> = reg
        .handlers_for_source(TriggerSource::Hook)
        .iter()
        .map(|h| h.id.as_str().to_string())
        .collect();
    assert!(hook_ids.contains(&"host/hook-only".to_string()));
    assert!(hook_ids.contains(&"host/both".to_string()));
    assert!(!hook_ids.contains(&"host/webhook-only".to_string()));

    let wh_ids: Vec<String> = reg
        .handlers_for_source(TriggerSource::Webhook)
        .iter()
        .map(|h| h.id.as_str().to_string())
        .collect();
    assert!(wh_ids.contains(&"host/webhook-only".to_string()));
    assert!(wh_ids.contains(&"host/both".to_string()));
    assert!(!wh_ids.contains(&"host/hook-only".to_string()));
}

#[test]
fn shell_handler_bindable_to_hook_not_webhook() {
    let reg = HookHandlerRegistry::new();
    reg.install_host_defaults(
        r#"
        [[handler]]
        id = "sh"
        source = "hook"
        priority = 100
        [handler.action]
        kind = "shell_command"
        command = "echo"
        args = ["hi"]
        "#,
    );
    let h = reg.get(&HookHandlerId::new("host/sh")).unwrap();
    assert!(matches!(h.action, HookHandlerAction::ShellCommand { .. }));
    assert!(
        reg.handlers_for_source(TriggerSource::Hook)
            .iter()
            .any(|h| h.id.as_str() == "host/sh")
    );
    assert!(reg.handlers_for_source(TriggerSource::Webhook).is_empty());
}

#[test]
fn user_shell_with_non_hook_source_dropped_in_finalize() {
    let reg = HookHandlerRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        r#"
        [[handler]]
        id = "user/bad-shell"
        source = "any"
        priority = 100
        [handler.action]
        kind = "shell_command"
        command = "echo"
        args = ["hi"]
        "#,
    );
    reg.install_user_config(&p);
    assert!(reg.get(&HookHandlerId::new("user/bad-shell")).is_none());
}

#[test]
fn upsert_full_handler_shell_must_be_hook_source() {
    let reg = HookHandlerRegistry::new();
    let err = reg
        .upsert_full_handler(HookHandler {
            id: HookHandlerId::new("user/x"),
            source: HookSource::Webhook,
            priority: 100,
            owner: HookHandlerOwner::User,
            action: HookHandlerAction::ShellCommand {
                command: "echo".into(),
                args: vec![],
            },
            display_name_i18n_key: None,
            disabled: false,
        })
        .expect_err("shell+webhook must reject");
    assert!(matches!(err, RegistryError::ShellMustBeHookSource { .. }));
}

#[test]
fn upsert_user_handler_shell_must_be_hook_source() {
    let reg = HookHandlerRegistry::new();
    let err = reg
        .upsert_user_handler(UserHookHandlerUpsertDecl {
            id: "user/sh".into(),
            source: Some(HookSource::Webhook),
            priority: None,
            display_name_i18n_key: None,
            disabled: None,
            action: Some(UserHookHandlerActionDecl::ShellCommand {
                command: "echo".into(),
                args: vec![],
            }),
        })
        .expect_err("shell+webhook must reject");
    assert!(matches!(
        err,
        HookHandlerDeclError::ShellMustBeHookSource { .. }
    ));
}

#[test]
fn validate_binding_rejects_source_mismatch_and_shell_webhook() {
    let reg = HookHandlerRegistry::new();
    reg.install_host_defaults(
        r#"
        [[handler]]
        id = "sh"
        source = "hook"
        priority = 100
        [handler.action]
        kind = "shell_command"
        command = "echo"
        "#,
    );
    let sh = reg.get(&HookHandlerId::new("host/sh")).unwrap();
    assert!(validate_binding(&sh, TriggerSource::Webhook).is_err());
    assert!(validate_binding(&sh, TriggerSource::Hook).is_ok());
}

#[test]
fn export_emits_only_user_origin() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        &format!(
            r#"
            [[handler]]
            id = "{HOST_NOTIFY_ID}"
            disabled = true

            [[handler]]
            id = "user/my-hook"
            source = "any"
            priority = 20
            [handler.action]
            kind = "ipc_sequence"
            calls = [{{ method = "notification.create", params = {{}} }}]
            "#
        ),
    );
    reg.install_user_config(&p);
    let exported = reg.export_user_config();
    assert!(exported.contains(HOST_NOTIFY_ID));
    assert!(exported.contains("disabled = true"));
    assert!(exported.contains("user/my-hook"));
    let sections: Vec<&str> = exported.split("[[handler]]").collect();
    let host_section = sections
        .iter()
        .find(|s| s.contains(HOST_NOTIFY_ID))
        .expect("host section present");
    assert!(
        !host_section.contains("ipc_sequence"),
        "user export must not leak host action: {host_section}"
    );
}

#[test]
fn export_round_trip_preserves_user_handler() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    let dir = tempfile::tempdir().unwrap();
    let p = write_user_toml(
        &dir,
        r#"
        [[handler]]
        id = "user/my-hook"
        source = "webhook"
        priority = 25
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = { body = "hi" } }]
        "#,
    );
    reg.install_user_config(&p);
    let exported = reg.export_user_config();

    let reg2 = HookHandlerRegistry::new();
    load_host(&reg2);
    let p2 = dir.path().join_local("re-emit.toml");
    std::fs::write(&p2, &exported).unwrap();
    reg2.install_user_config(&p2);

    let h = reg2
        .get(&HookHandlerId::new("user/my-hook"))
        .expect("round-trip handler");
    assert_eq!(h.priority, 25);
    assert_eq!(h.source, HookSource::Webhook);
    assert!(matches!(h.action, HookHandlerAction::IpcSequence { .. }));
}

/// 메서드만 있는 호출(params null)도 저장된다. TOML 에 null 이 없어 action 전체가 빠지던 경로다.
#[test]
fn export_keeps_a_sequence_whose_calls_have_no_params() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    reg.upsert_user_handler(UserHookHandlerUpsertDecl {
        id: "user/plain".into(),
        source: Some(HookSource::Webhook),
        priority: None,
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHookHandlerActionDecl::IpcSequence {
            calls: vec![
                IpcCall {
                    method: "system.info".into(),
                    params: serde_json::Value::Null,
                },
                IpcCall {
                    method: "notification.send".into(),
                    params: serde_json::json!({ "title": "x" }),
                },
            ],
        }),
    })
    .unwrap();
    let exported = reg.export_user_config();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join_local("re-emit.toml");
    std::fs::write(&p, &exported).unwrap();
    let reg2 = HookHandlerRegistry::new();
    load_host(&reg2);
    reg2.install_user_config(&p);
    let h = reg2
        .get(&HookHandlerId::new("user/plain"))
        .expect("round-trip handler");
    let HookHandlerAction::IpcSequence { calls } = h.action else {
        panic!("expected a sequence, got {exported}")
    };
    assert_eq!(calls.len(), 2);
    assert!(calls[0].params.is_null());
    assert_eq!(calls[1].params, serde_json::json!({ "title": "x" }));
}

#[test]
fn save_user_config_atomic_write_creates_parent() {
    let reg = HookHandlerRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let src = write_user_toml(
        &dir,
        r#"
        [[handler]]
        id = "user/my-hook"
        source = "any"
        priority = 25
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {} }]
        "#,
    );
    reg.install_user_config(&src);
    let dst = dir.path().join_local("subdir").join_local("dst.toml");
    reg.save_user_config(&dst).unwrap();
    assert!(dst.exists());
    let written = std::fs::read_to_string(&dst).unwrap();
    assert!(written.contains("user/my-hook"));
    assert!(written.contains("ipc_sequence"));
}

#[test]
fn export_empty_when_no_user_contributions() {
    let reg = HookHandlerRegistry::new();
    load_host(&reg);
    assert_eq!(reg.export_user_config(), "");
}

// 전역 등록부를 사용하므로 다른 검사와 겹치지 않는 plugin ID만 조작한다.

#[test]
fn host_port_decodes_and_installs_plugin_hook_handlers() {
    use tasty_plugin_protocol::host_port::HookHandlerRegistryPort;
    let port = HostHookHandlerPort;
    let pid = "com.test.s11-port-ok";
    let handlers = vec![
        serde_json::json!({
            "id": "notify",
            "source": "webhook",
            "priority": 100,
            "action": {
                "kind": "ipc_sequence",
                "calls": [{ "method": "notification.create", "params": { "body": "hi" } }]
            }
        }),
        serde_json::json!({
            "id": "Bad_Name",
            "source": "hook",
            "priority": 10,
            "action": { "kind": "ipc_sequence", "calls": [] }
        }),
    ];
    port.install_plugin_hook_handlers(pid, &handlers);

    let good = HookHandlerId::new(format!("{pid}/notify"));
    let bad = HookHandlerId::new(format!("{pid}/Bad_Name"));
    assert!(global().contains(&good), "valid handler must be installed");
    assert!(
        !global().contains(&bad),
        "invalid short-name must be dropped, not installed"
    );

    port.uninstall_plugin(pid);
    assert!(!global().contains(&good));
}

#[test]
fn host_port_shell_command_json_is_rejected_by_type() {
    use tasty_plugin_protocol::host_port::HookHandlerRegistryPort;
    let port = HostHookHandlerPort;
    let pid = "com.test.s11-port-shell";
    let handlers = vec![serde_json::json!({
        "id": "sh",
        "source": "hook",
        "priority": 1,
        "action": { "kind": "shell_command", "command": "echo", "args": ["hi"] }
    })];
    port.install_plugin_hook_handlers(pid, &handlers);
    assert!(
        !global().contains(&HookHandlerId::new(format!("{pid}/sh"))),
        "plugin shell_command must not install (type-level exclusion)"
    );
}

#[test]
fn a_poisoned_registry_still_installs_and_lists() {
    let reg = std::sync::Arc::new(HookHandlerRegistry::new());

    let held = std::sync::Arc::clone(&reg);
    let joined = std::thread::spawn(move || {
        let _guard = held.inner.write().expect("fresh rwlock");
        panic!("a thread dies while holding the registry");
    })
    .join();
    assert!(joined.is_err(), "그 스레드는 패닉했어야 한다");
    assert!(reg.inner.read().is_err(), "poison 됐어야 한다");

    load_host(&reg);
    assert!(
        !reg.all_handlers().is_empty(),
        "poison 이후에도 host default 설치가 반영돼야 한다"
    );
}

fn ipc_user_handler(id: &str, params: serde_json::Value) -> UserHookHandlerUpsertDecl {
    UserHookHandlerUpsertDecl {
        id: id.into(),
        source: Some(HookSource::Webhook),
        priority: Some(5),
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHookHandlerActionDecl::IpcSequence {
            calls: vec![IpcCall {
                method: "notification.create".into(),
                params,
            }],
        }),
    }
}

fn first_call_params(reg: &HookHandlerRegistry, id: &str) -> serde_json::Value {
    let h = reg
        .get(&HookHandlerId::new(id))
        .expect("저장한 핸들러가 다시 읽혀야 한다");
    match h.action {
        HookHandlerAction::IpcSequence { calls } => calls[0].params.clone(),
        other => panic!("expected ipc_sequence, got {other:?}"),
    }
}

/// TOML에는 null이 없다. params 안쪽의 null은 JSON 문자열로 저장했다가 그대로 되살린다.
#[test]
fn inner_null_params_survive_a_save_and_reload() {
    let params =
        serde_json::json!({ "a": null, "list": [1, null], "nested": { "b": null, "c": "x" } });
    let reg = HookHandlerRegistry::new();
    reg.upsert_user_handler(ipc_user_handler("user/nulls", params.clone()))
        .expect("upsert ok");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("hook-handlers.toml");
    reg.save_user_config(&path).expect("save ok");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("params_json"),
        "null을 품은 params가 JSON 문자열이 아니다:\n{text}"
    );

    let reread = HookHandlerRegistry::new();
    reread.install_user_config(&path);
    assert_eq!(first_call_params(&reread, "user/nulls"), params);
}

/// 설정 창 편집처럼 다른 필드만 바꿔 다시 저장해도 안쪽 null이 남는다.
#[test]
fn inner_null_params_survive_a_resave_after_an_unrelated_edit() {
    let params = serde_json::json!({ "a": null });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("hook-handlers.toml");
    let reg = HookHandlerRegistry::new();
    reg.upsert_user_handler(ipc_user_handler("user/nulls", params.clone()))
        .expect("upsert ok");
    reg.save_user_config(&path).expect("save ok");

    let edited = HookHandlerRegistry::new();
    edited.install_user_config(&path);
    edited.set_user_handler_disabled(&HookHandlerId::new("user/nulls"), true);
    edited.save_user_config(&path).expect("resave ok");

    let reread = HookHandlerRegistry::new();
    reread.install_user_config(&path);
    assert_eq!(first_call_params(&reread, "user/nulls"), params);
}

/// params 자체가 null인 호출은 키를 빼고 저장한다. 다시 읽으면 null이다.
#[test]
fn null_params_are_left_out_and_read_back_as_null() {
    let reg = HookHandlerRegistry::new();
    reg.upsert_user_handler(ipc_user_handler("user/bare", serde_json::Value::Null))
        .expect("upsert ok");
    let text = reg.export_user_config();
    assert!(
        !text.contains("params"),
        "null params가 키로 남았다:\n{text}"
    );
    let dir = tempfile::tempdir().unwrap();
    let path = write_user_toml(&dir, &text);
    let reread = HookHandlerRegistry::new();
    reread.install_user_config(&path);
    assert_eq!(
        first_call_params(&reread, "user/bare"),
        serde_json::Value::Null
    );
}

/// null이 없는 params는 이전 형식 그대로 TOML 표로 쓰고 읽는다.
#[test]
fn params_without_null_keep_the_toml_table_form() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_user_toml(
        &dir,
        r#"
        [[handler]]
        id = "user/plain"
        source = "webhook"
        priority = 5
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = { body = "hi", n = 1 } }]
        "#,
    );
    let reg = HookHandlerRegistry::new();
    reg.install_user_config(&path);
    assert_eq!(
        first_call_params(&reg, "user/plain"),
        serde_json::json!({ "body": "hi", "n": 1 })
    );
    let text = reg.export_user_config();
    assert!(
        !text.contains("params_json"),
        "null 없는 params가 JSON 문자열로 바뀌었다:\n{text}"
    );
}

/// params와 params_json을 함께 쓴 파일은 파싱 실패로 보고 이전 사용자 설정을 유지한다.
#[test]
fn a_call_with_both_params_forms_aborts_the_reload() {
    let dir = tempfile::tempdir().unwrap();
    let reg = HookHandlerRegistry::new();
    reg.upsert_user_handler(ipc_user_handler(
        "user/kept",
        serde_json::json!({ "body": "hi" }),
    ))
    .expect("upsert ok");
    let path = write_user_toml(
        &dir,
        r#"
        [[handler]]
        id = "user/both"
        source = "webhook"
        priority = 5
        [handler.action]
        kind = "ipc_sequence"
        calls = [{ method = "notification.create", params = {}, params_json = '{"a":null}' }]
        "#,
    );
    reg.reload_user_config(&path);
    assert!(reg.get(&HookHandlerId::new("user/both")).is_none());
    assert!(reg.get(&HookHandlerId::new("user/kept")).is_some());
}

/// 사용자 파일의 타입 오류와 params_json 오류에도 toml이 줄·열 위치를 붙인다.
#[test]
fn user_file_errors_keep_the_toml_line_and_column() {
    let bad_source = "[[handler]]\nid = \"user/x\"\nsource = \"bogus\"\npriority = 5\n";
    let err = parse_user_handler_section(bad_source)
        .expect_err("잘못된 source는 거부해야 한다")
        .to_string();
    assert!(err.contains("line 3, column 10"), "위치가 빠졌다:\n{err}");

    let bad_json = "[[handler]]\nid = \"user/x\"\n[handler.action]\nkind = \"ipc_sequence\"\n\
                    calls = [{ method = \"m\", params_json = \"{oops\" }]\n";
    let err = parse_user_handler_section(bad_json)
        .expect_err("JSON이 아닌 params_json은 거부해야 한다")
        .to_string();
    // 호출은 인라인 배열 안에 있어 오류 위치는 그 호출을 담은 action 표가 된다.
    assert!(err.contains("line 3, column 1"), "위치가 빠졌다:\n{err}");
    assert!(err.contains("params_json is not JSON"), "{err}");
}

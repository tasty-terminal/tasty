//! `workflow-submit`·`workflow-delete`·`workflow-list --request-key` 의 요청 변환.

use clap::Parser;
use tasty_utils::local_path::LocalPathExt as _;

use crate::Cli;
use crate::request::command_to_request;

fn req(args: &[&str]) -> tasty_ipc::protocol::JsonRpcRequest {
    let cli = Cli::try_parse_from(args).unwrap();
    command_to_request(&cli.command.unwrap())
}

#[test]
fn workflow_submit_reads_the_file_names_no_workspace_and_sends_a_request_key() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("run.json");
    std::fs::write(
        &path,
        r#"{"contract_version":2,"jobs":[{"id":"a","graph":{"tasks":[
            {"id":"r","task":{"command":{"kind":"run","command":["true"]}}},
            {"id":"c","task":"info"}]}}]}"#,
    )
    .unwrap();
    let file = path.to_str().unwrap();
    let r = req(&["tasty", "agent", "workflow-submit", file]);
    assert_eq!(r.method, "agent.workflow_submit");
    assert!(r.params.get("workspace_id").is_none());
    let tasks = &r.params["workflow"]["jobs"][0]["graph"]["tasks"];
    assert_eq!(
        *tasks,
        serde_json::json!([
            {"id": "r", "task": {"command": {"kind": "run", "command": ["true"]}}},
            {"id": "c", "task": "info"}])
    );
    assert!(
        Cli::try_parse_from([
            "tasty",
            "agent",
            "workflow-submit",
            "--workspace",
            "3",
            file
        ])
        .is_err(),
        "a submission names no workspace"
    );
    let check = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        file,
        "--dry-run",
        "--request-key",
        "same",
    ]);
    assert_eq!(check.method, "agent.workflow_validate");
    assert_eq!(check.params, r.params);
    assert!(check.idempotency_key.is_none());
    let generated = r.idempotency_key.expect("a key is always sent");
    assert!(!generated.is_empty());

    let r = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        file,
        "--request-key",
        "batch-1209a",
    ]);
    assert_eq!(r.idempotency_key.as_deref(), Some("batch-1209a"));
}

#[test]
fn workflow_delete_and_list_by_request_key_map_to_ipc() {
    let r = req(&[
        "tasty",
        "agent",
        "workflow-delete",
        "w-1-000001",
        "--dry-run",
    ]);
    assert_eq!(r.method, "agent.workflow_delete");
    assert_eq!(r.params["run_id"], "w-1-000001");
    assert_eq!(r.params["dry_run"], true);
    assert!(r.idempotency_key.is_none());

    let r = req(&["tasty", "agent", "workflow-list", "--request-key", "k"]);
    assert_eq!(r.method, "agent.workflow_list");
    assert_eq!(r.params["request_key"], "k");
}

/// `--input` 은 문자열로, `--input-json` 은 JSON 값으로 요청의 `inputs` 에 실린다. 숫자처럼 보이는
/// `--input` 값도 문자열로 남는다(커밋 id 가 숫자로 바뀌지 않는다).
#[test]
fn workflow_submit_sends_inputs_as_strings_and_json_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("run.json");
    std::fs::write(
        &path,
        r#"{"contract_version":2,"jobs":[{"id":"a","graph":{"tasks":[
            {"id":"r","task":{"command":{"kind":"run","command":["true"]}}}]}}]}"#,
    )
    .unwrap();
    let file = path.to_str().unwrap();
    let r = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        file,
        "--input",
        "sha=1234567",
        "--input",
        "note=a=b",
        "--input-json",
        "jobs=4",
    ]);
    assert_eq!(
        r.params["inputs"],
        serde_json::json!({"sha": "1234567", "note": "a=b", "jobs": 4})
    );
    let plain = req(&["tasty", "agent", "workflow-submit", file]);
    assert!(plain.params.get("inputs").is_none());
    assert!(
        Cli::try_parse_from([
            "tasty",
            "agent",
            "workflow-submit",
            file,
            "--input",
            "novalue"
        ])
        .is_err()
    );
}

/// `--input-file` 은 파일의 글을 그대로 문자열 입력으로 싣는다. JSON 처럼 보이는 글도 문자열로 남는다.
#[test]
fn workflow_submit_sends_the_text_of_a_file_as_a_string_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("run.json");
    std::fs::write(
        &path,
        r#"{"contract_version":2,"jobs":[{"id":"a","graph":{"tasks":[
            {"id":"r","task":{"command":{"kind":"run","command":["true"]}}}]}}]}"#,
    )
    .unwrap();
    let brief = dir.path().join_local("brief.md");
    std::fs::write(&brief, "# 할 일\n{\"a\": 1}\n").unwrap();
    let r = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        path.to_str().unwrap(),
        "--input",
        "sha=abc",
        "--input-file",
        &format!("brief={}", brief.display()),
    ]);
    assert_eq!(
        r.params["inputs"],
        serde_json::json!({"sha": "abc", "brief": "# 할 일\n{\"a\": 1}\n"})
    );
}

/// `--best-effort` 는 정의가 아니라 요청에 실린다.
#[test]
fn best_effort_goes_beside_the_definition() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("run.json");
    std::fs::write(&path, r#"{"contract_version":2,"jobs":[]}"#).unwrap();
    let file = path.to_str().unwrap();
    let plain = req(&["tasty", "agent", "workflow-submit", file]);
    assert!(plain.params.get("durability").is_none());
    let r = req(&["tasty", "agent", "workflow-submit", file, "--best-effort"]);
    assert_eq!(r.params["durability"], "best_effort");
    assert_eq!(r.params["workflow"], plain.params["workflow"]);
}

#[test]
fn answerers_are_bound_on_submission_only() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("run.json");
    std::fs::write(&path, "{}").unwrap();
    let args = [
        "tasty",
        "agent",
        "workflow-submit",
        path.to_str().unwrap(),
        "--answerer",
        "qa=claude:2",
        "--answerer",
        "editor=codex:9",
        "--answer-handoff-ms",
        "1900",
    ];
    let params = req(&args).params;
    assert_eq!(
        params["answerers"],
        serde_json::json!({"qa":{"provider":"claude","surface_id":2},"editor":{"provider":"codex","surface_id":9}})
    );
    assert_eq!(params["answer_handoff_ms"], 1900);
    assert!(Cli::try_parse_from([&args[..], &["--dry-run"]].concat()).is_err());
    for bad in ["bad", "role=codex:x", "qa=:23"] {
        assert!(Cli::try_parse_from([&args[..5], &[bad]].concat()).is_err());
    }
}

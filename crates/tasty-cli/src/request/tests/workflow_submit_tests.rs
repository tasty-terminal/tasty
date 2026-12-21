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
fn workflow_submit_reads_the_file_fills_job_workspaces_and_sends_a_request_key() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("run.json");
    std::fs::write(
        &path,
        r#"{"contract_version":2,"jobs":[{"id":"a","graph":{"tasks":[
            {"id":"r","command":{"kind":"run","command":["true"]}},
            {"id":"c","command":{"kind":"custom","ipc_method":"system.info"}}]}}]}"#,
    )
    .unwrap();
    let file = path.to_str().unwrap();
    let r = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        "--workspace",
        "3",
        file,
    ]);
    assert_eq!(r.method, "agent.workflow_submit");
    assert_eq!(r.params["workspace_id"], 3);
    let tasks = &r.params["workflow"]["jobs"][0]["graph"]["tasks"];
    assert_eq!(tasks[0]["command"]["workspace_id"], 3);
    assert!(tasks[1]["command"].get("workspace_id").is_none());
    let check = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        "--workspace",
        "3",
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
        "--workspace",
        "3",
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
        "--workspace",
        "2",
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
            {"id":"r","command":{"kind":"run","command":["true"]}}]}}]}"#,
    )
    .unwrap();
    let file = path.to_str().unwrap();
    let r = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        "--workspace",
        "3",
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
    let plain = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        "--workspace",
        "3",
        file,
    ]);
    assert!(plain.params.get("inputs").is_none());
    assert!(
        Cli::try_parse_from([
            "tasty",
            "agent",
            "workflow-submit",
            "--workspace",
            "3",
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
            {"id":"r","command":{"kind":"run","command":["true"]}}]}}]}"#,
    )
    .unwrap();
    let brief = dir.path().join_local("brief.md");
    std::fs::write(&brief, "# 할 일\n{\"a\": 1}\n").unwrap();
    let r = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        "--workspace",
        "3",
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

/// 선언한 task 의 명령에도 workspace 가 채워지고, `--task` 는 요청의 `task` 로 간다.
#[test]
fn workflow_submit_fills_declared_tasks_and_names_the_task_to_run_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("run.json");
    std::fs::write(
        &path,
        r#"{"contract_version":2,
            "tasks":{"check":{"command":{"kind":"run","command":["true"]}}},
            "jobs":[{"id":"a","graph":{"tasks":[{"id":"c","use":"check"}]}}]}"#,
    )
    .unwrap();
    let file = path.to_str().unwrap();
    let r = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        "--workspace",
        "3",
        file,
        "--task",
        "check",
    ]);
    assert_eq!(
        r.params["workflow"]["tasks"]["check"]["command"]["workspace_id"],
        3
    );
    assert_eq!(r.params["task"], "check");
    let all = req(&[
        "tasty",
        "agent",
        "workflow-submit",
        "--workspace",
        "3",
        file,
    ]);
    assert!(all.params.get("task").is_none());
}

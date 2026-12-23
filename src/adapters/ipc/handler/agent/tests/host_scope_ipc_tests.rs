//! 제출과 조회는 workspace 를 받지 않는다. 모든 실행은 호스트의 workflow workspace 에서 돈다.

use serde_json::{Value, json};
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use super::host::{Host, plain, two_jobs};

/// `workspace_id` 가 적혀 있으면 무시하지 않고 거절한다.
#[test]
fn a_submission_naming_a_workspace_is_refused_and_stores_nothing() {
    let mut host = Host::new();
    for (method, params) in [
        (
            "agent.task_create",
            json!({"workspace_id": 1, "task": plain()}),
        ),
        (
            "agent.workflow_submit",
            json!({"workspace_id": 1, "workflow": two_jobs()}),
        ),
    ] {
        let error = host.call(method, params).error.expect(method);
        let expected = "'workspace_id' is not accepted";
        assert!(error.message.contains(expected), "{method}: {error:?}");
    }
    assert_eq!(host.ok("agent.workflow_list", json!({}))["total"], 0);

    let task_run = host.task_run(plain());
    let got = host.ok("agent.task_get", json!({ "id": task_run }));
    assert_eq!(got["task"]["workspace_id"], json!(super::host::WS));
    assert_eq!(host.ok("agent.workflow_list", json!({}))["total"], 1);
}

/// 명령 안에 적은 workspace 도 거절한다. 거절한 자리의 경로를 알린다.
#[test]
fn a_command_naming_a_workspace_is_refused_with_its_place() {
    let mut host = Host::new();
    let mut workflow = two_jobs();
    let at = "/jobs/1/graph/tasks/0/task/command";
    workflow.pointer_mut(at).expect("a command")["workspace_id"] = json!(1);
    let refused = host.call("agent.workflow_submit", json!({ "workflow": workflow }));
    let error = refused.error.expect("refused");
    assert!(
        error.message.contains("a command names no workspace"),
        "{error:?}"
    );
    let location = json!(format!("{at}/workspace_id"));
    assert_eq!(error.data.expect("data")["location"], location);
}

#[test]
fn the_host_runner_counts_the_requested_runs() {
    let mut host = Host::new();
    host.task_run(plain());
    let status = host.ok("agent.task_run", json!({}));
    assert_eq!(status["state"], "stopped");
    assert_eq!(status["ready_count"], 1);
}

/// 기록이 남아 있는데 읽지 못한 것은 없는 task 가 아니다. 읽기 오류로 답한다.
#[test]
fn a_task_record_that_cannot_be_read_is_not_reported_as_missing() {
    let mut host = Host::new();
    let task_run = host.task_run(plain());
    let broken = MemoryValue::Json(json!({"not": "a task"}));
    let key = format!("tasty.task_run.{task_run}");
    host.memory
        .lock()
        .unwrap()
        .put(
            HOST_OWNER,
            &Scope::Global,
            &key,
            &broken,
            &PutOpts::default(),
        )
        .expect("put");
    let params = |id: &str| -> Value { json!({"id": id, "wait_id": "1.1"}) };
    for (method, absent) in [
        ("agent.task_get", -32004),
        ("agent.task_input_state", -32602),
    ] {
        let mut code = |id: &str| host.refused(method, params(id)).0;
        assert_eq!(code(&task_run), -32603, "{method}");
        assert_eq!(code("tr-none"), absent, "{method}");
    }
}

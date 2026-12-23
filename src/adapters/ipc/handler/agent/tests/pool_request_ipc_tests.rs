//! 없어진 표기(`metadata.lease`·`metadata.semaphore`·`metadata.holder`)와 잘못 적은 대기 정책의 거절이 IPC 로
//! 오가는지 확인한다. 프로세스의 종료를 확인하는 중인 task 실행이 든 workflow 는 지우지 않는다.

use serde_json::{Value, json};
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use super::host::{Host, plain};

fn with_metadata(metadata: Value) -> Value {
    let mut task = plain();
    task["metadata"] = metadata;
    json!({ "task": task })
}

#[test]
fn a_task_that_uses_a_removed_gate_is_rejected_with_the_reason() {
    let mut host = Host::new();
    for key in ["lease", "semaphore", "holder"] {
        let asked = with_metadata(json!({key: {"name": "db", "resource": "db"}}));
        let refused = host.call("agent.task_create", asked);
        let error = refused.error.expect("없어진 표기를 받았다");
        assert_eq!(error.code, -32602, "{error:?}");
        for part in [
            &format!("metadata.{key} is no longer supported"),
            "pool_element",
            "metadata.resources.limits",
        ] {
            assert!(error.message.contains(part), "{part}: {}", error.message);
        }
    }
}

#[test]
fn a_malformed_wait_policy_is_rejected_as_invalid_params() {
    let mut host = Host::new();
    for policy in [
        json!("later"),
        json!({"wait_ms": "soon"}),
        json!({"wait_ms": 1, "extra": 2}),
    ] {
        let asked = with_metadata(json!({ "on_unavailable": policy }));
        let refused = host.call("agent.task_create", asked);
        let error = refused.error.expect("잘못 적은 정책을 받았다");
        assert_eq!(error.code, -32602, "{error:?}");
        assert!(error.message.contains("on_unavailable"), "{error:?}");
    }
    for policy in [json!("wait"), json!("fail"), json!({"wait_ms": 1000})] {
        let asked = with_metadata(json!({ "on_unavailable": policy }));
        host.ok("agent.task_create", asked);
    }
}

#[test]
fn a_run_whose_processes_are_not_confirmed_ended_is_kept() {
    let mut host = Host::new();
    let created = host.ok("agent.task_create", json!({ "task": plain() }));
    let run = json!({ "run_id": created["run_id"] });
    let task_run = host.requested(created["run_id"].as_str().unwrap(), "task");
    let handle = format!("tasty.agent.handle.{task_run}");
    let left =
        MemoryValue::Json(json!({"kind": "shell_process", "data": {"pid": 1}, "workspace_id": 1}));
    let put = |host: &Host| {
        let mut memory = host.memory.lock().unwrap();
        let opts = PutOpts::default();
        memory
            .put(HOST_OWNER, &Scope::Global, &handle, &left, &opts)
            .unwrap();
    };
    host.ok("agent.task_cancel", json!({ "id": task_run }));
    put(&host);
    host.finished(created["run_id"].as_str().unwrap());

    let refused = host.call("agent.workflow_delete", run.clone());
    let error = refused.error.expect("종료 확인 중인 실행을 지웠다");
    assert_eq!(error.code, -32602, "{error:?}");
    assert!(error.message.contains("cleaned up"), "{error:?}");

    let mut memory = host.memory.lock().unwrap();
    memory
        .delete(HOST_OWNER, &Scope::Global, &handle, None)
        .expect("delete");
    drop(memory);
    let deleted = host.ok("agent.workflow_delete", run);
    assert_eq!(deleted["deleted"], json!([created["run_id"]]));
}

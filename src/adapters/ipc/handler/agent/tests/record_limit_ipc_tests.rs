//! 결과 전 레코드 상한을 넘는 task 정의는 제출 때 거절되고 아무 실행도 남지 않는다.

use serde_json::json;
use tasty_agent::task::record_limit::MAX_RECORD_BEFORE_RESULT_BYTES;

use super::host::{Host, plain};

#[test]
fn a_task_definition_over_the_record_limit_is_refused_and_starts_nothing() {
    let mut host = Host::new();
    let mut large = plain();
    large["metadata"] = json!({"pad": "m".repeat(MAX_RECORD_BEFORE_RESULT_BYTES)});
    let workflow = json!({"contract_version": 2, "local": true, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "a", "task": plain()}, {"id": "b", "task": large}]}}]});

    let (code, data) = host.refused("agent.task_create", json!({ "task": large }));
    assert_eq!(code, -32602, "{data}");
    for method in ["agent.workflow_validate", "agent.workflow_submit"] {
        let (code, data) = host.refused(method, json!({ "workflow": workflow }));
        assert_eq!(code, -32602, "{method}: {data}");
        let at = data["location"].as_str().expect("location");
        assert!(
            at.starts_with("/jobs/0/graph/tasks/1/task"),
            "{method}: {at}"
        );
    }
    assert_eq!(host.ok("agent.workflow_list", json!({}))["total"], 0);
    host.ok("agent.task_create", json!({ "task": plain() }));
    assert_eq!(host.ok("agent.workflow_list", json!({}))["total"], 1);
}

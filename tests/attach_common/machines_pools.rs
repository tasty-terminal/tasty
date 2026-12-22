//! 다른 머신에 맡기는 task 가 자원 풀의 요소나 이름 붙인 한도를 쓸 때, 그것을 정의한 머신만 후보가
//! 되는지 실제 호스트 사이에서 본다. 도구는 `machines_recovery` 의 것을 쓴다.

use super::machines_recovery::*;
use super::*;
use common::TastyInstance;
use tasty_utils::local_path::LocalPathExt as _;

/// 요소 하나짜리 풀 `trees` 를 그 머신에 정의한다. 요소의 값은 `dir` 이다.
fn define_trees(node: &TastyInstance, dir: &std::path::Path) {
    let pools = node.tasty_home().join_local("pools");
    std::fs::create_dir_all(&pools).expect("pools");
    let definition = json!({"name": "trees",
        "elements": [{"id": "t1", "value": dir.to_str().expect("utf-8")}]});
    std::fs::write(pools.join_local("trees.json"), definition.to_string()).expect("definition");
}

/// 풀 `trees` 의 요소를 받아 그 값을 `got` 에 적는 task 를 다른 머신에 맡기는 정의.
fn taking(ws: u64, work: &Work) -> Value {
    let dir = work.0.path().to_str().expect("utf-8");
    json!({"contract_version": 2, "jobs": [{"id": "main",
        "graph": {"tasks": [{"id": "build", "placement": "network",
            "command": {"workspace_id": ws, "kind": "run",
                "command": ["sh", "-c", "echo run >> \"$0/runs\"; printf %s \"$1\" > \"$0/got\"", dir]},
            "input_schema": {"type": "object", "fields": {"tree":
                {"type": "pool_element", "pool": "trees", "value": {"type": "string"}}}},
            "bindings": {"tree": {"take": "trees"}},
            "input_mapping": {"args": ["/tree/value"]}}]},
        "result": {"out": {"from_task": "build"}}}]})
}

/// 이름 붙인 한도 `xxx_run` 을 1 쓰는 task 를 다른 머신에 맡기는 정의.
fn limited(ws: u64, work: &Work) -> Value {
    let dir = work.0.path().to_str().expect("utf-8");
    json!({"contract_version": 2, "jobs": [{"id": "main",
        "graph": {"tasks": [{"id": "build", "placement": "network",
            "metadata": {"resources": {"limits": {"xxx_run": 1}}},
            "command": {"workspace_id": ws, "kind": "run",
                "command": ["sh", "-c", "echo run >> \"$0/runs\"", dir]}}]},
        "result": {"out": {"from_task": "build"}}}]})
}

/// 머신 둘을 등록한 맡기는 머신.
fn central_with(first: &TastyInstance, second: &TastyInstance) -> (TastyInstance, u64) {
    let central = TastyInstance::spawn();
    publish(
        central.user_home(),
        ".tasty-debug",
        node_record(first),
        first.port(),
    );
    publish(
        central.user_home(),
        ".tasty",
        node_record(second),
        second.port(),
    );
    enroll(
        &central.tasty_home(),
        &[("node-a", first.port()), ("node-b", second.port())],
    );
    let ws = central.create_workspace("workflow").id;
    (central, ws)
}

fn finished_job(central: &TastyInstance, ws: u64, definition: &Value) -> Value {
    let (workflow, _) = submit_definition(&|m, p| central.call(m, p), ws, definition);
    job_when_finished(&|m, p| central.call(m, p), ws, &workflow)
}

/// 요소를 받는 task 는 그 풀을 정의한 머신으로 간다. 정의하지 않은 머신은 후보가 아니다.
#[test]
fn a_task_that_takes_an_element_runs_on_the_machine_that_defines_the_pool() {
    let (first, second) = (TastyInstance::spawn(), TastyInstance::spawn());
    let tree = tempfile::tempdir().expect("tree");
    define_trees(&second, tree.path());
    let (central, ws) = central_with(&first, &second);
    let work = Work::new();

    let job = finished_job(&central, ws, &taking(ws, &work));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(work.runs(), 1);
    let got = std::fs::read_to_string(work.0.path().join_local("got")).expect("got");
    assert_eq!(got, tree.path().to_str().expect("utf-8"));
    assert_eq!(accepted_runs(&|m, p| first.call(m, p)), 0);
    assert_eq!(accepted_runs(&|m, p| second.call(m, p)), 1);
    // 끝난 뒤 요소는 맡은 머신의 풀로 돌아간다.
    eventually("the element is free again", || {
        let listed = second.call("agent.pool_list", json!({"pool": "trees"}));
        listed["pools"][0]["elements"][0]["state"] == "free"
    });
}

/// 그 풀을 정의한 머신이 하나도 없으면 기다리지 않고 실패한다.
#[test]
fn a_task_fails_when_no_machine_defines_its_pool() {
    let (first, second) = (TastyInstance::spawn(), TastyInstance::spawn());
    let (central, ws) = central_with(&first, &second);
    let work = Work::new();

    let job = finished_job(&central, ws, &taking(ws, &work));
    assert_eq!(job["state"], "failed", "{job}");
    assert_eq!(work.runs(), 0);
    assert_eq!(accepted_runs(&|m, p| first.call(m, p)), 0);
    assert_eq!(accepted_runs(&|m, p| second.call(m, p)), 0);
}

/// 이름 붙인 한도를 쓰는 task 는 그 한도를 정의한 머신으로 간다.
#[test]
fn a_task_that_uses_a_named_limit_runs_on_the_machine_that_defines_it() {
    let (first, second) = (TastyInstance::spawn(), TastyInstance::spawn());
    second.call("agent.budget_set", json!({"limits": {"xxx_run": 1}}));
    let (central, ws) = central_with(&first, &second);
    let work = Work::new();

    let job = finished_job(&central, ws, &limited(ws, &work));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(work.runs(), 1);
    assert_eq!(accepted_runs(&|m, p| first.call(m, p)), 0);
    assert_eq!(accepted_runs(&|m, p| second.call(m, p)), 1);
}

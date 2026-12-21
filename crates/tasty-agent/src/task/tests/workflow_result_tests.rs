//! job 결과 문서 — 실제 null·빠진 값·시작 안 함·너무 큼의 구분, 크기 상한, `from_job` 해석.

use std::sync::atomic::AtomicU64;

use serde_json::{Value, json};
use tasty_memory::{MemoryConfig, MemoryStore};

use super::binding::resolve_inputs_with_jobs;
use super::contract::FailureStage;
use super::workflow::record;
use super::workflow::run::WorkflowSpec;
use super::*;

const WS: u32 = 1;

fn custom() -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": {}})
}

fn submit(store: &mut TaskStore, v: Value) -> String {
    let spec: WorkflowSpec = serde_json::from_value(v).expect("spec");
    let plan = store.plan_workflow(WS, spec, 1).expect("plan");
    store.submit_workflow(&plan).expect("submit");
    store
        .judge_workflow_run(WS, &plan.run_id, 2)
        .expect("judge");
    plan.run_id
}

/// 정의가 적은 task id 의 저장 id. 실행에 속한 task 는 id 앞에 실행 id 가 붙는다.
fn sid(store: &TaskStore, short: &str) -> TaskId {
    let suffix = format!(".{short}");
    store
        .list(WS)
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .find(|id| id == short || id.ends_with(&suffix))
        .unwrap_or_else(|| short.to_string())
}

fn run_to(store: &mut TaskStore, id: &str, output: Option<Value>) {
    let id = sid(store, id);
    store.set_state(WS, &id, TaskState::Running, 3).unwrap();
    let Some(output) = output else {
        store
            .set_state(
                WS,
                &id,
                TaskState::Failed {
                    error: "boom".into(),
                },
                4,
            )
            .unwrap();
        return;
    };
    store
        .set_result(
            WS,
            &id,
            TaskResult {
                exit_code: None,
                output: Some(output),
                error: None,
            },
        )
        .unwrap();
    store.set_state(WS, &id, TaskState::Succeeded, 4).unwrap();
}

fn doc(store: &TaskStore, run: &str, job: &str) -> Value {
    let rec = record::read_job(store.memory(), WS, run, job)
        .unwrap()
        .expect("job record");
    assert!(rec.state.is_terminal(), "{job} is {:?}", rec.state);
    rec.result.expect("result document")
}

const OUT: &str = r#"{"type": "object", "fields": {
    "v": {"type": "int64", "nullable": true},
    "x": {"type": "int64"},
    "o": {"type": "string", "optional": true}}}"#;

fn distinctions() -> Value {
    let out: Value = serde_json::from_str(OUT).unwrap();
    json!({"contract_version": 2, "jobs": [
        {"id": "work", "graph": {"tasks": [
            {"id": "ok", "command": custom(), "output_schema": out},
            {"id": "bad", "command": custom(), "output_schema": out}]},
         "result": {
            "real_null": {"from_task": "ok", "pointer": "/v"},
            "number": {"from_task": "ok", "pointer": "/x"},
            "absent": {"from_task": "ok", "pointer": "/o"},
            "failed": {"from_task": "bad", "pointer": "/x"}}},
        {"id": "after", "needs": ["work"],
         "graph": {"tasks": [{"id": "later", "command": custom(), "output_schema": out}]},
         "result": {"number": {"from_task": "later", "pointer": "/x"}}}
    ]})
}

#[test]
fn a_result_document_tells_real_null_absent_failed_and_not_started_apart() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, distinctions());
    run_to(&mut store, "ok", Some(json!({"v": null, "x": 7})));
    run_to(&mut store, "bad", None);
    store.judge_workflow_run(WS, &run, 10).unwrap();

    let work = doc(&store, &run, "work");
    assert_eq!(work["state"], json!("failed"));
    assert_eq!(
        work["outputs"],
        json!({"real_null": null, "number": 7, "absent": null, "failed": null})
    );
    assert_eq!(
        work["output_missing"],
        json!([
            {"name": "absent", "reason": "absent"},
            {"name": "failed", "reason": "not_succeeded"}
        ])
    );
    let after = doc(&store, &run, "after");
    assert_eq!(after["state"], json!("not_started"));
    assert_eq!(after["outputs"], json!({"number": null}));
    assert_eq!(
        after["output_missing"],
        json!([{"name": "number", "reason": "job_not_started"}])
    );
}

/// 문자열 출력 하나를 내는 task 넷과 그 출력을 모두 싣는 결과.
fn four_outputs() -> Value {
    let tasks: Vec<Value> = ["d", "c", "b", "a"]
        .iter()
        .map(|n| json!({"id": n, "command": custom(), "output_schema": {"type": "string"}}))
        .collect();
    let result: serde_json::Map<String, Value> = ["a", "b", "c", "d"]
        .iter()
        .map(|n| (n.to_string(), json!({"from_task": n})))
        .collect();
    json!({"contract_version": 2, "jobs": [{"id": "big", "graph": {"tasks": tasks}, "result": result}]})
}

#[test]
fn an_oversized_document_drops_the_biggest_outputs_first_and_keeps_the_job_state() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, four_outputs());
    let big = "x".repeat(200 * 1024);
    for n in ["a", "b", "c"] {
        run_to(&mut store, n, Some(json!(big)));
    }
    run_to(&mut store, "d", Some(json!("small")));
    store.judge_workflow_run(WS, &run, 10).unwrap();

    let d = doc(&store, &run, "big");
    assert_eq!(d["state"], json!("succeeded"));
    // 크기가 같으면 이름 순으로 비운다. b 와 c 를 함께 두면 256 KiB 를 넘는다.
    let bytes = big.len() + 2;
    assert_eq!(
        d["output_missing"],
        json!([
            {"name": "a", "reason": "too_large", "bytes": bytes},
            {"name": "b", "reason": "too_large", "bytes": bytes}
        ])
    );
    assert_eq!(d["outputs"]["c"], json!(big));
    assert_eq!(d["outputs"]["d"], json!("small"));
    assert!(serde_json::to_vec(&d).unwrap().len() <= types::MAX_VALUE_BYTES);
}

#[test]
fn a_small_memory_entry_limit_lowers_the_document_limit() {
    let config = MemoryConfig {
        entry_max_bytes: 160 * 1024,
        ..MemoryConfig::default()
    };
    let mut mem = MemoryStore::open_in_memory_with_config(config).unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, four_outputs());
    let mid = "y".repeat(50 * 1024);
    for n in ["a", "b", "c", "d"] {
        run_to(&mut store, n, Some(json!(mid)));
    }
    store.judge_workflow_run(WS, &run, 10).unwrap();
    let d = doc(&store, &run, "big");
    // 넷을 다 실으면 200 KiB 로 256 KiB 안이지만 이 장비의 항목 상한 160 KiB 를 넘는다.
    let dropped = d["output_missing"].as_array().unwrap();
    assert_eq!(dropped.len(), 1, "{d}");
    assert_eq!(dropped[0]["name"], json!("a"));
    assert_eq!(dropped[0]["reason"], json!("too_large"));
}

fn merge_reading_both(issue_output_schema: Value) -> Value {
    json!({"contract_version": 2, "jobs": [
        {"id": "issue_a", "graph": {"tasks": [
            {"id": "a", "command": custom(), "output_schema": issue_output_schema}]},
         "result": {"out": {"from_task": "a"}}},
        {"id": "issue_b", "graph": {"tasks": [
            {"id": "b", "command": custom(), "output_schema": issue_output_schema}]},
         "result": {"out": {"from_task": "b"}}},
        {"id": "merge", "needs": ["issue_a", "issue_b"], "start_when": "all_finished",
         "graph": {"tasks": [{"id": "decide", "command": custom(),
            "input_schema": {"type": "object", "fields": {
                "a": {"type": "json"}, "b": {"type": "json"}}},
            "bindings": {"a": {"from_job": "issue_a"}, "b": {"from_job": "issue_b"}}}]}}
    ]})
}

fn resolve_decide(store: &TaskStore, run: &str) -> binding::InputSnapshot {
    let decide = store.get(WS, &sid(store, "decide")).unwrap().unwrap();
    assert_eq!(decide.state, TaskState::Ready);
    let lookup = |id: &TaskId| store.get(WS, id).ok().flatten();
    let jobs = |job: &str| store.workflow_job_result(WS, run, job);
    resolve_inputs_with_jobs(
        &decide,
        decide.contract.as_ref().unwrap(),
        None,
        20,
        &lookup,
        &jobs,
        &|| None,
    )
}

#[test]
fn all_finished_hands_both_result_documents_to_the_merge_task() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, merge_reading_both(json!({"type": "string"})));
    run_to(&mut store, "a", Some(json!("looks good")));
    run_to(&mut store, "b", None);
    let report = store.judge_workflow_run(WS, &run, 10).unwrap();
    assert_eq!(report.opened, vec!["merge"]);

    let snap = resolve_decide(&store, &run);
    assert!(snap.failure.is_none(), "{:?}", snap.failure);
    let input = snap.value.to_internal();
    assert_eq!(input["a"]["state"], json!("succeeded"));
    assert_eq!(input["a"]["outputs"]["out"], json!("looks good"));
    assert_eq!(input["b"]["state"], json!("failed"));
    assert_eq!(
        input["b"]["output_missing"],
        json!([{"name": "out", "reason": "not_succeeded"}])
    );
}

#[test]
fn reading_several_large_documents_fails_at_the_input_stage() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let spec = merge_reading_both(json!({"type": "string"}));
    let plan = store
        .plan_workflow(WS, serde_json::from_value(spec.clone()).unwrap(), 1)
        .unwrap();
    assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
    let run = submit(&mut store, spec);
    let big = "z".repeat(200 * 1024);
    run_to(&mut store, "a", Some(json!(big)));
    run_to(&mut store, "b", Some(json!(big)));
    store.judge_workflow_run(WS, &run, 10).unwrap();

    let snap = resolve_decide(&store, &run);
    let failure = snap
        .failure
        .expect("the combined input is over the value limit");
    assert_eq!(failure.stage, FailureStage::Input);
    assert_eq!(doc(&store, &run, "issue_a")["outputs"]["out"], json!(big));
}

#[test]
fn an_optional_input_reading_under_a_missing_output_takes_its_default() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let issue = json!({"type": "object", "fields": {"verdict": {"type": "string"}}});
    let mut spec = merge_reading_both(issue.clone());
    spec["jobs"][2]["graph"]["tasks"][0]["input_schema"] = json!({"type": "object", "fields": {
        "a_verdict": {"type": "string", "optional": true},
        "b_verdict": {"type": "string", "default": "none"}}});
    spec["jobs"][2]["graph"]["tasks"][0]["bindings"] = json!({
        "a_verdict": {"from_job": "issue_a", "pointer": "/outputs/out/verdict"},
        "b_verdict": {"from_job": "issue_b", "pointer": "/outputs/out/verdict"}});
    let run = submit(&mut store, spec);
    run_to(&mut store, "a", Some(json!({"verdict": "pass"})));
    run_to(&mut store, "b", None);
    store.judge_workflow_run(WS, &run, 10).unwrap();

    // issue_b 가 실패해 outputs.out 이 null 이다. 그 아래를 읽는 필드는 기본값을 받고 task 는
    // 입력 단계에서 실패하지 않는다.
    let snap = resolve_decide(&store, &run);
    assert!(snap.failure.is_none(), "{:?}", snap.failure);
    let input = snap.value.to_internal();
    assert_eq!(input["a_verdict"], json!("pass"));
    assert_eq!(input["b_verdict"], json!("none"));
}

/// 입력을 선언하고 `from_input` 으로 읽는 workflow.
fn with_inputs() -> Value {
    json!({"contract_version": 2,
        "inputs": {"sha": {"type": "string"},
                   "repo": {"type": "string", "default": "origin"},
                   "jobs": {"type": "int64", "optional": true}},
        "jobs": [{"id": "check", "graph": {"tasks": [{
            "id": "decide", "command": custom(),
            "input_schema": {"type": "object", "fields": {
                "sha": {"type": "string"}, "repo": {"type": "string"},
                "jobs": {"type": "int64", "optional": true}}},
            "bindings": {"sha": {"from_input": "sha"}, "repo": {"from_input": "repo"},
                         "jobs": {"from_input": "jobs"}},
            "input_mapping": {"params": {"/sha": "/sha"}}}]}}]})
}

fn plan_with(store: &TaskStore, spec: Value, values: Option<Value>) -> crate::Result<WorkflowPlan> {
    let mut spec: WorkflowSpec = serde_json::from_value(spec).expect("spec");
    spec.input_values = values;
    store.plan_workflow(WS, spec, 1)
}

fn location(e: crate::AgentError) -> String {
    match e {
        crate::AgentError::TypeContract(f) => f.location.unwrap_or_default(),
        other => panic!("{other}"),
    }
}

/// 제출 때 준 값이 task 입력까지 간다. 기본값이 채워지고 빠져도 되는 입력은 비어 있다. 해석이
/// 실행의 값을 읽지 않고 고정 값을 쓰면 `sha` 가 달라져 잡힌다.
#[test]
fn a_workflow_input_reaches_the_task_that_binds_it() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let plan = plan_with(&store, with_inputs(), Some(json!({"sha": "1234567"}))).expect("plan");
    assert_eq!(plan.inputs, json!({"sha": "1234567", "repo": "origin"}));
    store.submit_workflow(&plan).expect("submit");
    store
        .judge_workflow_run(WS, &plan.run_id, 2)
        .expect("judge");
    let run = plan.run_id.clone();
    let decide = store.get(WS, &sid(&store, "decide")).unwrap().unwrap();
    let lookup = |id: &TaskId| store.get(WS, id).ok().flatten();
    let snapshot = resolve_inputs_with_jobs(
        &decide,
        decide.contract.as_ref().unwrap(),
        None,
        20,
        &lookup,
        &|_| None,
        &|| store.workflow_run_inputs(WS, &run),
    );
    assert!(snapshot.failure.is_none(), "{:?}", snapshot.failure);
    assert_eq!(
        snapshot.value.to_internal(),
        json!({"sha": "1234567", "repo": "origin"})
    );
    let (_, _, view) = store.workflow_run_view(WS, &run, 3).unwrap().unwrap();
    assert_eq!(view.inputs, json!({"sha": "1234567", "repo": "origin"}));
}

/// 값이 선언과 어긋나면 제출을 거절한다: 빠진 필수 입력, 타입이 다른 값, 선언하지 않은 이름,
/// 선언 없는 workflow 에 준 값, 선언하지 않은 입력을 읽는 binding.
#[test]
fn input_values_and_bindings_that_do_not_match_the_declaration_are_refused() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let store = TaskStore::new(&mut mem, "_host", &seq);
    for values in [
        None,
        Some(json!({"sha": 7})),
        Some(json!({"sha": "a", "extra": 1})),
    ] {
        let e = plan_with(&store, with_inputs(), values.clone()).unwrap_err();
        assert!(location(e).starts_with("/inputs"), "{values:?}");
    }
    let no_decl = json!({"contract_version": 2, "jobs": [{"id": "a", "graph": {"tasks": [
        {"id": "t", "command": custom()}]}}]});
    let e = plan_with(&store, no_decl, Some(json!({"sha": "a"}))).unwrap_err();
    assert_eq!(location(e), "/inputs");
    let mut unknown = with_inputs();
    unknown["jobs"][0]["graph"]["tasks"][0]["bindings"]["sha"] = json!({"from_input": "branch"});
    let e = plan_with(&store, unknown, Some(json!({"sha": "a"}))).unwrap_err();
    assert!(location(e).ends_with("/bindings/sha/from_input"));
}

/// workflow 밖의 task 는 `from_input` 을 쓸 수 없다.
#[test]
fn a_task_outside_a_workflow_cannot_read_a_workflow_input() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let graph = json!({"contract_version": 2, "tasks": [{
        "id": "t", "command": custom(),
        "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
        "bindings": {"sha": {"from_input": "sha"}},
        "input_mapping": {"params": {"/sha": "/sha"}}}]});
    let spec = serde_json::from_value(graph).expect("graph spec");
    let e = store.plan_graph(WS, spec, 1).unwrap_err();
    assert!(location(e).ends_with("/bindings/sha/from_input"));
}

/// 선언과 참조로 적은 정의가 참조를 푼 정의와 같은 task 를 만들고, 선언 하나만 골라 입력을 직접
/// 채워 실행할 수 있다. 단독 실행은 원래 정의의 job 을 만들지 않는다.
#[test]
fn a_declared_task_runs_inside_a_job_and_alone() {
    let definition = json!({"contract_version": 2,
        "inputs": {"commit": {"type": "string"}},
        "tasks": {"check": {
            "command": custom(),
            "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
            "input_mapping": {"params": {"/sha": "/sha"}}}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "first", "use": "check", "bindings": {"sha": {"from_input": "commit"}}}]}}]});
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let store = TaskStore::new(&mut mem, "_host", &seq);

    let mut spec = WorkflowSpec::from_json(&definition).expect("definition");
    spec.input_values = Some(json!({"commit": "abc"}));
    let plan = store.plan_workflow(WS, spec, 1).expect("plan");
    let ids: Vec<&str> = plan.tasks().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, [format!("{}.first", plan.run_id)]);

    let mut alone = WorkflowSpec::from_json_for(&definition, Some("check")).expect("alone");
    alone.input_values = Some(json!({"sha": "abc"}));
    let plan = store.plan_workflow(WS, alone, 1).expect("plan alone");
    let ids: Vec<&str> = plan.tasks().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, [format!("{}.check", plan.run_id)]);
    assert_eq!(plan.inputs, json!({"sha": "abc"}));
    assert_eq!(plan.jobs[0].id, "task");

    // 단독 실행의 입력은 그 task 의 입력 형식이다. 원래 workflow 의 입력 이름은 받지 않는다.
    let mut wrong = WorkflowSpec::from_json_for(&definition, Some("check")).expect("alone");
    wrong.input_values = Some(json!({"commit": "abc"}));
    assert!(store.plan_workflow(WS, wrong, 1).is_err());
    assert!(WorkflowSpec::from_json_for(&definition, Some("nope")).is_err());
}

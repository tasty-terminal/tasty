//! job 층 규칙, job 사이의 참조, 실행 입력의 선언.

use serde_json::{Map, Value, json};

use super::support::*;
use crate::*;

fn verdict() -> Value {
    json!({"type": "enum", "values": ["pass", "revise"]})
}

fn review(id: &str) -> Value {
    gives(
        id,
        object(json!({"verdict": verdict(), "sha": {"type": "string"}})),
    )
}

/// 이슈 job 둘과, 그 결과를 `bindings` 로 받는 병합 job.
fn merge_workflow(bindings: Value, fields: Value) -> Value {
    json!({"contract_version": 2, "name": "batch", "jobs": [
        {"id": "issue_a", "graph": {"tasks": [review("a_review")]},
         "result": {"verdict": {"from_task": "a_review", "pointer": "/verdict"},
                    "sha": {"from_task": "a_review", "pointer": "/sha"}}},
        {"id": "issue_b", "graph": {"tasks": [review("b_review")]},
         "result": {"verdict": {"from_task": "b_review", "pointer": "/verdict"}}},
        {"id": "merge", "needs": ["issue_a", "issue_b"], "start_when": "all_finished",
         "graph": {"tasks": [slot("merge_decide",
            json!({"input_schema": object(fields)}), json!({"bindings": bindings}))]}}]})
}

fn plain_merge() -> Value {
    merge_workflow(json!({}), json!({}))
}

#[test]
fn a_merge_job_binds_whole_result_documents_and_single_fields() {
    let mut nullable = verdict();
    nullable["nullable"] = json!(true);
    let definition = merge_workflow(
        json!({"a": {"from_job": "issue_a", "pointer": ""},
               "b_verdict": {"from_job": "issue_b", "pointer": "/outputs/verdict"},
               "a_state": {"from_job": "issue_a", "pointer": "/state"}}),
        json!({"a": {"type": "json"}, "b_verdict": nullable,
               "a_state": {"type": "enum",
                           "values": ["succeeded", "failed", "cancelled", "not_started"]}}),
    );
    let mut w = World::new();
    let submitted = w
        .engine()
        .submit(&definition, &Value::Null, None)
        .expect("submit");
    let run = submitted.run_id;
    assert!(run.starts_with("w-1-"), "{run}");
    // 두 job 의 결과 문서를 합쳐 받는 자리는 입력 크기 경고를 받는다.
    assert_eq!(submitted.warnings.len(), 1, "{:?}", submitted.warnings);
    assert!(submitted.warnings[0].contains("merge_decide"));

    w.done(&run, "a_review", json!({"verdict": "pass", "sha": "abc"}));
    w.fail(&run, "b_review");
    let input = w.input(&run, "merge_decide");
    assert_eq!(
        input["a"]["outputs"],
        json!({"verdict": "pass", "sha": "abc"})
    );
    assert_eq!(input["b_verdict"], Value::Null);
    assert_eq!(input["a_state"], "succeeded");
}

#[test]
fn a_result_field_keeps_its_source_type_and_becomes_nullable() {
    let binding = json!({"v": {"from_job": "issue_b", "pointer": "/outputs/verdict"}});
    let mut w = World::new();
    // null 을 받지 않는 입력에는 빌 수 있는 결과를 그대로 이을 수 없다.
    let e = w.refused(merge_workflow(binding.clone(), json!({"v": verdict()})));
    assert_eq!(e.location, "/jobs/2/graph/tasks/0/bindings/v");
    let e = w.refused(merge_workflow(
        binding,
        json!({"v": {"type": "int64", "nullable": true}}),
    ));
    assert!(e.message.contains("issue_b"), "{}", e.message);
}

#[test]
fn from_job_must_name_a_job_in_needs() {
    let mut v = merge_workflow(
        json!({"a": {"from_job": "issue_a", "pointer": ""}}),
        json!({"a": {"type": "json"}}),
    );
    v["jobs"][2]["needs"] = json!(["issue_b"]);
    let e = World::new().refused(v);
    assert!(
        e.message.contains("not in this job's needs"),
        "{}",
        e.message
    );
    assert_eq!(e.location, "/jobs/2/graph/tasks/0/bindings/a/from_job");
}

#[test]
fn two_jobs_cannot_share_a_slot_id() {
    let mut v = plain_merge();
    v["jobs"][1]["graph"]["tasks"][0]["id"] = json!("a_review");
    v["jobs"][1]["result"]["verdict"]["from_task"] = json!("a_review");
    let e = World::new().refused(v);
    assert!(e.message.contains("another job"), "{}", e.message);
    assert_eq!(e.location, "/jobs/1/graph/tasks/0/id");
}

#[test]
fn a_slot_cannot_reference_a_slot_of_another_job_directly() {
    let mut order = plain_merge();
    order["jobs"][2]["graph"]["tasks"][0]["depends_on"] = json!(["a_review"]);
    let value = merge_workflow(
        json!({"v": {"from_task": "a_review", "pointer": "/verdict"}}),
        json!({"v": verdict()}),
    );
    for definition in [order, value] {
        let e = World::new().refused(definition);
        assert!(e.message.contains("outside job merge"), "{}", e.message);
    }
}

/// 정의를 고치는 함수, 기대 메시지 조각, 기대 위치.
type Case = (fn(&mut Value), &'static str, &'static str);

#[test]
fn an_empty_job_a_cycle_and_bad_needs_are_rejected() {
    let cases: [Case; 7] = [
        (
            |v| v["jobs"][0]["graph"]["tasks"] = json!([]),
            "at least one task",
            "/jobs/0/graph/tasks",
        ),
        (
            |v| v["jobs"][0]["needs"] = json!(["merge"]),
            "cycle",
            "/jobs",
        ),
        (
            |v| v["jobs"][0]["needs"] = json!(["nope"]),
            "unknown job nope",
            "/jobs/0/needs/0",
        ),
        (
            |v| v["jobs"][0]["needs"] = json!(["issue_a"]),
            "itself",
            "/jobs/0/needs/0",
        ),
        (
            |v| v["jobs"][1]["id"] = json!("issue_a"),
            "more than once",
            "/jobs/1/id",
        ),
        (
            |v| v["jobs"][1]["id"] = json!("issue.b"),
            "'.'",
            "/jobs/1/id",
        ),
        (|v| v["jobs"] = json!([]), "at least one job", "/jobs"),
    ];
    for (edit, needle, location) in cases {
        let mut v = plain_merge();
        edit(&mut v);
        let e = World::new().refused(v);
        assert!(e.message.contains(needle), "{needle}: {}", e.message);
        assert_eq!(e.location, location, "{needle}");
    }
}

#[test]
fn result_sources_stay_in_their_job_and_name_rules_hold() {
    let refused = |name: &str, source: Value| {
        let mut v = plain_merge();
        v["jobs"][0]["result"][name] = source;
        World::new().refused(v)
    };
    let e = refused("other", json!({"from_task": "b_review"}));
    assert!(e.message.contains("not in this job"), "{}", e.message);
    let e = refused("x", json!({"from_task": "a_review", "pointer": "/missing"}));
    assert_eq!(e.location, "/jobs/0/result/x/pointer");
    let e = refused("Bad-Name", json!({"from_task": "a_review"}));
    assert_eq!(e.location, "/jobs/0/result/Bad-Name");

    let mut v = plain_merge();
    let many: Map<String, Value> = (0..65)
        .map(|i| (format!("r{i}"), json!({"from_task": "a_review"})))
        .collect();
    v["jobs"][0]["result"] = Value::Object(many);
    let e = World::new().refused(v);
    assert!(e.message.contains("at most 64"), "{}", e.message);
}

#[test]
fn the_slot_limit_applies_to_the_whole_workflow() {
    let slots = |prefix: &str, n: usize| -> Vec<Value> {
        (0..n).map(|i| plain(&format!("{prefix}{i}"))).collect()
    };
    let definition = |n: usize| {
        json!({"contract_version": 2, "jobs": [
            {"id": "a", "graph": {"tasks": slots("a", 600)}},
            {"id": "b", "graph": {"tasks": slots("b", n)}}]})
    };
    let mut w = World::new();
    let e = w.refused(definition(401));
    assert!(e.message.contains("at most 1000"), "{}", e.message);
    let run = w.submit(definition(400));
    assert_eq!(w.view(&run).slots.len(), 1000);
}

/// 자리에는 정한 키만 쓴다. 실행 순서와 관계없는 값은 task 내용이나 실행 입력에 적는다.
#[test]
fn unknown_keys_are_refused_where_they_are() {
    let cases = [
        ("/workspace", "/workspace"),
        ("/jobs/0/workspace_id", "/jobs/0/workspace_id"),
        ("/jobs/0/graph/id", "/jobs/0/graph/id"),
        (
            "/jobs/0/graph/tasks/0/command",
            "/jobs/0/graph/tasks/0/command",
        ),
    ];
    for (at, location) in cases {
        let mut v = plain_merge();
        let (parent, key) = at.rsplit_once('/').expect("pointer");
        v.pointer_mut(parent).expect("parent")[key] = json!(1);
        let e = World::new().refused(v);
        assert!(e.message.contains("unknown field"), "{at}: {}", e.message);
        assert_eq!(e.location, location);
    }
}

#[test]
fn a_slot_names_a_stored_task() {
    let e = World::new().refused(one_job(vec![json!({"id": "a", "task": "nope"})]));
    assert!(e.message.contains("no stored task nope"), "{}", e.message);
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/task");
    let e = World::new().refused(one_job(vec![json!({"id": "a"})]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0");
}

/// 실행 입력을 선언하고 `from_input` 으로 읽는 정의.
fn with_inputs() -> Value {
    let mut v = one_job(vec![slot(
        "decide",
        json!({"input_schema": object(json!({
            "sha": {"type": "string"}, "repo": {"type": "string"},
            "jobs": {"type": "int64", "optional": true}}))}),
        json!({"bindings": {"sha": {"from_input": "sha"}, "repo": {"from_input": "repo"},
                            "jobs": {"from_input": "jobs"}}}),
    )]);
    v["inputs"] = json!({"sha": {"type": "string"},
        "repo": {"type": "string", "default": "origin"},
        "jobs": {"type": "int64", "optional": true}});
    v
}

#[test]
fn a_workflow_input_reaches_the_slot_that_binds_it() {
    let mut w = World::new();
    let run = w.submit_with(with_inputs(), json!({"sha": "1234567"}));
    let expected = json!({"sha": "1234567", "repo": "origin"});
    assert_eq!(w.view(&run).run.inputs, expected);
    assert_eq!(w.input(&run, "decide"), expected);
}

#[test]
fn input_values_and_bindings_that_do_not_match_the_declaration_are_refused() {
    let mut w = World::new();
    for values in [
        json!({"sha": 7}),
        json!({"sha": "a", "extra": 1}),
        json!("text"),
    ] {
        let e = w.refused_with(with_inputs(), values.clone());
        assert!(
            e.location.starts_with("/inputs"),
            "{values}: {}",
            e.location
        );
    }
    let e = w.refused_with(one_job(vec![plain("t")]), json!({"sha": "a"}));
    assert_eq!(e.location, "/inputs");
    let mut unknown = with_inputs();
    unknown["jobs"][0]["graph"]["tasks"][0]["bindings"]["sha"] = json!({"from_input": "branch"});
    let e = w.refused_with(unknown, json!({"sha": "a"}));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/bindings/sha/from_input");
}

/// 값을 받지 못한 필수 입력을 읽는 자리는 실행 조건이 안 된 것이다. 제출은 받고 다른 자리는 돈다.
#[test]
fn a_slot_that_reads_a_workflow_input_without_a_value_stays_pending() {
    let mut definition = with_inputs();
    let tasks = definition["jobs"][0]["graph"]["tasks"]
        .as_array_mut()
        .expect("tasks");
    tasks.push(plain("free"));
    tasks.push(after("later", &["decide"]));
    let mut w = World::new();
    let run = w.submit_with(definition, Value::Null);
    w.done(&run, "free", json!({}));
    w.reconcile();
    let decide = w.slot(&run, "decide");
    assert_eq!(decide.state, SlotState::Pending);
    assert_eq!(decide.error, None);
    assert_eq!(w.state(&run, "later"), SlotState::Pending);
    assert_eq!(w.view(&run).run.state, RunState::Open);
    assert_eq!(w.tasks.requests.get(), 1);
}

/// 빠져도 된다고 선언한 입력은 값이 없어도 기다리지 않는다.
#[test]
fn an_optional_workflow_input_without_a_value_is_left_out() {
    let text = json!({"type": "string", "optional": true});
    let mut definition = one_job(vec![takes(
        "t",
        "note",
        text.clone(),
        json!({"from_input": "note"}),
    )]);
    definition["inputs"] = json!({ "note": text });
    let mut w = World::new();
    let run = w.submit_with(definition, Value::Null);
    assert_eq!(w.input(&run, "t"), json!({}));
}

/// 제출 때 고정한 판으로 돈다. 정의에 적힌 이름과 이름표는 실행 기록에 남는다.
#[test]
fn a_run_records_the_pinned_task_and_the_request_key() {
    let mut definition = one_job(vec![plain("a")]);
    definition["name"] = json!("nightly");
    definition["version"] = json!("1.2");
    let mut w = World::new();
    let run = w
        .engine()
        .submit(&definition, &Value::Null, Some("ask-1"))
        .expect("submit")
        .run_id;
    let view = w.view(&run);
    assert_eq!(view.run.name.as_deref(), Some("nightly"));
    assert_eq!(view.run.version.as_deref(), Some("1.2"));
    assert_eq!(
        view.run.jobs[0].slots[0].work,
        Work::Task(PinnedTask {
            task_id: "task-0".into(),
            version: "v1".into()
        })
    );
    let found = w.engine().find_by_request_key("ask-1").expect("find");
    assert_eq!(found.runs, [run]);
    let none = w.engine().find_by_request_key("ask-2").expect("find");
    assert_eq!(none, KeyMatches::default());
}

/// 실행 기록 하나에 담을 수 없는 정의는 거절한다.
#[test]
fn a_workflow_larger_than_one_record_is_refused() {
    let mut w = World::new();
    w.disk.entry_max = 2000;
    let slots = (0..40).map(|i| plain(&format!("t{i}"))).collect();
    let e = w.refused(one_job(slots));
    assert!(e.message.contains("one record holds"), "{}", e.message);
}

//! job 결과 문서.

use serde_json::{Map, Value, json};
use tasty_contract::types::MAX_VALUE_BYTES;

use super::support::*;
use crate::*;

fn out() -> Value {
    object(json!({
        "v": {"type": "int64", "nullable": true},
        "x": {"type": "int64"},
        "o": {"type": "string", "optional": true}}))
}

#[test]
fn a_result_document_tells_real_null_absent_failed_and_not_started_apart() {
    let mut w = World::new();
    let run = w.submit(json!({"contract_version": 2, "jobs": [
        {"id": "work", "graph": {"tasks": [gives("ok", out()), gives("bad", out())]},
         "result": {
            "real_null": {"from_task": "ok", "pointer": "/v"},
            "number": {"from_task": "ok", "pointer": "/x"},
            "absent": {"from_task": "ok", "pointer": "/o"},
            "failed": {"from_task": "bad", "pointer": "/x"}}},
        {"id": "after", "needs": ["work"], "graph": {"tasks": [gives("later", out())]},
         "result": {"number": {"from_task": "later", "pointer": "/x"}}}]}));
    w.done(&run, "ok", json!({"v": null, "x": 7}));
    w.fail(&run, "bad");

    let work = w.doc(&run, "work");
    assert_eq!(work["state"], "failed");
    assert_eq!(
        work["outputs"],
        json!({"real_null": null, "number": 7, "absent": null, "failed": null})
    );
    assert_eq!(
        work["output_missing"],
        json!([{"name": "absent", "reason": "absent"},
               {"name": "failed", "reason": "not_succeeded"}])
    );
    let after = w.doc(&run, "after");
    assert_eq!(after["state"], "not_started");
    assert_eq!(after["outputs"], json!({"number": null}));
    assert_eq!(
        after["output_missing"],
        json!([{"name": "number", "reason": "job_not_started"}])
    );
}

/// 실패한 자리가 쓴 세션도 결과에 싣는다. 세션에 닿지 못했으면 까닭을 적는다.
#[test]
fn a_result_carries_the_session_of_a_failed_slot() {
    let mut w = World::new();
    let talk = |id: &str| slot(id, json!({"session": true}), json!({}));
    let mut definition = one_job(vec![talk("used"), talk("unused")]);
    definition["jobs"][0]["result"] = json!({
        "used": {"from_task": "used", "read": "session"},
        "unused": {"from_task": "unused", "read": "session"}});
    let run = w.submit(local(definition));
    let id = w.task_run(&run, "used");
    w.tasks
        .change(&id, |r| r.report.session = Some(json!("session-1")));
    w.fail(&run, "used");
    w.fail(&run, "unused");
    let doc = w.doc(&run, "main");
    assert_eq!(doc["outputs"], json!({"used": "session-1", "unused": null}));
    assert_eq!(
        doc["output_missing"],
        json!([{"name": "unused", "reason": "no_session"}])
    );
}

/// 문자열 하나를 내는 자리 넷과 그 출력을 모두 싣는 결과.
fn four_outputs() -> Value {
    let names = ["d", "c", "b", "a"];
    let slots = names
        .iter()
        .map(|n| gives(n, json!({"type": "string"})))
        .collect();
    let result: Map<String, Value> = names
        .iter()
        .map(|n| (n.to_string(), json!({"from_task": n})))
        .collect();
    let mut definition = one_job(slots);
    definition["jobs"][0]["result"] = Value::Object(result);
    definition
}

#[test]
fn an_oversized_document_drops_the_biggest_outputs_first_and_keeps_the_job_state() {
    let mut w = World::new();
    let run = w.submit(four_outputs());
    let big = "x".repeat(200 * 1024);
    for n in ["a", "b", "c"] {
        w.done(&run, n, json!(big));
    }
    w.done(&run, "d", json!("small"));
    let doc = w.doc(&run, "main");
    assert_eq!(doc["state"], "succeeded");
    // 크기가 같으면 이름순으로 비운다.
    let bytes = big.len() + 2;
    assert_eq!(
        doc["output_missing"],
        json!([{"name": "a", "reason": "too_large", "bytes": bytes},
               {"name": "b", "reason": "too_large", "bytes": bytes}])
    );
    assert_eq!(doc["outputs"]["c"], json!(big));
    assert_eq!(doc["outputs"]["d"], "small");
    assert!(doc.to_string().len() <= MAX_VALUE_BYTES);
}

#[test]
fn a_small_record_limit_lowers_the_document_limit() {
    let mut w = World::new();
    w.disk.entry_max = 160 * 1024;
    let run = w.submit(four_outputs());
    let mid = "y".repeat(50 * 1024);
    for n in ["a", "b", "c", "d"] {
        w.done(&run, n, json!(mid));
    }
    let doc = w.doc(&run, "main");
    let dropped = doc["output_missing"].as_array().expect("list");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(dropped[0]["name"], "a");
    let record = w.disk.entries[&format!("tasty.workflow.job.{run}.main")].to_string();
    assert!(record.len() <= w.disk.entry_max, "{}", record.len());
}

fn issue(id: &str, slot_id: &str, schema: &Value) -> Value {
    json!({"id": id, "graph": {"tasks": [gives(slot_id, schema.clone())]},
           "result": {"out": {"from_task": slot_id}}})
}

fn merge_reading_both(schema: Value, decide: Value) -> Value {
    json!({"contract_version": 2, "jobs": [
        issue("issue_a", "a", &schema), issue("issue_b", "b", &schema),
        {"id": "merge", "needs": ["issue_a", "issue_b"], "start_when": "all_finished",
         "graph": {"tasks": [decide]}}]})
}

fn decide_on_documents() -> Value {
    slot(
        "decide",
        json!({"input_schema": object(json!({"a": {"type": "json"}, "b": {"type": "json"}}))}),
        json!({"bindings": {"a": {"from_job": "issue_a"}, "b": {"from_job": "issue_b"}}}),
    )
}

#[test]
fn all_finished_hands_both_result_documents_to_the_merge_slot() {
    let mut w = World::new();
    let run = w.submit(merge_reading_both(
        json!({"type": "string"}),
        decide_on_documents(),
    ));
    w.done(&run, "a", json!("looks good"));
    w.fail(&run, "b");
    let input = w.input(&run, "decide");
    assert_eq!(input["a"]["state"], "succeeded");
    assert_eq!(input["a"]["outputs"]["out"], "looks good");
    assert_eq!(input["b"]["state"], "failed");
    assert_eq!(
        input["b"]["output_missing"],
        json!([{"name": "out", "reason": "not_succeeded"}])
    );
}

#[test]
fn reading_several_large_documents_fails_at_the_input_stage() {
    let mut w = World::new();
    let run = w.submit(merge_reading_both(
        json!({"type": "string"}),
        decide_on_documents(),
    ));
    let big = "z".repeat(200 * 1024);
    w.done(&run, "a", json!(big));
    w.done(&run, "b", json!(big));
    let decide = w.slot(&run, "decide");
    assert_eq!(decide.state, SlotState::Failed);
    assert_eq!(decide.error.expect("error").stage, "input");
    assert_eq!(w.doc(&run, "issue_a")["outputs"]["out"], json!(big));
    assert_eq!(w.tasks.runs.borrow().len(), 2);
}

#[test]
fn an_optional_input_reading_under_a_missing_output_takes_its_default() {
    let decide = slot(
        "decide",
        json!({"input_schema": object(json!({
            "a_verdict": {"type": "string", "optional": true},
            "b_verdict": {"type": "string", "default": "none"}}))}),
        json!({"bindings": {
            "a_verdict": {"from_job": "issue_a", "pointer": "/outputs/out/verdict"},
            "b_verdict": {"from_job": "issue_b", "pointer": "/outputs/out/verdict"}}}),
    );
    let mut w = World::new();
    let run = w.submit(merge_reading_both(
        object(json!({"verdict": {"type": "string"}})),
        decide,
    ));
    w.done(&run, "a", json!({"verdict": "pass"}));
    w.fail(&run, "b");
    assert_eq!(
        w.input(&run, "decide"),
        json!({"a_verdict": "pass", "b_verdict": "none"})
    );
}

//! 결과의 확정과 저장.

use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_memory::{ListOpts, MemoryStore, MemoryValue, PutOpts, Scope};

use super::attempt::Completion;
use super::contract::FailureStage;
use super::runs::{create, echo, fresh_store, ping};
use super::types::TypeErrorKind;
use super::*;

fn raw_json(mem: &MemoryStore, key: &str) -> Value {
    match mem
        .get(&Scope::Global, key)
        .expect("get")
        .expect("entry")
        .value
    {
        MemoryValue::Json(v) => v,
        other => panic!("not json: {other:?}"),
    }
}

/// 회차 하나를 시작해 성공한 결과를 보고한다.
fn finish(store: &mut TaskStore, id: &TaskId, result: TaskResult) -> Task {
    store
        .set_state(1, id, TaskState::Running, 1)
        .expect("running");
    let done = Completion::succeeded(None, result);
    store.complete(1, id, done, 2).expect("complete").task
}

fn output(v: Value) -> TaskResult {
    TaskResult {
        exit_code: None,
        output: Some(v),
        error: None,
    }
}

#[test]
fn enum_results_succeed_for_any_declared_value_and_unknown_values_fail_validation() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let c = json!({
        "output_schema": {"type": "enum", "values": ["pass", "revise", "review"]}
    });
    let ok = create(&mut store, "ok", ping(), c.clone());
    let t = finish(&mut store, &ok.id, output(json!("revise")));
    assert_eq!(t.state, TaskState::Succeeded);
    let typed = t.typed_result.unwrap();
    assert_eq!(typed.output.to_internal(), json!("revise"));
    assert_eq!(t.result.unwrap().output, Some(json!("revise")));

    let bad = create(&mut store, "bad", ping(), c);
    let t = finish(&mut store, &bad.id, output(json!("unknown")));
    assert!(matches!(t.state, TaskState::Failed { .. }), "{:?}", t.state);
    let e = t.typed_result.unwrap().error.unwrap();
    assert_eq!(e.stage, FailureStage::OutputValidation);
    assert_eq!(e.type_error.unwrap().kind, TypeErrorKind::UnknownEnumValue);
}

#[test]
fn nullable_optional_unit_and_missing_results_stay_distinct() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let c = json!({
        "output_schema": {"type": "object", "fields": {
            "reviewer": {"type": "string", "nullable": true},
            "note": {"type": "string", "optional": true}
        }}
    });
    let t = create(&mut store, "obj", ping(), c);
    let t = finish(&mut store, &t.id, output(json!({"reviewer": null})));
    assert_eq!(t.state, TaskState::Succeeded);
    let out = t.typed_result.unwrap().output;
    assert_eq!(out.to_internal(), json!({"reviewer": null}));

    let barrier = json!({"kind": "wait_barrier", "name": "b"});
    let barrier = create(&mut store, "unit", barrier, Value::Null);
    let t = finish(&mut store, &barrier.id, output(json!({})));
    let typed = t.typed_result.unwrap();
    assert!(typed.has_output);
    assert_eq!(typed.output, super::types::TypedValue::Null);

    // 결과를 저장하지 않은 채 성공을 요청하면 실패로 끝난다.
    let missing = create(&mut store, "missing", ping(), Value::Null);
    store
        .set_state(1, &missing.id, TaskState::Running, 1)
        .unwrap();
    let t = store
        .set_state(1, &missing.id, TaskState::Succeeded, 2)
        .unwrap();
    assert!(matches!(t.state, TaskState::Failed { .. }));
    let typed = t.typed_result.unwrap();
    assert!(!typed.has_output);
    assert_eq!(typed.error.unwrap().stage, FailureStage::Persistence);

    // 출력이 없는 완료와 unit 완료는 저장소에서 다시 읽어도 구별된다.
    let reread = store.get(1, &barrier.id).unwrap().unwrap();
    assert!(reread.typed_result.unwrap().has_output);
    let reread = store.get(1, &missing.id).unwrap().unwrap();
    assert!(!reread.typed_result.unwrap().has_output);
}

#[test]
fn int64_extremes_survive_the_memory_store_exactly() {
    let (td, mut mem) = fresh_store();
    let values = json!([i64::MIN, i64::MAX, 9007199254740993_i64]);
    let id = {
        let mut store = TaskStore::new(&mut mem, "_host");
        let c = json!({
            "output_schema": {"type": "list", "items": {"type": "int64"}}
        });
        let t = create(&mut store, "ints", ping(), c);
        let t = finish(&mut store, &t.id, output(values.clone()));
        assert_eq!(t.state, TaskState::Succeeded);
        t.id
    };
    drop(mem);
    let mut mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("reopen");
    let store = TaskStore::new(&mut mem, "_host");
    let t = store.get(1, &id).unwrap().unwrap();
    // 읽은 task 의 값은 내부 표현(정수)이다.
    let typed = t.typed_result.as_ref().unwrap();
    assert_eq!(
        typed.output,
        super::types::TypedValue::List(vec![
            super::types::TypedValue::Int64(i64::MIN),
            super::types::TypedValue::Int64(i64::MAX),
            super::types::TypedValue::Int64(9007199254740993),
        ])
    );
    assert_eq!(typed.output.to_internal(), values);
    // 저장된 레코드에서는 출력과 무타입 투영 모두 10진 문자열이다.
    let stored = raw_json(&mem, &format!("tasty.task_run.{id}"));
    let wire = json!([
        "-9223372036854775808",
        "9223372036854775807",
        "9007199254740993"
    ]);
    assert_eq!(stored["task"]["typed_result"]["output"], wire);
    assert_eq!(stored["task"]["result"]["output"], wire);
    // 무타입 투영은 JSON 이라 메모리에서도 wire 형식이다.
    assert_eq!(t.result.as_ref().unwrap().output, Some(wire.clone()));
    // IPC 응답도 같은 serde 경계를 지난다.
    assert_eq!(
        serde_json::to_value(&t).unwrap()["typed_result"]["output"],
        wire
    );
}

#[test]
fn run_exit_code_is_the_output_and_execution_failures_keep_their_stage() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let t = create(
        &mut store,
        "run",
        echo(),
        json!({"allowed_exit_codes": [0, 7]}),
    );
    let streams = json!({"pid": 1, "stdout": {"text": "x"}});
    let t = finish(
        &mut store,
        &t.id,
        TaskResult {
            exit_code: Some(7),
            output: Some(streams.clone()),
            error: None,
        },
    );
    assert_eq!(t.state, TaskState::Succeeded);
    let typed = t.typed_result.unwrap();
    assert_eq!(typed.output.to_internal(), json!(7));
    assert_eq!(typed.raw.execution, Some(streams));

    let f = create(&mut store, "fail", echo(), Value::Null);
    store.set_state(1, &f.id, TaskState::Running, 1).unwrap();
    let failed = Completion::failed(None, "Run exited non-zero: code=Some(3)".into());
    let t = store.complete(1, &f.id, failed, 2).unwrap().task;
    assert!(matches!(t.state, TaskState::Failed { .. }));
    assert_eq!(
        t.typed_result.unwrap().error.unwrap().stage,
        FailureStage::Execution
    );
}

#[test]
fn retry_clears_the_result_and_delete_removes_the_record() {
    let (_td, mut mem) = fresh_store();
    {
        let mut store = TaskStore::new(&mut mem, "_host");
        let int = json!({"output_schema": {"type": "int64"}});
        let t = create(&mut store, "i", ping(), int);
        let t = finish(&mut store, &t.id, output(json!("x")));
        assert!(t.typed_result.is_some());
        let t = store.retry(1, &t.id, 3).unwrap();
        assert!(t.typed_result.is_none());
        assert!(t.result.is_none());
        store.delete(1, &t.id).unwrap();
        assert!(store.get(1, &t.id).unwrap().is_none());
    }
    assert!(
        mem.list(&Scope::Global, &ListOpts::default())
            .unwrap()
            .iter()
            .all(|e| !e.key.contains(".i"))
    );
}

#[test]
fn stored_int64_that_is_not_an_integer_fails_to_read() {
    let (_td, mut mem) = fresh_store();
    let id = {
        let mut store = TaskStore::new(&mut mem, "_host");
        let c = json!({"output_schema": {"type": "int64"}});
        let t = create(&mut store, "i", ping(), c);
        finish(&mut store, &t.id, output(json!(5)));
        t.id
    };
    let key = format!("tasty.task_run.{id}");
    let mut record = raw_json(&mem, &key);
    assert_eq!(record["task"]["typed_result"]["output"], json!("5"));
    record["task"]["typed_result"]["output"] = json!("5.5");
    mem.put(
        "_host",
        &Scope::Global,
        &key,
        &MemoryValue::Json(record),
        &PutOpts::default(),
    )
    .expect("put");
    let store = TaskStore::new(&mut mem, "_host");
    let e = store.get(1, &id).unwrap_err().to_string();
    assert!(e.contains("stored output"), "{e}");
}

/// 직렬화한 task 레코드에서 접수 응답이 몇 벌인지 센다.
fn accepted_copies(t: &Task) -> usize {
    serde_json::to_string(t)
        .unwrap()
        .matches("\"accepted\"")
        .count()
}

/// 접수 응답은 확정 전에는 task 의 `accepted` 에만, 결과를 확정하면 `raw.accepted` 에만 있다.
/// 러너·재시작 복구·외부 보고가 지나는 `complete`(성공·실패·결과 불명)와 결과 없는 실패 전이 모두 한
/// 벌이고 retry 뒤에는 없다.
#[test]
fn the_accepted_response_is_kept_once_before_and_after_the_result_is_settled() {
    use super::contract::AcceptedResponse;
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let accepted = AcceptedResponse::capture(&json!({"job": "J"}));
    let start = |store: &mut TaskStore, id: &str| {
        let t = create(store, id, ping(), Value::Null);
        store.set_accepted(1, &t.id, accepted.clone()).unwrap();
        let t = store.set_state(1, &t.id, TaskState::Running, 1).unwrap();
        // 확정 전 조회에서는 task 쪽에 보인다.
        assert_eq!(t.accepted.as_ref(), Some(&accepted));
        assert!(t.typed_result.is_none());
        assert_eq!(accepted_copies(&t), 1);
        assert_eq!(
            serde_json::to_value(&t).unwrap()["accepted"]["response"],
            json!({"job": "J"})
        );
        t.id
    };
    let settled = |t: &Task, label: &str| {
        assert!(t.accepted.is_none(), "{label}");
        let raw = &t.typed_result.as_ref().expect(label).raw;
        assert_eq!(raw.accepted.as_ref(), Some(&accepted), "{label}");
        assert_eq!(accepted_copies(t), 1, "{label}");
    };

    let id = start(&mut store, "a");
    let done = Completion::succeeded(None, output(json!({"state": "done"})));
    let t = store.complete(1, &id, done, 2).unwrap().task;
    assert_eq!(t.state, TaskState::Succeeded);
    settled(&t, "complete succeeded");

    let id = start(&mut store, "b");
    let t = store
        .complete(1, &id, Completion::failed(None, "poll failed".into()), 2)
        .unwrap()
        .task;
    assert!(matches!(t.state, TaskState::Failed { .. }));
    settled(&t, "complete failed");
    let t = store.retry(1, &t.id, 3).unwrap();
    assert!(t.accepted.is_none() && t.typed_result.is_none());
    assert_eq!(accepted_copies(&store.get(1, &t.id).unwrap().unwrap()), 0);

    let id = start(&mut store, "c");
    let t = store
        .set_state(1, &id, TaskState::Failed { error: "x".into() }, 2)
        .unwrap();
    settled(&t, "failed without a result");

    // 결과 불명은 결과를 확정하지 않으므로 task 쪽에 한 벌 남고 retry 가 지운다.
    let id = start(&mut store, "d");
    let lost = Completion::lost(None, "host restart".into());
    let t = store.complete(1, &id, lost, 2).unwrap().task;
    assert!(
        matches!(t.state, TaskState::Unknown { .. }),
        "{:?}",
        t.state
    );
    assert_eq!(t.accepted.as_ref(), Some(&accepted));
    assert_eq!(accepted_copies(&t), 1);
    let t = store.retry(1, &t.id, 3).unwrap();
    assert_eq!(accepted_copies(&t), 0);
}

#[test]
fn an_accepted_response_over_the_cap_keeps_a_char_aligned_prefix() {
    use super::contract::{ACCEPTED_RESPONSE_CAP, AcceptedResponse};
    let small = AcceptedResponse::capture(&json!({"a": 1}));
    assert_eq!(small.response, Some(json!({"a": 1})));
    assert!(!small.truncated && small.text.is_none() && small.dropped_bytes == 0);
    assert_eq!(
        serde_json::to_value(&small).unwrap(),
        json!({"response": {"a": 1}})
    );
    // `"ab` 세 바이트 뒤에 3바이트 문자가 이어져 상한이 문자 가운데에 걸린다.
    let v = json!(format!("ab{}", "가".repeat(ACCEPTED_RESPONSE_CAP)));
    let full = v.to_string();
    let big = AcceptedResponse::capture(&v);
    let text = big.text.clone().expect("text");
    assert!(big.truncated && big.response.is_none());
    assert_eq!(text.len(), ACCEPTED_RESPONSE_CAP - 1);
    assert!(full.starts_with(&text));
    assert_eq!(big.dropped_bytes as usize, full.len() - text.len());
}

/// Custom 의 최종 응답은 raw 에 상한까지만 둔다. 출력은 따로 저장하므로 상한을 넘는 응답도
/// 출력 값 상한 안이면 그대로 출력이 되고, 그보다 크면 출력 검증 실패로 끝나되 저장은 된다.
#[test]
fn a_custom_response_over_the_raw_cap_is_truncated_in_raw_but_not_in_the_output() {
    use super::contract::EXECUTION_RESPONSE_CAP;
    use super::types::MAX_VALUE_BYTES;
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let complete = |store: &mut TaskStore, id: &str, response: Value| {
        let t = create(store, id, ping(), Value::Null);
        store.set_state(1, &t.id, TaskState::Running, 1).unwrap();
        let done = Completion::succeeded(None, output(response));
        let t = store.complete(1, &t.id, done, 2).expect("stored").task;
        // 조회도 저장된 레코드에서 같은 값을 읽는다.
        assert_eq!(store.get(1, &t.id).unwrap().as_ref(), Some(&t));
        t
    };

    let t = complete(&mut store, "small", json!({"ok": true}));
    let raw = &t.typed_result.as_ref().unwrap().raw;
    assert_eq!(raw.execution, Some(json!({"ok": true})));
    assert!(raw.execution_truncated.is_none());

    // raw 상한은 넘지만 출력 값 상한 안이다.
    let mid = json!("가".repeat(EXECUTION_RESPONSE_CAP / 2));
    let t = complete(&mut store, "mid", mid.clone());
    assert_eq!(t.state, TaskState::Succeeded);
    let typed = t.typed_result.as_ref().unwrap();
    assert_eq!(typed.output.to_wire(), mid);
    assert!(typed.raw.execution.is_none());
    let head = typed.raw.execution_truncated.as_ref().expect("truncated");
    let full = mid.to_string();
    let text = head.text.as_deref().expect("text");
    assert!(head.truncated && head.response.is_none());
    assert!(text.len() <= EXECUTION_RESPONSE_CAP && full.starts_with(text));
    assert_eq!(head.dropped_bytes as usize, full.len() - text.len());

    // memory 값 상한(1 MiB)보다 큰 응답.
    let huge = json!("x".repeat(1024 * 1024 + 1));
    let t = complete(&mut store, "huge", huge);
    assert!(matches!(t.state, TaskState::Failed { .. }), "{:?}", t.state);
    let typed = t.typed_result.as_ref().unwrap();
    assert!(!typed.has_output);
    let error = typed.error.as_ref().unwrap();
    assert_eq!(error.stage, super::contract::FailureStage::OutputValidation);
    assert!(
        error.message.contains(&MAX_VALUE_BYTES.to_string()),
        "{}",
        error.message
    );
    assert!(typed.raw.execution.is_none());
    assert!(typed.raw.execution_truncated.as_ref().unwrap().truncated);
}

/// 줄바꿈 없는 긴 사유의 실패 보고는 레코드 상한을 넘는다. 줄인 보고는 사유가 상한 안이라 한
/// 번에 저장되고, 다시 줄일 대상이 아니다.
#[test]
fn a_failure_with_a_long_single_line_reason_is_stored_after_one_shrink() {
    use super::attempt::SHRUNK_ERROR_LIMIT;
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let t = create(&mut store, "c", ping(), Value::Null);
    store.set_state(1, &t.id, TaskState::Running, 1).unwrap();
    let report = Completion::failed(None, "e".repeat(1100 * 1024));
    let e = store
        .complete(1, &t.id, report.clone(), 2)
        .expect_err("too large to store");
    let shrunk = crate::runner::shrink_too_large_completion(&e, &report).expect("shrunk");
    let t = store
        .complete(1, &t.id, shrunk.clone(), 3)
        .expect("stored")
        .task;
    let TaskState::Failed { error } = &t.state else {
        panic!("{:?}", t.state);
    };
    assert!(error.len() <= SHRUNK_ERROR_LIMIT, "{}", error.len());
    assert!(error.starts_with("eee"), "{error}");
    assert!(
        error.contains(
            "...(truncated) (the full result could not be stored: memory: value too large"
        ),
        "{error}"
    );
    assert!(crate::runner::shrink_too_large_completion(&e, &shrunk).is_none());
}

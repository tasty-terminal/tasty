use serde_json::{Value, json};
use tasty_memory::MemoryStore;

use super::*;
use crate::task::attempt::Completion;
use crate::task::binding::InputSnapshot;
use crate::task::contract::{CappedJson, EXECUTION_RESPONSE_CAP, FailureStage};
use crate::task::runs::{create, fresh_store, run_of};
use crate::task::types::TypedValue;
use crate::task::{TaskState, TaskStore};

fn custom(params: Value) -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": params})
}

fn string_out() -> Value {
    json!({"output_schema": {"type": "string"}})
}

fn size(t: &Task) -> usize {
    serde_json::to_vec(t).unwrap().len()
}

/// 새 실행의 id 와 길이가 같은 id. 만들 때 잰 크기와 시험이 재는 크기가 같아진다.
fn id(last: char) -> String {
    format!("tr-{}{last}", "0".repeat(31))
}

/// 레코드가 정확히 `target` 바이트가 되는 params 문자열 길이.
fn pad_for(rules: Value, target: usize) -> usize {
    let probe = 1024;
    let run = run_of(&id('c'), custom(json!("p".repeat(probe))), rules);
    probe + target - size(&run)
}

/// 정의가 상한을 넘는 실행은 까닭을 남기고 정의를 싣지 않는다. 상한 안이면 그대로다.
#[test]
fn a_definition_over_the_limit_is_refused() {
    let pad = pad_for(Value::Null, MAX_RECORD_BEFORE_RESULT_BYTES);
    let fill = |extra: usize| custom(json!("p".repeat(pad + extra)));
    let at_limit = run_of(&id('c'), fill(0), Value::Null);
    assert_eq!(at_limit.run.refused, None);
    assert_eq!(size(&at_limit), MAX_RECORD_BEFORE_RESULT_BYTES);

    let over = run_of(&id('c'), fill(1), Value::Null);
    let why = over.run.refused.as_ref().expect("a refusal");
    assert_eq!(why.stage, FailureStage::Input);
    assert!(
        why.message.contains(&format!(
            "the request makes the task record {} bytes, over the {MAX_RECORD_BEFORE_RESULT_BYTES} byte limit",
            MAX_RECORD_BEFORE_RESULT_BYTES + 1
        )),
        "{}",
        why.message
    );
    assert!(size(&over) < 2048, "the definition is dropped");
}

/// 해석한 입력이 레코드를 상한 너머로 키우면 값 대신 입력 실패를 snapshot 에 남긴다.
#[test]
fn a_resolved_input_over_the_limit_is_kept_as_an_input_failure() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let rules = json!({"input_schema": {"type": "json"}});
    let t = create(&mut store, "c", custom(Value::Null), rules);
    let snapshot = |n: usize| InputSnapshot {
        resolved_at: 5,
        value: TypedValue::Json(json!("v".repeat(n))),
        execution: Default::default(),
        failure: None,
    };
    let kept = store.set_input_snapshot(1, &t.id, snapshot(1024)).unwrap();
    assert!(kept.input_snapshot.unwrap().failure.is_none());

    let t = store
        .set_input_snapshot(1, &t.id, snapshot(MAX_RECORD_BEFORE_RESULT_BYTES))
        .unwrap();
    let s = t.input_snapshot.as_ref().unwrap();
    assert_eq!(s.value, TypedValue::Null);
    let f = s.failure.as_ref().expect("input failure");
    assert_eq!(f.stage, FailureStage::Input);
    assert_eq!(f.location.as_deref(), Some("/input"));
    assert!(
        f.message.starts_with("task record too large: task ")
            && f.message
                .contains("the resolved input makes the task record"),
        "{}",
        f.message
    );
    assert_eq!(store.get(1, &t.id).unwrap().as_ref(), Some(&t));
}

/// 결과 전 레코드가 상한에 닿아도, 이스케이프가 가장 큰 사유로 줄인 실패와 가장 큰 접수 응답
/// 머리를 함께 실은 레코드가 memory 값 상한 안에 든다. 그래서 줄인 보고는 늘 기록된다.
#[test]
fn a_shrunk_failure_always_fits_beside_a_definition_at_the_limit() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let pad = pad_for(string_out(), MAX_RECORD_BEFORE_RESULT_BYTES);
    let t = run_of(&id('c'), custom(json!("p".repeat(pad))), string_out());
    store.create_run(&t).unwrap();
    assert_eq!(size(&t), MAX_RECORD_BEFORE_RESULT_BYTES);

    store.set_state(1, &t.id, TaskState::Running, 1).unwrap();
    let attempt = store.get(1, &t.id).unwrap().unwrap().attempt.unwrap().id;
    // JSON 텍스트를 다시 이스케이프하면 2배가 되는 머리.
    let accepted =
        CappedJson::capture_within(&json!("\"".repeat(EXECUTION_RESPONSE_CAP)), 1024 * 64);
    assert!(accepted.truncated);
    store.set_accepted(1, &t.id, accepted).unwrap();

    let report = Completion::failed(Some(attempt), "\u{1}".repeat(1100 * 1024));
    let e = store
        .complete(1, &t.id, report.clone(), 2)
        .expect_err("too large to store");
    let shrunk = crate::runner::shrink_too_large_completion(&e, &report).expect("shrunk");
    let t = store.complete(1, &t.id, shrunk, 3).expect("stored").task;
    assert!(matches!(t.state, TaskState::Failed { .. }));
    let record = size(&t);
    assert!(record <= tasty_memory::MAX_VALUE_BYTES, "{record}");
}

/// 상한은 memory 값 상한에서 결과 몫을 뺀 값과 768 KiB 중 작은 쪽이다. 몫을 남기지 못하면
/// 최솟값이다.
#[test]
fn the_limit_follows_the_memory_entry_limit() {
    const KIB: u64 = 1024;
    for (entry, limit, no_room) in [
        (1024 * KIB, 768 * 1024, false),
        (4096 * KIB, 768 * 1024, false),
        (900 * KIB, 644 * 1024, false),
        (320 * KIB, 64 * 1024, false),
        (319 * KIB, 64 * 1024, true),
        (256 * KIB, 64 * 1024, true),
        (0, 64 * 1024, true),
    ] {
        assert_eq!(limit_for(entry), limit, "entry {entry}");
        assert_eq!(leaves_no_result_room(entry), no_room, "entry {entry}");
    }
}

/// 저장소의 memory 값 상한이 작으면 결과 전 상한도 그만큼 작다. 넘는 기록은 시작하지 않는다.
#[test]
fn a_smaller_memory_entry_limit_refuses_to_start_a_larger_record() {
    let mut mem = MemoryStore::open_in_memory_with_config(tasty_memory::MemoryConfig {
        entry_max_bytes: 512 * 1024,
        ..Default::default()
    })
    .unwrap();
    let mut store = TaskStore::new(&mut mem, "_host");
    let limit = 256 * 1024;
    assert_eq!(store.record_limit(), limit);
    let pad = pad_for(Value::Null, limit);
    for (id, extra, starts) in [('a', 0, true), ('b', 1, false)] {
        let run = run_of(
            &self::id(id),
            custom(json!("p".repeat(pad + extra))),
            Value::Null,
        );
        store.create_run(&run).unwrap();
        let t = store.set_state(1, &run.id, TaskState::Running, 1).unwrap();
        assert_eq!(t.state == TaskState::Running, starts, "{id}");
        assert_eq!(t.attempt.is_some(), starts, "{id}");
    }
}

//! 결과 전 레코드 상한 — 상한을 넘는 정의·입력은 실행하지 않고 실패로 끝난다.

use serde_json::json;
use tasty_agent::TaskState;
use tasty_agent::runner::RunnerLoop;
use tasty_agent::task::TaskStore;
use tasty_agent::task::contract::FailureStage;
use tasty_agent::task::record_limit::{MAX_RECORD_BEFORE_RESULT_BYTES, REFUSED_TO_START};

use super::tests::fresh_ctx;
use super::*;
use crate::test_runs::{read_in as get, run_of, run_with, sh, stored_in};

fn store_op<R>(ctx: &RunnerContext, f: impl FnOnce(&mut TaskStore) -> R) -> R {
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER);
        f(&mut store)
    })
}

/// 러너 tick 을 task 가 끝날 때까지 돌린다. 상한 검사는 실행 전에 끝나 프로세스를 띄우지 않는다.
fn run_to_end(ctx: &RunnerContext, id: &str) -> Task {
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    for n in 0..20 {
        let snapshot = store_op(ctx, |s| s.list_in(1).unwrap());
        let set_ctx = ctx.clone();
        let res_ctx = ctx.clone();
        runner.tick(
            1,
            10 + n,
            &snapshot,
            move |ws, id, st, n| store_op(&set_ctx, |s| s.set_state(ws, id, st, n).map(|_| ())),
            move |ws, id, c, n| store_op(&res_ctx, |s| s.complete(ws, id, c, n).map(|_| ())),
        );
        let t = get(ctx, id);
        if t.state.is_terminal() {
            return t;
        }
    }
    panic!("{id} did not finish: {:?}", get(ctx, id).state);
}

fn failure_message(t: &Task) -> &str {
    match &t.state {
        TaskState::Failed { error } => error,
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// 상한보다 크게 저장된 정의는 실행하지 않고 실패로 끝낸다.
#[test]
fn a_definition_stored_over_the_limit_fails_without_running() {
    let (_td, ctx) = fresh_ctx();
    let id = store_op(&ctx, |s| {
        // 만들 때의 상한 검사를 거치지 않고 저장된 레코드를 흉내 낸다.
        let mut t = run_of("tr-big", sh("true"));
        t.metadata = json!({"x": "m".repeat(MAX_RECORD_BEFORE_RESULT_BYTES)});
        s.create_run(&t).unwrap();
        t.id
    });
    let t = run_to_end(&ctx, &id);
    assert_refused_to_start(&t);
}

/// 시작하지 않은 실패는 고정된 사유를 상태에만 싣고 회차 기록·결과를 붙이지 않는다.
fn assert_refused_to_start(t: &Task) {
    assert_eq!(failure_message(t), REFUSED_TO_START);
    assert!(t.attempt.is_none(), "{:?}", t.attempt);
    assert!(t.result.is_none() && t.typed_result.is_none());
    assert!(t.started_at.is_none());
}

/// 직렬화가 정확히 `size` 바이트인 레코드를 저장한다. 저장 값은 봉투만큼 더 크다.
fn record_of(ctx: &RunnerContext, size: usize) -> String {
    store_op(ctx, |s| {
        let mut t = run_of("tr-big", sh("true"));
        t.metadata = json!({"x": ""});
        let base = serde_json::to_vec(&t).unwrap().len();
        t.metadata = json!({"x": "m".repeat(size - base)});
        assert_eq!(serde_json::to_vec(&t).unwrap().len(), size);
        s.create_run(&t).unwrap();
        t.id
    })
}

/// 실패를 기록할 수 있는 최소 여유(memory 값 상한 − 레코드 직렬화 크기, 바이트). 상태가 `ready`
/// 에서 고정 사유의 `failed` 로 바뀌고 `finished_at` 이 붙는 만큼에 봉투를 더한 값이다.
const MIN_SLACK: usize = 139;

/// memory 값 상한에 수백 바이트 안으로 닿은 레코드도 실패를 기록하고 끝난다. 회차 기록과
/// 사유 사본이 붙던 때는 남은 몫이 약 0.5 KiB 이하이면 실패조차 기록하지 못해 Running 에 남았다.
#[test]
fn a_record_just_under_the_memory_entry_limit_still_fails() {
    for slack in [500, 400, MIN_SLACK, 700, 2000] {
        let (_td, ctx) = fresh_ctx();
        let id = record_of(&ctx, tasty_memory::MAX_VALUE_BYTES - slack);
        assert_refused_to_start(&run_to_end(&ctx, &id));
    }
}

/// 최소 여유보다 작으면 실패도 기록하지 못한다. 시작하지 않으므로 Ready 로 남고 회차 기록도
/// 자원 점유도 없다.
#[test]
fn a_record_without_room_for_the_failure_stays_ready() {
    let (_td, ctx) = fresh_ctx();
    let id = record_of(&ctx, tasty_memory::MAX_VALUE_BYTES - (MIN_SLACK - 1));
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    for n in 0..3 {
        let snapshot = store_op(&ctx, |s| s.list_in(1).unwrap());
        let set_ctx = ctx.clone();
        let res_ctx = ctx.clone();
        runner.tick(
            1,
            10 + n,
            &snapshot,
            move |ws, id, st, n| store_op(&set_ctx, |s| s.set_state(ws, id, st, n).map(|_| ())),
            move |ws, id, c, n| store_op(&res_ctx, |s| s.complete(ws, id, c, n).map(|_| ())),
        );
    }
    let t = get(&ctx, &id);
    assert!(matches!(t.state, TaskState::Ready), "{:?}", t.state);
    assert!(t.attempt.is_none());
    // 지우기는 레코드를 다시 쓰지 않으므로 정리할 수 있다.
    store_op(&ctx, |s| s.delete(1, &id)).expect("delete");
    store_op(&ctx, |s| assert!(s.get(1, &id).unwrap().is_none()));
}

/// 해석한 입력이 레코드를 상한 너머로 키우면 실행하지 않고 입력 단계 실패로 끝낸다.
#[test]
fn a_resolved_input_over_the_limit_fails_at_the_input_stage() {
    let (_td, ctx) = fresh_ctx();
    let content = json!({"metadata": {"pad": "m".repeat(300 * 1024)},
        "command": {"kind": "run", "command": ["true"]},
        "input_schema": {"type": "object", "fields": {"text": {"type": "string"}}},
        "input_mapping": {"args": ["/text"]}});
    let input = json!({"text": "x".repeat(200 * 1024)});
    stored_in(&ctx, run_with("tr-c", content, input));
    let t = run_to_end(&ctx, "tr-c");
    let typed = t.typed_result.as_ref().expect("typed result");
    let failure = typed.error.as_ref().expect("failure");
    assert_eq!(failure.stage, FailureStage::Input);
    assert!(
        failure
            .message
            .contains("the resolved input makes the task record"),
        "{}",
        failure.message
    );
    let snapshot = t.input_snapshot.as_ref().expect("snapshot");
    assert!(snapshot.failure.is_some());
    assert!(snapshot.execution.is_empty());
}

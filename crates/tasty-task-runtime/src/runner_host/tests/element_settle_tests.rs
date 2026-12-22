//! 끝난 task 의 요소를 저장소 본문 밖에서 정리하는 동안의 보호. 판정과 실행 사이에 그 task 가 다시 시작되지
//! 않고, 그 사이 받는 task 가 끝났으면 요소가 그 task 에 남지 않는다. 접수가 계획을 저장하고 요소를 잇는 동안에는
//! 그 workspace 의 task 를 시작하지 않는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tasty_agent::runner::{DispatchOutcome, TaskExecutor};
use tasty_agent::{TaskState, TaskStore};
use tasty_memory::HOST_OWNER;

use super::element_pass_tests::{build_and_clean, finish, stored};
use super::elements::Claim;
use super::holdings::settle_task_elements;
use super::tests::fresh_ctx;
use super::{HostExecutor, now_ms};
use crate::pool::fixture::{define_slots, holders, wants};

/// 정리하는 본문이 도는 동안과 적힌 것을 실행하는 동안 그 task 에 표지가 서 있고, 끝나면 내려간다.
#[test]
fn the_task_being_cleared_is_marked_from_before_the_body_until_its_elements_are_changed() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, _clean) = build_and_clean(&ctx);
    let seen = Arc::new(AtomicBool::new(false));
    let (pools, id, inside) = (ctx.pools.clone(), build.id.clone(), seen.clone());
    assert!(!ctx.pools.is_clearing(1, &build.id));
    let done: Result<(), String> = ctx.settling(&[(1, build.id.as_str())], move |_, _| {
        inside.store(pools.is_clearing(1, &id), Ordering::SeqCst);
        Ok(())
    });
    assert_eq!(done, Ok(()));
    assert!(seen.load(Ordering::SeqCst), "the body ran under the mark");
    assert!(!ctx.pools.is_clearing(1, &build.id));
}

/// 표지가 선 task 는 시작하지 않는다. 끝난 회차의 요소를 돌려주는 일이 새 회차가 요소를 쥔 뒤에 실행되면 새
/// 회차의 요소가 풀로 돌아가기 때문이다. 표지가 내려가면 시작한다.
#[test]
fn a_task_whose_elements_are_being_cleared_is_not_started() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let build = stored(&ctx, "build", |task| wants(task, "tree", "wt"));
    let mut exec = HostExecutor::new(ctx.clone());
    let mark = ctx.pools.clearing_task(1, &build.id);
    assert!(matches!(exec.dispatch(&build), DispatchOutcome::Deferred));
    assert!(holders(&ctx.pools, "wt").is_empty(), "it took no element");
    drop(mark);
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
}

/// 요소를 입력으로 받는 제출이 계획을 저장하고 요소를 잇는 동안에는 그 workspace 의 task 를 시작하지 않는다.
/// 잇지 못하면 그 실행은 통째로 지워지므로, 그 전에 시작한 task 가 있으면 안 된다.
#[test]
fn no_task_of_a_workspace_is_started_while_a_submit_connects_its_elements_there() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let build = stored(&ctx, "build", |task| wants(task, "tree", "wt"));
    let mut exec = HostExecutor::new(ctx.clone());
    let gate = ctx.pools.admission_gate(1);
    assert!(matches!(exec.dispatch(&build), DispatchOutcome::Deferred));
    assert!(holders(&ctx.pools, "wt").is_empty(), "it took no element");
    drop(gate);
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
}

/// 넘길 곳을 정한 본문이 끝난 뒤에 받는 task 가 취소됐다. 그 task 의 정리는 요소가 오기 전에 지나갔으므로,
/// 넘긴 쪽이 그 task 를 다시 보고 요소를 풀로 돌려준다. 끝난 task 에 요소가 남지 않는다.
#[test]
fn an_element_handed_to_a_task_that_ended_meanwhile_goes_back_to_the_pool() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    let (id, receiver, seq) = (build.id.clone(), clean.id.clone(), ctx.agent_seq.clone());
    let done = ctx.settling(&[(1, build.id.as_str())], move |mem, ops| {
        settle_task_elements(&mut *mem, ops, 1, &id, false)?;
        // 본문이 받는 task 를 정한 뒤에 그 task 가 취소됐다.
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .cancel(1, &receiver, now_ms())
            .map(drop)
    });
    assert!(done.is_ok(), "{done:?}");
    assert!(ctx.pools.wait_settled(Duration::from_secs(30)));
    assert!(
        holders(&ctx.pools, "wt").is_empty(),
        "the ended receiver holds nothing"
    );
}

/// 대조: 받는 task 가 끝나지 않았으면 넘긴 요소는 그 task 에 남는다.
#[test]
fn an_element_handed_to_a_task_that_has_not_ended_stays_with_it() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    let id = build.id.clone();
    let done = ctx.settling(&[(1, build.id.as_str())], move |mem, ops| {
        settle_task_elements(mem, ops, 1, &id, false)
    });
    assert!(done.is_ok(), "{done:?}");
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
}

/// 넘겨받은 task 가 취소됐지만 러너가 그 회차를 시작하고 있는 중이다(시작 표시를 한 뒤 취소가 저장되기 전에
/// task 를 읽고 프로세스를 띄웠으나 handle 을 아직 저장하지 못했다). 그 회차가 요소를 쓰고 있을 수 있으므로
/// 넘긴 쪽은 요소를 풀로 돌려주지 않는다.
#[test]
fn an_element_handed_to_a_task_that_is_being_started_is_not_taken_back() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    let starting = ctx.task_waker_hub.begin_start(1, &clean.id);
    let (id, receiver, seq) = (build.id.clone(), clean.id.clone(), ctx.agent_seq.clone());
    let done = ctx.settling(&[(1, build.id.as_str())], move |mem, ops| {
        settle_task_elements(&mut *mem, ops, 1, &id, false)?;
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .cancel(1, &receiver, now_ms())
            .map(drop)
    });
    assert!(done.is_ok(), "{done:?}");
    assert!(ctx.pools.wait_settled(Duration::from_secs(30)));
    assert_eq!(
        holders(&ctx.pools, "wt"),
        std::slice::from_ref(&clean.id),
        "the attempt being started keeps its element"
    );
    drop(starting);
}

/// 풀 스크립트를 기다리는 요청은 러너가 tick 마다 물어야 살아 있다. 접수 표지 때문에 시작을 미룬 tick 에도 물은
/// 것으로 친다. 그러지 않으면 다음 tick 에 그 요청이 버려져 돌던 스크립트가 중단된다.
#[cfg(unix)]
#[test]
fn a_request_waiting_for_a_pool_script_survives_a_tick_deferred_by_a_submit() {
    let (td, ctx) = fresh_ctx();
    let read = serde_json::json!({
        "command": ["sh", "-c", "sleep 5; printf '[{\"id\":\"w1\",\"value\":\"/w1\"}]'"],
        "timeout_ms": 20_000});
    crate::pool::fixture::define(
        &ctx.pools,
        td.path(),
        serde_json::json!({"name": "wt", "read": read}),
    );
    let build = stored(&ctx, "build", |task| wants(task, "tree", "wt"));
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Pending));
    assert!(
        exec.element_jobs.contains_key(&build.id),
        "the request runs"
    );
    let gate = ctx.pools.admission_gate(1);
    exec.drop_unasked_element_jobs();
    assert!(matches!(exec.dispatch(&build), DispatchOutcome::Deferred));
    exec.drop_unasked_element_jobs();
    assert!(
        exec.element_jobs.contains_key(&build.id),
        "the deferred tick did not drop the request"
    );
    drop(gate);
    // 대조: 묻지 않고 한 tick 을 넘기면 버려진다.
    exec.drop_unasked_element_jobs();
    exec.drop_unasked_element_jobs();
    assert!(!exec.element_jobs.contains_key(&build.id));
}

/// 주기 점검은 모든 workspace 의 배정을 본다. 다른 executor 가 띄운 회차가 handle 을 아직 저장하지 못했고 그
/// task 의 취소가 저장돼 있으면, 저장소와 저장된 handle 만으로는 오래전에 끝난 task 로 보인다. 시작 표시가 선
/// 동안에는 그 요소를 풀로 돌려주지 않고, 표시가 내려간 뒤에 돌려준다.
#[test]
fn the_periodic_check_leaves_the_element_of_an_attempt_another_executor_is_starting() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let build = stored(&ctx, "build", |task| wants(task, "tree", "wt"));
    let mut running = HostExecutor::new(ctx.clone());
    assert_eq!(running.claim(&build), Ok(Claim::Ready));
    let starting = ctx.task_waker_hub.begin_start(1, &build.id);
    let long_ago = now_ms().saturating_sub(3_600_000);
    finish(&ctx, &build, TaskState::Cancelled, long_ago);
    let mut other = HostExecutor::new(ctx.clone());
    other.sweep_elements();
    assert!(ctx.pools.wait_settled(Duration::from_secs(30)));
    assert_eq!(
        holders(&ctx.pools, "wt"),
        std::slice::from_ref(&build.id),
        "the attempt that may still run keeps its element"
    );
    drop(starting);
    other.next_sweep = None;
    other.sweep_elements();
    assert!(ctx.pools.wait_settled(Duration::from_secs(30)));
    assert!(holders(&ctx.pools, "wt").is_empty());
}

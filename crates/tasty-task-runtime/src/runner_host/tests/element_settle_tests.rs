//! 끝난 task 의 요소를 저장소 본문 밖에서 정리하는 동안의 보호. 판정과 실행 사이에 그 task 가 다시 시작되지
//! 않고, 시작하는 중인 회차의 요소는 정리하지 않는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tasty_agent::TaskState;
use tasty_agent::runner::{DispatchOutcome, TaskExecutor};

use super::element_pass_tests::{finish, taking};
use super::elements::Claim;
use super::tests::fresh_ctx;
use super::{HostExecutor, now_ms};
use crate::pool::fixture::{define_slots, holders};

/// 정리하는 본문이 도는 동안과 적힌 것을 실행하는 동안 그 task 에 표지가 서 있고, 끝나면 내려간다.
#[test]
fn the_task_being_cleared_is_marked_from_before_the_body_until_its_elements_are_changed() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let build = taking(&ctx, "tr-build", "tree", "wt");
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
    let build = taking(&ctx, "tr-build", "tree", "wt");
    let mut exec = HostExecutor::new(ctx.clone());
    let mark = ctx.pools.clearing_task(1, &build.id);
    assert!(matches!(exec.dispatch(&build), DispatchOutcome::Deferred));
    assert!(holders(&ctx.pools, "wt").is_empty(), "it took no element");
    drop(mark);
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
}

/// 풀 스크립트를 기다리는 요청은 러너가 tick 마다 물어야 살아 있다. 정리 표지 때문에 시작을 미룬 tick 에도 물은
/// 것으로 친다. 그러지 않으면 다음 tick 에 그 요청이 버려져 돌던 스크립트가 중단된다.
#[cfg(unix)]
#[test]
fn a_request_waiting_for_a_pool_script_survives_a_tick_deferred_by_the_cleanup() {
    let (td, ctx) = fresh_ctx();
    let read = serde_json::json!({
        "command": ["sh", "-c", "sleep 5; printf '[{\"id\":\"w1\",\"value\":\"/w1\"}]'"],
        "timeout_ms": 20_000});
    crate::pool::fixture::define(
        &ctx.pools,
        td.path(),
        serde_json::json!({"name": "wt", "read": read}),
    );
    let build = taking(&ctx, "tr-build", "tree", "wt");
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Pending));
    assert!(
        exec.element_jobs.contains_key(&build.id),
        "the request runs"
    );
    let mark = ctx.pools.clearing_task(1, &build.id);
    exec.drop_unasked_element_jobs();
    assert!(matches!(exec.dispatch(&build), DispatchOutcome::Deferred));
    exec.drop_unasked_element_jobs();
    assert!(
        exec.element_jobs.contains_key(&build.id),
        "the deferred tick did not drop the request"
    );
    drop(mark);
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
    let build = taking(&ctx, "tr-build", "tree", "wt");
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

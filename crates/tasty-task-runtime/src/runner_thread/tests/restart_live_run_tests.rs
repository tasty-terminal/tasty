//! 재시작 뒤 살아 있는 Run의 풀 요소를 검사한다.
//! 새 프로세스 그룹의 리더를 띄우므로 Unix에서만 실행한다.

use super::*;
use crate::pool::Owner;
use crate::process_gone_tests_support::{Leftovers, live_leader};

/// 요소 하나짜리 풀의 요소를 쥔 run 이 러너를 다시 세운 뒤에도 살아 있으면 다른 요청이 그 요소를
/// 받으면 안 된다. 프로세스가 끝나 결과를 회수할 수 없으면 결과 불명이 되고 그때 반환한다.
#[test]
fn a_live_run_keeps_its_pool_member_until_it_ends_after_a_restart() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU);
    holds_gpu(&ctx, &id);
    let (pid, _left) = live_leader();
    put_run_handle(&ctx, &id, pid);

    // 부팅 정리와 러너 시작 정리 둘 다 같은 판정을 한다.
    for _ in 0..2 {
        let restored = purge_and_reload_on_restart(&ctx, 1);
        assert_eq!(restored.len(), 1, "살아 있는 Run 을 복원한다");
        assert_eq!(state_of(&ctx, &id), TaskState::Running);
        assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    }
    assert!(
        !another_request_gets_gpu(&ctx),
        "살아 있는 Run 의 요소를 넘겼다"
    );

    // 러너가 감시하기 전에 프로세스가 끝났고 저장된 종료 결과가 없다.
    put_run_handle(&ctx, &id, DEAD_PID);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert!(matches!(state_of(&ctx, &id), TaskState::Unknown { .. }));
    assert!(gpu_holders(&ctx).is_empty(), "끝난 Run 의 요소를 반환한다");
    assert!(another_request_gets_gpu(&ctx));
}

/// 살아 있는 동안 그 요소가 다른 요청으로 넘어갔다면, 끝난 Run 의 반환은 그 요청의 배정을 건드리지
/// 않는다.
#[test]
fn a_restored_run_returns_only_a_member_it_still_holds() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU);
    let member = task_takes(&ctx.pools, "gpu", 1, &id);
    let (pid, _left) = live_leader();
    put_run_handle(&ctx, &id, pid);
    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(state_of(&ctx, &id), TaskState::Running);
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);

    // 그 사이 요소가 반납되고 다른 요청이 받았다.
    ctx.pools
        .release("gpu", &member.id, &Owner::task(1, &id, "gpu"))
        .unwrap();
    assert!(another_request_gets_gpu(&ctx));
    put_run_handle(&ctx, &id, DEAD_PID);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state_of(&ctx, &id), TaskState::Unknown { .. }));
    assert_eq!(gpu_holders(&ctx), vec!["other".to_string()]);
}

/// 두 풀(`gpu`·`db`)의 요소를 쥔 Running run 하나. 프로세스는 살아 있다.
fn running_run_with_holdings(ctx: &RunnerContext) -> (String, Leftovers) {
    let id = running_holder(ctx, GPU_AND_DB);
    holds_gpu(ctx, &id);
    task_takes(&ctx.pools, "db", 1, &id);
    let (pid, left) = live_leader();
    put_run_handle(ctx, &id, pid);
    (id, left)
}

/// 러너를 켜기 전에 취소한 run: 다음 정리가 남은 요소를 반환한다.
#[test]
fn a_run_cancelled_while_no_runner_watched_it_returns_its_holdings_on_restart() {
    let (_td, ctx) = ctx();
    let (id, _left) = running_run_with_holdings(&ctx);
    // 살아 있는 Run 이라 정리가 요소를 그대로 둔다.
    crate::runner_thread::purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    assert_eq!(db_holders(&ctx), vec![id.clone()]);

    cancel(&ctx, &id);
    crate::runner_thread::purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert!(
        gpu_holders(&ctx).is_empty(),
        "취소한 run 의 gpu 요소가 남았다"
    );
    assert!(
        db_holders(&ctx).is_empty(),
        "취소한 run 의 db 요소가 남았다"
    );
    assert!(!handle_left(&ctx, &id));
    assert!(another_request_gets_gpu(&ctx));
}

/// 러너를 멈춘 동안 취소한 run: 러너를 다시 켤 때 정리가 남은 요소를 반환한다.
#[test]
fn a_run_cancelled_while_the_runner_was_stopped_returns_its_holdings_on_start() {
    let (_td, ctx) = ctx();
    let (id, _left) = running_run_with_holdings(&ctx);
    cancel(&ctx, &id);

    let registry = crate::runner_thread::RunnerRegistry::new();
    assert!(registry.start(ctx.clone(), 1));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !gpu_holders(&ctx).is_empty() && std::time::Instant::now() < deadline {
        tasty_utils::time::sleep(std::time::Duration::from_millis(20));
    }
    registry.stop(1);
    assert!(
        gpu_holders(&ctx).is_empty(),
        "취소한 run 의 gpu 요소가 남았다"
    );
    assert!(
        db_holders(&ctx).is_empty(),
        "취소한 run 의 db 요소가 남았다"
    );
    assert!(!handle_left(&ctx, &id));
}

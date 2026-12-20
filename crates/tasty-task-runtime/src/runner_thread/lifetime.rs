//! 러너의 시작과 끝. 시작할 때는 앞 호스트가 남긴 회차를 정리해 이어받고, 끝날 때는 저장하지 못한 handle 과
//! 띄운 프로세스를 정리한다.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tasty_agent::TaskId;
use tasty_agent::runner::{DispatchHandle, RunnerLoop};

use super::{
    Unread, judge_at_start, judge_left_runs, resettle_waiting_tasks, restart_holders, settle,
};
use crate::runner_host::{HostExecutor, RunnerContext};

/// 남은 회차를 정리하고 복원한 러너와, 읽지 못해 아직 판정하지 못한 회차.
pub(super) fn restored_runner(
    ctx: &RunnerContext,
    workspace_id: u32,
    stopping: Arc<AtomicBool>,
) -> (RunnerLoop<HostExecutor>, Unread) {
    ctx.task_waker_hub.forget_kept(workspace_id);
    let mut unread = Unread::default();
    let reloaded = judge_at_start(ctx, workspace_id, &mut unread);
    crate::budget::runner_presence(ctx, workspace_id, false);
    let executor = HostExecutor::new(ctx.clone()).with_stop_signal(stopping);
    let mut runner = RunnerLoop::new(executor);
    take_over(ctx, workspace_id, &mut runner, reloaded, &mut unread);
    (runner, unread)
}

/// 시작할 때 읽지 못한 회차를 다시 판정해 이어받는다. 남은 것이 없으면 저장소에 가지 않는다.
pub(super) fn retry_unread(
    ctx: &RunnerContext,
    workspace_id: u32,
    runner: &mut RunnerLoop<HostExecutor>,
    unread: &mut Unread,
) {
    if !unread.is_left() {
        return;
    }
    unread.judge_again();
    let reloaded = judge_left_runs(ctx, workspace_id, unread, &|id| {
        runner.running.contains_key(id)
            || runner.spawned.contains_key(id)
            || runner.executor.watches(id)
    });
    if unread.settles() {
        resettle_waiting_tasks(ctx, workspace_id, unread);
    }
    take_over(ctx, workspace_id, runner, reloaded, unread);
}

/// 복원한 회차를 러너에 넘긴다. 점유를 넘겨받지 못한 회차는 시작하지 않고 `unread` 에 남긴다.
fn take_over(
    ctx: &RunnerContext,
    workspace_id: u32,
    runner: &mut RunnerLoop<HostExecutor>,
    reloaded: Vec<(TaskId, DispatchHandle)>,
    unread: &mut Unread,
) {
    for (task_id, handle) in reloaded {
        let adopted =
            restart_holders::adopt_reloaded(ctx, workspace_id, &mut runner.executor, &task_id);
        match adopted {
            Ok(()) => drop(runner.running.insert(task_id, handle)),
            Err(error) => unread.run(workspace_id, &task_id, &error),
        }
    }
}

/// 러너를 끝낸다. 저장하지 못한 handle 은 프로세스를 끝내기 전에 저장한다. 기다리는 동안 호스트가
/// 꺼져도 남은 프로세스를 찾을 수 있게 하기 위해서다. 띄운 전처리·후처리가 끝나기를 기다린 뒤 종결된 task 의
/// 점유를 돌려준다.
pub(crate) fn end_runner(
    ctx: &RunnerContext,
    workspace_id: u32,
    mut runner: RunnerLoop<HostExecutor>,
) {
    // 이 러너가 끝나면 저장하지 못한 handle 을 아는 곳이 없다.
    runner.executor.settle_unsaved_handles();
    // handle 을 저장하기 전에 돌려주지 못한 점유도 이 러너만 안다.
    runner.executor.retry_releases();
    crate::budget::runner_presence(ctx, workspace_id, true);
    let deadline = runner.executor.stop_children();
    settle::settle_at_runner_end(ctx, workspace_id, deadline);
}

//! 러너의 시작과 끝. 시작할 때는 앞 호스트가 남긴 회차를 정리해 이어받고, 끝날 때는 저장하지 못한 handle 과
//! 띄운 프로세스를 정리한다.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tasty_agent::runner::{DispatchHandle, RunnerLoop};

use super::{purge_and_reload_on_restart, restart_holders, settle};
use crate::runner_host::{HostExecutor, RunnerContext, stored_process};

/// 남은 회차를 정리하고 복원한 러너.
pub(super) fn restored_runner(
    ctx: &RunnerContext,
    workspace_id: u32,
    stopping: Arc<AtomicBool>,
) -> RunnerLoop<HostExecutor> {
    ctx.task_waker_hub.forget_kept(workspace_id);
    let reloaded = purge_and_reload_on_restart(ctx, workspace_id);
    crate::budget::runner_presence(ctx, workspace_id, false);
    let executor = HostExecutor::new(ctx.clone()).with_stop_signal(stopping);
    let mut runner = RunnerLoop::new(executor);
    for (task_id, handle) in reloaded {
        // 앞 호스트의 전처리는 프로세스를 알아야 이어서 확인한다. 읽지 못했으면 점유를 남기고 다음 복원에
        // 맡긴다.
        let preparation = match &handle {
            DispatchHandle::AwaitDispatchAnswer { .. } => {
                let id = task_id.clone();
                let proc = ctx.with_memory(move |mem| stored_process(mem, workspace_id, &id));
                if proc.is_none() {
                    tracing::warn!(
                        "agent runner ws{workspace_id}: the preprocess record of {task_id} not read; its holdings stay until the next restore"
                    );
                    continue;
                }
                proc
            }
            _ => None,
        };
        restart_holders::adopt_reloaded(ctx, workspace_id, &mut runner.executor, &task_id);
        if let Some(proc) = preparation {
            runner.executor.restore_preparation(&task_id, proc);
        }
        runner.running.insert(task_id, handle);
    }
    runner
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

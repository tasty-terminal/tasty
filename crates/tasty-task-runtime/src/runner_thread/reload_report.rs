//! 재시작 복구가 정한 결과를 task 에 기록하고, 끝난 회차의 점유와 handle 을 정리한다.

use tasty_agent::runner::{
    DispatchHandle, PollOutcome, completion_retryable, shrink_too_large_completion,
};
use tasty_agent::task::Completion;
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::{TaskId, TaskState};
use tasty_memory::{HOST_OWNER, Scope};

use super::{RunnerContext, Unread, read_task, restart_holders};
use crate::runner_host::{Recorded, evict_run_result, handle_key, read_handle};

/// 재시작 복구의 완료 보고를 기록한 결과.
pub(super) enum ReloadReport {
    /// 기록했다. 후처리가 남았으면 task 는 아직 Running 이다.
    Recorded(Box<tasty_agent::Task>),
    /// 받아들여지지 않았다. 다시 내도 같아 handle 을 지운다.
    Rejected,
    /// 기록하지 못했다. 다시 보고하도록 handle 을 남긴다.
    Kept(tasty_agent::AgentError),
}

/// 재시작 복구의 완료 보고를 기록한다.
pub(super) fn record_reload_completion(
    ctx: &RunnerContext,
    workspace_id: u32,
    task_id: &TaskId,
    completion: Completion,
    now: u64,
) -> ReloadReport {
    match ctx.complete_task(workspace_id, task_id, completion.clone(), now) {
        Ok(receipt) => ReloadReport::Recorded(Box::new(receipt.task)),
        Err(e) if let Some(shrunk) = shrink_too_large_completion(&e, &completion) => {
            tracing::warn!(
                "reload completion for {task_id} too large to record, settling it as a failure: {e}"
            );
            record_reload_completion(ctx, workspace_id, task_id, shrunk, now)
        }
        Err(e) => reload_completion_unrecorded(task_id, e),
    }
}

/// 기록하지 못한 재시작 복구 보고.
fn reload_completion_unrecorded(task_id: &TaskId, e: tasty_agent::AgentError) -> ReloadReport {
    if completion_retryable(&e) {
        ReloadReport::Kept(e)
    } else {
        tracing::warn!("reload completion for {task_id} rejected: {e}");
        ReloadReport::Rejected
    }
}

/// handle 을 지우고, 지운 뒤에 그 실행의 폴더를 지운다. 폴더가 먼저 없어지면 남은 handle 로 결과를 찾을 수 없다.
pub(super) fn evict_handle(ctx: &RunnerContext, workspace_id: u32, task_id: &TaskId) {
    let id = task_id.clone();
    let evicted = ctx.with_memory(move |mem| -> tasty_agent::Result<_> {
        let handle = read_handle(&*mem, workspace_id, &id)?;
        mem.delete(HOST_OWNER, &Scope::Global, &handle_key(&id), None)?;
        Ok(handle)
    });
    match evicted {
        Ok(handle) => {
            if let Some(recorded) = handle.as_ref().and_then(Recorded::of) {
                recorded.remove_dir(&ctx.run_root);
            }
        }
        Err(error) => {
            tracing::warn!(%error, "failed to evict a finished task handle; reload will retry");
        }
    }
}

/// 결과를 확정하고 점유를 반환한다. 본 작업의 결과를 기록한 뒤 후처리가 남은 회차는 점유와 handle 을 남기고,
/// 러너가 이어 갈 handle 을 돌려준다. 기록하지 못한 회차는 `unread` 에 적는다.
pub(super) fn finalize_precise_tasks(
    ctx: &RunnerContext,
    workspace_id: u32,
    now: u64,
    precise: &[(TaskId, Option<String>, PollOutcome)],
    unread: &mut Unread,
) -> Vec<(TaskId, DispatchHandle)> {
    let mut resumed = Vec::new();
    for (task_id, attempt, outcome) in precise {
        let completion = match outcome {
            PollOutcome::Done(r) => Completion::succeeded(attempt.clone(), r.clone()),
            PollOutcome::Failed(err) => Completion::failed(attempt.clone(), err.clone()),
            PollOutcome::Exited(r) => Completion::exited(attempt.clone(), r.clone()),
            PollOutcome::Lost(reason) => Completion::lost(attempt.clone(), reason.clone()),
            PollOutcome::Postprocessed(r) => Completion::postprocessed(attempt.clone(), r.clone()),
            // 저장된 결과가 종결이 아니면 이전처럼 handle 만 지운다. 다른 머신에 맡긴 실행은 러너가 이어
            // 기다리므로 여기서 정하지 않는다.
            PollOutcome::Active | PollOutcome::Unconfirmed(_) => {
                evict_handle(ctx, workspace_id, task_id);
                continue;
            }
        };
        // 확정 전의 task 가 쥔 점유. 부팅 정리가 이 회차의 점유를 남겨 두었으므로(살아 있었을
        // 수 있는 Run) 끝난 것을 확인한 지금 반환한다.
        let Some((held, recorded)) =
            finish_reloaded(ctx, workspace_id, task_id, completion, now, unread)
        else {
            continue;
        };
        evict_run_result(ctx, workspace_id, task_id);
        if let ReloadReport::Recorded(task) = recorded
            && let Some(PostprocessPhase::Pending { run, not_before_ms }) = pending_phase(&task)
        {
            let next = DispatchHandle::PostprocessPending { run, not_before_ms };
            resumed.push((task_id.clone(), next));
        } else if restart_holders::release_reloaded_holdings(ctx, workspace_id, task_id, held) {
            evict_handle(ctx, workspace_id, task_id);
        }
    }
    resumed
}

/// 확정하기 전의 task 를 읽고 완료를 기록한다. 읽거나 기록하지 못했으면 `unread` 에 적고 `None` 이다.
pub(super) fn finish_reloaded(
    ctx: &RunnerContext,
    workspace_id: u32,
    task_id: &TaskId,
    completion: Completion,
    now: u64,
    unread: &mut Unread,
) -> Option<(Option<tasty_agent::Task>, ReloadReport)> {
    let recorded = read_task(ctx, workspace_id, task_id).map(|held| {
        let recorded = record_reload_completion(ctx, workspace_id, task_id, completion, now);
        (held, recorded)
    });
    let error = match recorded {
        Ok((_, ReloadReport::Kept(error))) | Err(error) => error,
        Ok(recorded) => return Some(recorded),
    };
    unread.run(workspace_id, task_id, &error);
    None
}

/// Running 인 회차가 기다리는 후처리 단계.
fn pending_phase(task: &tasty_agent::Task) -> Option<PostprocessPhase> {
    let progress = task.attempt.as_ref()?.postprocess.as_ref()?;
    (matches!(task.state, TaskState::Running)).then_some(progress.phase)
}

//! Reconcile task-owned semaphore and lease holders before runner restart.

use super::{RunnerContext, now_ms};
use crate::runner_host::{
    BudgetResume, HostExecutor, budget_resumes_after_restart, own_lease, own_semaphore,
    release_own_holdings, resumes_after_restart,
};
use tasty_agent::runner::RunnerLoop;
use tasty_agent::task::Completion;
use tasty_agent::{Task, TaskId, TaskResult, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, Scope};

/// 예산 요구량이 있는 회차를 예산용 재시작 판정이 유지하는가(유지 또는 판정 불가). 그런 회차는
/// 대기(`AwaitExternal` 등)로 살아 있을 수 있어 점유를 풀지 않고 실패로 바꾸지 않는다.
fn budget_keeps(mem: &dyn MemoryStorage, workspace_id: u32, task: &Task) -> bool {
    crate::budget::task_demand(task).is_ok_and(|a| !a.is_zero())
        && budget_resumes_after_restart(mem, workspace_id, task) != BudgetResume::Return
}

/// 재시작 정리 대상: Running 이고 자기 id 로 점유를 쥔 task. 저장된 Run·후처리 handle 로 다시
/// 감시할 회차는 뺀다. 그 프로세스는 살아 있을 수 있어 handle 복원이 점유를 유지하거나, 끝난 것을
/// 확인한 뒤 반환한다([`crate::runner_host::release_own_holdings`]). 예산 요구량이 있는 회차는
/// 예산용 판정([`budget_resumes_after_restart`])이 유지하거나 판정하지 못하면 뺀다. 별도 holder 를 지정한
/// 점유와, candidates 만 지정한 pool 에서 실제로 얻은 자원은 여기서 찾지 못한다.
fn restart_candidates(ctx: &RunnerContext, workspace_id: u32) -> Vec<Task> {
    let seq = ctx.agent_seq.clone();
    ctx.with_memory(move |mem| {
        let listed = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref()).list(workspace_id);
        let Ok(tasks) = listed else {
            return Vec::new();
        };
        let mem: &dyn MemoryStorage = mem;
        tasks
            .into_iter()
            .filter(|t| matches!(t.state, TaskState::Running))
            .filter(|t| own_semaphore(t).is_some() || own_lease(t).is_some())
            .filter(|t| !resumes_after_restart(mem, workspace_id, t))
            .filter(|t| !budget_keeps(mem, workspace_id, t))
            .collect()
    })
}

/// 재시작 정리 대상의 점유를 반환하고 host restart 실패로 표시한다. 돌려주지 못해도 끝낸다.
/// 저장된 handle 이 있으면 뒤이은 reload 와 러너 tick 이 그 handle 로 다시 돌려준다.
pub(super) fn purge_stale_holders(ctx: &RunnerContext, workspace_id: u32) {
    let candidates = restart_candidates(ctx, workspace_id);
    if candidates.is_empty() {
        return;
    }
    let count = candidates.len();
    settle_and_fail(ctx, workspace_id, candidates, "purge", move |mem, task| {
        if let Err(e) = release_own_holdings(mem, workspace_id, task) {
            tracing::warn!(
                "purge: holdings of {} not all returned; a later cleanup returns them if its handle is stored: {e}",
                task.id
            );
        }
        true
    });
    tracing::info!(
        "agent runner ws{workspace_id}: processed {count} stale holder candidate(s) during startup cleanup"
    );
}

/// task 마다 `settles` 를 부르고, 참을 돌려준 task 를 host restart 실패로 표시한다. 점유의 반환은 `settles` 가
/// 시도한다. 반환에 실패했을 때 task 를 끝낼지도 `settles` 가 정한다.
fn settle_and_fail(
    ctx: &RunnerContext,
    workspace_id: u32,
    candidates: Vec<Task>,
    context: &'static str,
    settles: impl Fn(&mut dyn MemoryStorage, &Task) -> bool + Send + Sync + 'static,
) {
    let now = now_ms();
    let seq = ctx.agent_seq.clone();
    let transitioned = ctx.with_memory(move |mem| {
        let mut transitioned = Vec::new();
        for task in &candidates {
            if !settles(&mut *mem, task) {
                continue;
            }
            let mut store = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref());
            fail_restarted_task(
                &mut store,
                workspace_id,
                &task.id,
                now,
                context,
                &mut transitioned,
            );
        }
        transitioned
    });
    ctx.fire_terminal_tasks(workspace_id, transitioned);
}

/// 복원한 회차가 부팅 정리가 남겨 둔 점유를 넘겨받는다. Run·후처리와, 예산용 판정이 유지한
/// 대기(`AwaitExternal`·`PolledDispatch`·`BarrierPoll`)는 semaphore·lease·handle 을 넘겨받아 TTL 을
/// 갱신하고 끝날 때 반환한다. 승인 예약은 모든 복원 회차가 넘겨받는다.
pub(super) fn adopt_reloaded(
    ctx: &RunnerContext,
    workspace_id: u32,
    exec: &mut HostExecutor,
    task_id: &TaskId,
) {
    if let Some(task) = super::load_task(ctx, workspace_id, task_id) {
        let t = task.clone();
        let adopt = ctx
            .store(move |mem| {
                resumes_after_restart(mem, workspace_id, &t)
                    || budget_resumes_after_restart(mem, workspace_id, &t) == BudgetResume::Keep
            })
            .unwrap_or_else(|error| {
                tracing::warn!(%error, workspace_id, "restored holdings not checked");
                false
            });
        if adopt {
            exec.adopt_restored_run(workspace_id, &task);
        }
    }
    exec.adopt_budget(workspace_id, task_id);
}

/// reload 때 이어 갈 수 없는 회차를 실패로 확정하고, handle 과 그 task 가 자기 id 로 쥔 점유를
/// 반환한다. 기록하지 못하면 모두 남겨 다음 reload 가 다시 확정한다. 점유를 돌려주지 못하면 handle 을 남긴다.
pub(super) fn mark_dead_tasks(
    ctx: &RunnerContext,
    workspace_id: u32,
    scope: &Scope,
    now: u64,
    dead: &[(TaskId, Option<String>, String)],
) {
    for (task_id, attempt, err) in dead {
        let held = super::load_task(ctx, workspace_id, task_id);
        let completion = Completion::failed(attempt.clone(), err.clone());
        let recorded = super::record_reload_completion(ctx, workspace_id, task_id, completion, now);
        if !matches!(recorded, super::ReloadReport::Kept)
            && release_reloaded_holdings(ctx, workspace_id, task_id, held)
        {
            super::evict_handle(ctx, scope, task_id);
        }
    }
}

/// runner tick 의 예산 정리. 정리할 때가 되면 대기 항목과, 이 runner 가 쥐거나 지켜보지 않는 끝난
/// 회차의 승인 몫을 정리하고, 재시작 때 판정하지 못해 남겨 둔 예산 회차를 다시 판정한다
/// ([`rejudge_unwatched_budget_runs`]).
pub(super) fn prune_budget_due(
    ctx: &RunnerContext,
    workspace_id: u32,
    now: u64,
    next_at: &mut u64,
    runner: &RunnerLoop<HostExecutor>,
) {
    let owned = || {
        let mut ids = runner.executor.owned_runs();
        ids.extend(runner.running.keys().cloned());
        ids
    };
    if crate::budget::prune_waiting_due(ctx, workspace_id, now, next_at, &owned) {
        rejudge_unwatched_budget_runs(ctx, workspace_id, &|id| {
            runner.running.contains_key(id) || runner.executor.watches(id)
        });
    }
}

/// 다시 감시해 끝난 것을 확인한 회차의 점유를 돌려준다. task 를 읽지 못했거나(`None`) 돌려주지 못하면
/// `false` 다. 그때 호출자는 handle 을 남기고, runner tick 이나 다음 reload 가 다시 돌려준다.
pub(super) fn release_reloaded_holdings(
    ctx: &RunnerContext,
    workspace_id: u32,
    task_id: &TaskId,
    task: Option<Task>,
) -> bool {
    let Some(task) = task else {
        tracing::warn!(
            "agent runner ws{workspace_id}: {task_id} was not read; its handle stays until its holdings are returned"
        );
        return false;
    };
    if let Err(e) = ctx.with_memory(move |mem| release_own_holdings(mem, workspace_id, &task)) {
        tracing::warn!(
            "agent runner ws{workspace_id}: holdings of {task_id} not all returned; its handle stays for a retry: {e}"
        );
        return false;
    }
    true
}

/// runner tick 의 재판정: 이 runner 가 지켜보지 않는 Running 회차 가운데 예산 승인 예약을 쥔 것을
/// 예산용 재시작 판정으로 다시 본다. 재시작 때 판정하지 못해 남긴 회차가 대상이다. 이어 갈
/// handle 이 없으면(반환) 점유와 예약을 돌려주고 host restart 실패로 바꾼다. 유지·판정 불가는 둔다.
pub(super) fn rejudge_unwatched_budget_runs(
    ctx: &RunnerContext,
    workspace_id: u32,
    watched: &dyn Fn(&TaskId) -> bool,
) {
    let seq = ctx.agent_seq.clone();
    let held: Vec<Task> = ctx.with_memory(move |mem| {
        let Ok(ledger) = tasty_agent::budget::LedgerStore::new(&mut *mem, HOST_OWNER).load() else {
            return Vec::new();
        };
        let store = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref());
        ledger
            .entries
            .iter()
            .filter(|e| e.state == tasty_agent::budget::EntryState::Granted)
            .filter_map(|e| match &e.origin {
                tasty_agent::budget::EntryOrigin::Runner {
                    workspace_id: w,
                    task_id,
                    ..
                } if *w == workspace_id => store.get(workspace_id, task_id).ok().flatten(),
                _ => None,
            })
            .filter(|t| matches!(t.state, TaskState::Running))
            .collect()
    });
    let candidates: Vec<Task> = held.into_iter().filter(|t| !watched(&t.id)).collect();
    if candidates.is_empty() {
        return;
    }
    settle_and_fail(
        ctx,
        workspace_id,
        candidates,
        "budget re-check",
        move |mem, task| {
            if budget_resumes_after_restart(&*mem, workspace_id, task) != BudgetResume::Return {
                return false;
            }
            let returned = release_own_holdings(mem, workspace_id, task);
            if let Err(e) = &returned {
                tracing::warn!("budget re-check of {} kept its reservation: {e}", task.id);
            }
            returned.is_ok()
        },
    );
}

// Failed result persistence must not prevent the state transition or downstream notifications.
fn fail_restarted_task(
    store: &mut TaskStore<'_>,
    workspace_id: u32,
    task_id: &tasty_agent::TaskId,
    now: u64,
    context: &str,
    transitioned: &mut Vec<Task>,
) {
    if let Err(e) = store.set_result(
        workspace_id,
        task_id,
        TaskResult {
            exit_code: None,
            output: None,
            error: Some("host restart".to_string()),
        },
    ) {
        tracing::warn!("{context} set_result for {task_id} failed: {e}");
    }
    match store.set_state(
        workspace_id,
        task_id,
        TaskState::Failed {
            error: "host restart".to_string(),
        },
        now,
    ) {
        Ok((task, downstream)) => {
            transitioned.push(task);
            transitioned.extend(downstream);
        }
        Err(e) => tracing::warn!("{context} set_state for {task_id} failed: {e}"),
    }
}

#[cfg(test)]
#[path = "restart_holders_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "budget_restart_tests.rs"]
mod budget_restart_tests;

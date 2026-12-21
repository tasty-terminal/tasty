//! Reconcile task-owned semaphore and lease holders before runner restart.

use super::{RunnerContext, Unread, now_ms};
use crate::runner_host::{
    BudgetResume, HostExecutor, budget_judgement, handle_resumes, holdings_to_adopt, is_preparing,
    own_lease, own_semaphore, process_of_record, read_handle, records_holdings,
    release_own_holdings, release_recorded,
};
use serde_json::Value;
use tasty_agent::runner::RunnerLoop;
use tasty_agent::task::Completion;
use tasty_agent::{Task, TaskId, TaskResult, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

/// 저장된 handle 을 읽은 뒤의 판정: 예산 요구량이 있는 회차를 예산용 재시작 판정이 유지하는가. 그런 회차는
/// 대기(`AwaitExternal` 등)로 살아 있을 수 있어 점유를 풀지 않고 실패로 바꾸지 않는다.
fn budget_keeps(handle: Option<&Value>, task: &Task) -> bool {
    crate::budget::task_demand(task).is_ok_and(|a| !a.is_zero())
        && budget_judgement(handle, task) != BudgetResume::Return
}

/// 재시작 정리 대상: Running 이고 자기 id 로 점유를 쥔 task. 저장된 Run·후처리 handle 로 다시
/// 감시할 회차는 뺀다. 그 프로세스는 살아 있을 수 있어 handle 복원이 점유를 유지하거나, 끝난 것을
/// 확인한 뒤 반환한다([`crate::runner_host::release_own_holdings`]). 예산 요구량이 있는 회차는
/// 예산용 판정([`budget_judgement`])이 유지하면 뺀다. handle 을 읽지 못한 회차는 판정하지 않고 `unread` 에
/// 적는다. 판정에 쓴 handle 을 함께 돌려준다. 별도 holder 로 얻은 점유와 candidates 풀에서 얻은 lease 만
/// 쥔 회차는 여기서 끝내지 않는다. 저장된 handle 에 적힌 점유를 이어받은 러너나 그 회차를 끝내는 쪽이
/// 돌려준다.
fn restart_candidates(
    ctx: &RunnerContext,
    workspace_id: u32,
    unread: &mut Unread,
    watched: &dyn Fn(&TaskId) -> bool,
) -> Vec<(Task, Option<Value>)> {
    let seq = ctx.agent_seq.clone();
    let listed = ctx.with_memory(move |mem| -> tasty_agent::Result<_> {
        let tasks = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref()).list(workspace_id)?;
        let mem: &dyn MemoryStorage = mem;
        Ok(tasks
            .into_iter()
            .filter(|t| matches!(t.state, TaskState::Running))
            .filter(|t| own_semaphore(t).is_some() || own_lease(t).is_some())
            .map(|t| (read_handle(mem, workspace_id, &t.id), t))
            .collect::<Vec<_>>())
    });
    let holders = listed.unwrap_or_else(|error| {
        unread.list(workspace_id, "tasks", &error);
        Vec::new()
    });
    let mut candidates = Vec::new();
    for (handle, task) in holders {
        if !unread.judges(&task.id, watched) {
            continue;
        }
        match handle {
            Ok(handle) => {
                let resumes = handle.as_ref().is_some_and(|h| handle_resumes(h, &task));
                if !resumes && !budget_keeps(handle.as_ref(), &task) {
                    candidates.push((task, handle));
                }
            }
            Err(error) => unread.run(workspace_id, &task.id, &error),
        }
    }
    candidates
}

/// 재시작 정리 대상의 점유를 판정에 쓴 handle 로 찾아 반환하고 host restart 실패로 표시한다. 돌려주지 못해도
/// 끝낸다. 저장된 handle 이 있으면 뒤이은 reload 와 러너 tick 이 그 handle 로 다시 돌려준다.
pub(super) fn purge_stale_holders(
    ctx: &RunnerContext,
    workspace_id: u32,
    unread: &mut Unread,
    watched: &dyn Fn(&TaskId) -> bool,
) {
    let candidates = restart_candidates(ctx, workspace_id, unread, watched);
    if candidates.is_empty() {
        return;
    }
    let count = candidates.len();
    settle_and_fail(
        ctx,
        workspace_id,
        candidates,
        "purge",
        move |mem, task, handle| {
            let handle = handle.unwrap_or(&Value::Null);
            if let Err(e) = release_recorded(mem, workspace_id, task, handle) {
                tracing::warn!(
                    "purge: holdings of {} not all returned; a later cleanup returns them if its handle is stored: {e}",
                    task.id
                );
            }
            true
        },
    );
    tracing::info!(
        "agent runner ws{workspace_id}: processed {count} stale holder candidate(s) during startup cleanup"
    );
}

/// task 마다 `settles` 를 부르고, 참을 돌려준 task 를 host restart 실패로 표시한다. 점유의 반환은 `settles` 가
/// 시도한다. 반환에 실패했을 때 task 를 끝낼지도 `settles` 가 정한다. 판정에 쓴 handle 이 있으면 함께 넘긴다.
fn settle_and_fail(
    ctx: &RunnerContext,
    workspace_id: u32,
    candidates: Vec<(Task, Option<Value>)>,
    context: &'static str,
    settles: impl Fn(&mut dyn MemoryStorage, &Task, Option<&Value>) -> bool + Send + Sync + 'static,
) {
    let now = now_ms();
    let seq = ctx.agent_seq.clone();
    let transitioned = ctx.with_memory(move |mem| {
        let mut transitioned = Vec::new();
        for (task, handle) in &candidates {
            if !settles(&mut *mem, task, handle.as_ref()) {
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
/// 갱신하고 끝날 때 반환한다. 얻은 점유를 handle 에 적은 다른 대기도 같다. 승인 예약은 모든 복원 회차가 넘겨받는다. 앞 호스트의 전처리가 남았으면 그 종료를
/// 이어서 확인한다. 읽지 못하면 아무것도 넘겨받지 않고 오류를 돌려준다.
pub(super) fn adopt_reloaded(
    ctx: &RunnerContext,
    workspace_id: u32,
    exec: &mut HostExecutor,
    task_id: &TaskId,
) -> tasty_agent::Result<()> {
    let (seq, id) = (ctx.agent_seq.clone(), task_id.clone());
    let (handle, adopted) = ctx.with_memory(move |mem| -> tasty_agent::Result<_> {
        let handle = read_handle(&*mem, workspace_id, &id)?;
        let task = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref()).get(workspace_id, &id)?;
        let adopted = match (&handle, task) {
            (Some(handle), Some(task))
                if handle_resumes(handle, &task)
                    || budget_judgement(Some(handle), &task) == BudgetResume::Keep
                    || records_holdings(handle, &task) =>
            {
                let held = holdings_to_adopt(mem, workspace_id, &task, handle)?;
                Some((task, held))
            }
            _ => None,
        };
        Ok((handle, adopted))
    })?;
    if let (Some(handle), Some((task, held))) = (&handle, adopted) {
        exec.adopt_run(workspace_id, &task, handle, held);
    }
    exec.adopt_budget(workspace_id, task_id);
    if let Some(handle) = &handle
        && is_preparing(handle)
        && let Some(proc) = process_of_record(handle)
    {
        exec.restore_preparation(task_id, proc);
    }
    Ok(())
}

/// reload 때 이어 갈 수 없는 회차를 실패로 확정하고, handle 과 그 task 가 자기 id 로 쥔 점유를
/// 반환한다. 기록하지 못하면 모두 남기고 `unread` 에 적는다. 점유를 돌려주지 못하면 handle 을 남긴다.
pub(super) fn mark_dead_tasks(
    ctx: &RunnerContext,
    workspace_id: u32,
    now: u64,
    dead: &[(TaskId, Option<String>, String)],
    unread: &mut Unread,
) {
    for (task_id, attempt, err) in dead {
        let completion = Completion::failed(attempt.clone(), err.clone());
        let finished = super::reload_report::finish_reloaded(
            ctx,
            workspace_id,
            task_id,
            completion,
            now,
            unread,
        );
        if let Some((held, _)) = finished
            && release_reloaded_holdings(ctx, workspace_id, task_id, held)
        {
            super::reload_report::evict_handle(ctx, workspace_id, task_id);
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

/// 다시 감시해 끝난 것을 확인한 회차의 점유를 돌려준다. task 가 지워졌거나(`None`) 돌려주지 못하면
/// `false` 다. 그때 호출자는 handle 을 남기고, runner tick 이나 다음 reload 가 다시 돌려준다.
pub(super) fn release_reloaded_holdings(
    ctx: &RunnerContext,
    workspace_id: u32,
    task_id: &TaskId,
    task: Option<Task>,
) -> bool {
    let Some(task) = task else {
        tracing::warn!(
            "agent runner ws{workspace_id}: {task_id} was deleted before its holdings were returned; its handle stays for a later cleanup"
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
    let candidates: Vec<_> = held
        .into_iter()
        .filter(|t| !watched(&t.id))
        .map(|t| (t, None))
        .collect();
    if candidates.is_empty() {
        return;
    }
    settle_and_fail(
        ctx,
        workspace_id,
        candidates,
        "budget re-check",
        move |mem, task, _| {
            // 판정과 반환에 같은 handle 을 쓴다. 읽지 못하면 판정하지 않는다.
            let Ok(handle) = read_handle(&*mem, workspace_id, &task.id) else {
                return false;
            };
            if budget_judgement(handle.as_ref(), task) != BudgetResume::Return {
                return false;
            }
            let found = handle.as_ref().unwrap_or(&Value::Null);
            let returned = release_recorded(mem, workspace_id, task, found);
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
#[path = "tests/restart_holders_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/budget_restart_tests.rs"]
mod budget_restart_tests;

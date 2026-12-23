//! 러너 복구 시 참조 관계와 실행 핸들을 보존하면서 오래된 작업을 정리한다.

use super::{RunnerContext, now_ms, stored_handle_ids};
use crate::runner_host::evict_task_side_keys;
use tasty_agent::TaskStore;
use tasty_memory::HOST_OWNER;

/// 사용자가 며칠 안에 결과를 확인한다는 가정으로 정한 잠정 보존 기간. 실사용 측정에 근거한 값은 아니다.
const AGENT_TASK_GC_MIN_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// memory TTL 대신 TaskStore의 참조·Running 보호 규칙을 거쳐 오래된 작업을 지운다.
/// 완료 상태만 고르면 방치된 Waiting 작업과 그 입력을 계속 남기므로 상태 필터는 두지 않는다.
pub(super) fn gc_stale_tasks(ctx: &RunnerContext, workspace_id: u32) {
    gc_old_runs(ctx, workspace_id);
    let Some(plan) = gc_plan_sweep(ctx, workspace_id) else {
        return;
    };
    if plan.deleted.is_empty() {
        return;
    }
    if !gc_apply_sweep_plan(ctx, workspace_id, &plan) {
        return;
    }
    for id in &plan.deleted {
        evict_task_side_keys(ctx, workspace_id, id);
    }
    tracing::info!(
        "agent runner ws{workspace_id}: GC swept {} stale task(s), {} retained (still referenced)",
        plan.deleted.len(),
        plan.retained.len()
    );
}

/// 종결된 지 오래된 실행 기록을 지운다. 풀 요소나 handle 을 쥔 것은 남긴다.
fn gc_old_runs(ctx: &RunnerContext, workspace_id: u32) {
    // 배정 표를 읽지 못하는 동안에는 누가 요소를 쥐었는지 모른다.
    if ctx.pools.store_fault().is_some() {
        return;
    }
    let held: Vec<_> = ctx
        .pools
        .held_by_tasks(None)
        .into_iter()
        .map(|h| h.task_id)
        .collect();
    let seq = ctx.agent_seq.clone();
    let deleted = ctx.with_memory(move |mem| -> tasty_agent::Result<_> {
        let mut keep = stored_handle_ids(&*mem, workspace_id)?;
        keep.extend(held.iter().cloned());
        TaskStore::new(mem, HOST_OWNER, seq.as_ref()).delete_old_runs(
            workspace_id,
            AGENT_TASK_GC_MIN_AGE_MS,
            now_ms(),
            &keep,
        )
    });
    match deleted {
        Ok(ids) => {
            for id in &ids {
                evict_task_side_keys(ctx, workspace_id, id);
            }
            if !ids.is_empty() {
                tracing::info!(
                    "agent runner ws{workspace_id}: deleted {} old task run(s)",
                    ids.len()
                );
            }
        }
        Err(e) => tracing::warn!("agent runner ws{workspace_id}: old task runs not deleted: {e}"),
    }
}

fn gc_plan_sweep(
    ctx: &RunnerContext,
    workspace_id: u32,
) -> Option<tasty_agent::task::TaskSweepPlan> {
    let filter = tasty_agent::task::TaskPurgeFilter {
        states: None,
        older_than_ms: Some(AGENT_TASK_GC_MIN_AGE_MS),
        now_ms: now_ms(),
    };
    let seq = ctx.agent_seq.clone();
    // 이전 회차의 종료를 확인하는 중인 task 는 지우지 않는다. 지우면 handle 이 사라져 점유를 반환할
    // 정리가 없어진다.
    let plan = ctx.with_memory(move |mem| {
        let keep = stored_handle_ids(&*mem, workspace_id)?;
        let store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
        store.plan_sweep(workspace_id, &filter, &keep)
    });
    match plan {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::warn!("agent task GC ws{workspace_id}: plan_sweep failed: {e}");
            None
        }
    }
}

fn gc_apply_sweep_plan(
    ctx: &RunnerContext,
    workspace_id: u32,
    plan: &tasty_agent::task::TaskSweepPlan,
) -> bool {
    let (seq, plan) = (ctx.agent_seq.clone(), plan.clone());
    let res = ctx.with_memory(move |mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
        store.apply_sweep_plan(workspace_id, &plan)
    });
    match res {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("agent task GC ws{workspace_id}: apply_sweep_plan failed: {e}");
            false
        }
    }
}

//! 끝난 지 오래된 실행 기록을 지운다.

use super::{RunnerContext, now_ms, stored_handle_ids};
use crate::runner_host::evict_task_side_keys;
use tasty_agent::TaskStore;
use tasty_memory::HOST_OWNER;

/// 사용자가 며칠 안에 결과를 확인한다는 가정으로 정한 잠정 보존 기간. 실사용 측정에 근거한 값은 아니다.
pub(super) const AGENT_TASK_GC_MIN_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// 종결된 지 오래된 실행 기록을 지운다. 풀 요소나 handle 을 쥔 것은 남긴다.
pub(crate) fn delete_old_runs(ctx: &RunnerContext, workspace_id: u32) {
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
    let deleted = ctx.with_memory(move |mem| -> tasty_agent::Result<_> {
        let mut keep = stored_handle_ids(&*mem, workspace_id)?;
        keep.extend(held.iter().cloned());
        TaskStore::new(mem, HOST_OWNER).delete_old_runs(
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

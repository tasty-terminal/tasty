//! 종결 뒤 풀 요소·예산 예약·handle 반환.
//!
//! task 가 성공으로 끝나면 요청이 남기라고 한 요소만 그 실행의 것으로 두고 나머지는 풀로 돌려준다.
//! 실행 전에 요소를 받는 일은 [`super::elements`] 가 한다.

use std::time::{Duration, Instant};

use tasty_agent::TaskId;

use super::HostExecutor;
use super::holdings::settle_task_elements;

/// 끝난 task 에 남은 요소를 찾는 간격.
const SWEEP_EVERY: Duration = Duration::from_secs(1);
/// 종결된 뒤 이만큼 지난 task 의 요소만 찾아 정리한다. 그 전에는 종결을 처리하는 쪽이 정리한다.
pub(super) const SWEEP_AFTER_MS: u64 = 5_000;

impl HostExecutor {
    /// 끝난 task 가 쥔 요소를 풀로 돌려준다.
    pub(super) fn settle_elements(&mut self, task_id: &TaskId) {
        self.drop_element_job(task_id);
        let pools = self.ctx.pools.clone();
        let mut workspaces: Vec<u32> = pools
            .held_by_tasks(None)
            .into_iter()
            .filter(|h| &h.task_id == task_id)
            .map(|h| h.workspace_id)
            .collect();
        workspaces.dedup();
        for ws in workspaces {
            let id = task_id.clone();
            let settled = self
                .ctx
                .settling(&[(ws, task_id.as_str())], move |mem, ops| {
                    settle_task_elements(mem, ops, ws, &id, false)
                });
            if let Err(e) = settled {
                tracing::warn!(
                    "agent task {task_id}: pool elements not settled now, a later sweep settles them: {e}"
                );
            }
        }
    }

    /// 끝났거나 지워진 task 에 남은 요소를 찾아 정리한다. 종결을 처리하는 쪽이 놓친 것이
    /// 대상이다.
    pub(super) fn sweep_elements(&mut self) {
        if self.next_sweep.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.next_sweep = Some(Instant::now() + SWEEP_EVERY);
        let pools = self.ctx.pools.clone();
        let owned = self.owned_runs();
        let mut tasks: Vec<(u32, String)> = pools
            .held_by_tasks(None)
            .into_iter()
            .filter(|h| !owned.contains(&h.task_id) && !self.element_jobs.contains_key(&h.task_id))
            .map(|h| (h.workspace_id, h.task_id))
            .collect();
        tasks.dedup();
        for (ws, id) in tasks {
            let task_id = id.clone();
            let hub = self.ctx.task_waker_hub.clone();
            let settled = self.ctx.settling(&[(ws, id.as_str())], move |mem, ops| {
                // 이 점검은 모든 workspace 의 배정을 본다. 다른 executor 가 시작하는 중이거나 handle 을 아직
                // 저장하지 못한 회차는 저장소와 저장된 handle 만으로는 끝난 것처럼 보일 수 있다(취소가 저장됐고
                // 프로세스 종료는 확인되지 않은 경우). 시작 표시는 executor 를 가리지 않으므로 그것으로 가린다.
                if hub.is_starting(ws, &task_id) {
                    return Ok(());
                }
                settle_task_elements(mem, ops, ws, &task_id, true)
            });
            if let Err(e) = settled {
                tracing::debug!("agent task {id}: pool elements not swept: {e}");
            }
        }
    }

    pub(super) fn release_resources(&mut self, task_id: &TaskId) {
        // 풀 요소뿐 아니라 예산 예약·저장된 handle도 정리한다. 프로세스와 reduce 셸은 이미
        // 끝났다(release_permit).
        self.run_procs.remove(task_id);
        self.confirmed_ends.remove(task_id);
        self.close_finished_session(task_id);
        self.late.forget(task_id);
        if self.held_turns.remove(task_id) {
            self.ctx.agent_turns.release(task_id);
        }
        self.gate_waits.remove(task_id);
        self.settle_elements(task_id);
        self.release_holdings(task_id);
    }

    /// 예산 예약을 돌려주고, 돌려준 뒤에만 handle 을 지운다. 저장하지 못하면 handle 을 남긴다. 다음
    /// tick([`Self::retry_releases`])이 다시 돌려주고, 그 전에 러너가 끝나면 남은 handle 을 보는 정리가
    /// 돌려준다. 이미 다시 돌려줄 차례를 기다리는 task 는 그때까지 시도하지 않는다.
    fn release_holdings(&mut self, task_id: &TaskId) {
        if self.release_due.contains(task_id) {
            return;
        }
        self.release_budget(task_id, false);
        if !self.release_due.contains(task_id) && self.results_let_go(task_id, false) {
            self.evict_handle(task_id, false);
        }
    }

    /// 앞 tick 에 저장하지 못한 예약 반환을 한 번씩 다시 한다. 새로 놓는 것보다 먼저 불러야 같은 tick 에
    /// 두 번 시도하지 않는다.
    pub(crate) fn retry_releases(&mut self) {
        for task_id in std::mem::take(&mut self.release_due) {
            // 앞 tick 에 task 의 상태를 읽지 못해 남긴 요소도 다시 정리한다.
            self.settle_elements(&task_id);
            self.release_budget(&task_id, true);
            // 또 돌려주지 못했으면 `owe` 가 다시 넣어 둔다.
            if !self.release_due.contains(&task_id) && self.results_let_go(&task_id, true) {
                self.evict_handle(&task_id, true);
                if !self.release_due.contains(&task_id) {
                    tracing::info!(
                        "agent task {task_id}: holdings settled after an earlier failure"
                    );
                }
            }
        }
    }

    /// 돌려주지 못한 예약이 있는 task 로 둔다. 경고는 처음 실패할 때만 남긴다.
    pub(super) fn owe(
        &mut self,
        task_id: &TaskId,
        late: bool,
        what: &str,
        error: &dyn std::fmt::Display,
    ) {
        if late {
            tracing::debug!("{what} of task {task_id} still not released: {error}");
        } else {
            tracing::warn!(
                "{what} of task {task_id} not released, retried every tick until it is: {error}"
            );
        }
        self.release_due.insert(task_id.clone());
    }
}

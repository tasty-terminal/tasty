//! dispatch 게이트의 마지막 단계: 장비 예산. lease → semaphore → 예산 순이고, 예산이 모자라면
//! 앞의 두 점유를 돌려주고 Deferred 로 둔다. 요구량을 선언하지 않은 task(0)는 이 게이트를 거치지 않는다.
//! 승인은 그 task 자신의 dispatch 시도 안에서만 일어난다([`tasty_agent::budget::judge`]).

use tasty_agent::budget::{self, GateDecision};
use tasty_agent::runner::DispatchOutcome;
use tasty_agent::{Task, TaskId};
use tasty_memory::writer::Blocked;

use super::HostExecutor;
use crate::budget::{task_demand, transact};

impl HostExecutor {
    /// 앞 게이트를 통과한 뒤 예산 게이트를 지난다. 기다리거나 실패하면 lease·permit 을 돌려준다.
    pub(super) fn pass_budget_gate(&mut self, task: &Task) -> Result<(), DispatchOutcome> {
        let outcome = match self.try_acquire_budget(task) {
            Ok(true) => return Ok(()),
            Ok(false) => DispatchOutcome::Deferred,
            Err(e) => DispatchOutcome::PermanentFail(format!("resources: {e}")),
        };
        self.release_semaphore(&task.id);
        self.release_lease(&task.id);
        Err(outcome)
    }

    /// 요구량이 없으면 `Ok(true)`, 승인되면 `Ok(true)`, 기다리면 `Ok(false)`. 선언이 잘못됐거나
    /// 장부를 쓰지 못하면 `Err` 다.
    pub(super) fn try_acquire_budget(&mut self, task: &Task) -> Result<bool, String> {
        let amount = task_demand(task)?;
        if amount.is_zero() {
            return Ok(true);
        }
        let ws = task.workspace_id;
        let task_id = task.id.clone();
        let (runtime, clock) = (self.ctx.budget.clone(), self.holding_clock.clone());
        // 예산 값과 가용 메모리는 writer 본문 안에서 읽는다. 저장 실패로 본문이 다시 돌면 그때 다시 읽는다.
        let result = self.ctx.store(move |mem| {
            let ctx = runtime.snapshot(clock.now_ms()).context();
            transact(mem, |l| {
                budget::runner_request(l, ws, &task_id, amount, &ctx)
            })
        });
        match result {
            Ok(Ok(GateDecision::Granted)) => {
                self.held_budget.insert(task.id.clone(), ws);
                self.budget_release_due.remove(&task.id);
                Ok(true)
            }
            Ok(Ok(GateDecision::Waiting(reasons))) => {
                tracing::debug!(task = %task.id, ?reasons, "agent task waits for the machine budget");
                Ok(false)
            }
            Ok(Err(e)) => Err(e),
            // 접수되지 않았다. 바뀐 것이 없어 다음 tick 에 다시 판정한다.
            Err(Blocked::Refused(_)) => Ok(false),
            Err(blocked @ Blocked::Storage(_)) => Err(blocked.to_string()),
            // 승인됐는지 모른다. 이 task 의 항목을 지운 뒤 다음 tick 에 다시 세운다.
            Err(Blocked::Unknown(_)) => {
                self.held_budget.insert(task.id.clone(), ws);
                self.release_budget(&task.id);
                Ok(false)
            }
        }
    }

    /// 앞 게이트(lease·semaphore)에서 막혔다. 예산 대기 항목이 있으면 연속 실패 수를 센다.
    pub(super) fn note_front_gate_deferred(&self, task: &Task) {
        if task.metadata.get("resources").is_none() {
            return;
        }
        let (ws, id) = (task.workspace_id, task.id.clone());
        let res = self.ctx.with_memory(move |mem| {
            transact(mem, |l| budget::runner_front_gate_deferred(l, ws, &id)).map(|_| ())
        });
        if let Err(e) = res {
            tracing::warn!("budget front gate count for task {} failed: {e}", task.id);
        }
    }

    /// 이 executor 가 승인받은 예약을 반환한다. 풀린 몫으로 기다리던 외부 예약이 판정된다.
    /// 반환이 저장된 뒤에만 기록을 지운다. 저장하지 못하면 기록을 남겨 다음 tick 이 다시 반환한다.
    pub(super) fn release_budget(&mut self, task_id: &TaskId) {
        let Some(&ws) = self.held_budget.get(task_id) else {
            return;
        };
        let id = task_id.clone();
        let (runtime, clock) = (self.ctx.budget.clone(), self.holding_clock.clone());
        let res = self.ctx.with_memory(move |mem| {
            let ctx = runtime.snapshot(clock.now_ms()).context();
            transact(mem, |l| budget::runner_release(l, ws, &id, &ctx)).map(|_| ())
        });
        match res {
            Ok(()) => {
                self.held_budget.remove(task_id);
                self.budget_release_due.remove(task_id);
            }
            Err(e) => {
                tracing::warn!("budget release failed for task {task_id}, retried next tick: {e}");
                self.budget_release_due.insert(task_id.clone());
            }
        }
    }

    /// 앞 tick 에 저장하지 못한 예산 반환을 다시 한다.
    pub(super) fn retry_budget_releases(&mut self) {
        let due: Vec<TaskId> = self.budget_release_due.iter().cloned().collect();
        for task_id in due {
            self.release_budget(&task_id);
        }
    }
}

//! dispatch 게이트의 마지막 단계: 장비 예산. lease → semaphore → 예산 순이고, 예산이 모자라면
//! 앞의 두 점유를 돌려주고 Deferred 로 둔다. 요구량을 선언하지 않은 task(0)는 이 게이트를 거치지 않는다.
//! 승인은 그 task 자신의 dispatch 시도 안에서만 일어난다([`tasty_agent::budget::judge`]).

use tasty_agent::budget::{self, GateDecision};
use tasty_agent::runner::DispatchOutcome;
use tasty_agent::{Task, TaskId};
use tasty_memory::writer::Blocked;

use tasty_agent::TaskStore;
use tasty_agent::budget::{EntryOrigin, EntryState, LedgerStore};
use tasty_memory::HOST_OWNER;

use super::holdings::{BudgetResume, budget_resumes_after_restart};
use super::{HostExecutor, RunnerContext};
use crate::budget::{task_demand, transact};

impl HostExecutor {
    /// 이 executor 가 아직 쥐거나 지켜보는 task: 예산 표지, 저장·넘겨받은 handle, 종료를 기다리는
    /// Run. 그 회차는 끝난 것을 이 executor 가 확인한 뒤 반환하므로 tick 정리가 먼저 반환하지 않는다.
    pub(crate) fn owned_runs(&self) -> std::collections::HashSet<TaskId> {
        self.held_budget
            .keys()
            .chain(self.held_handles.keys())
            .chain(self.stopping_runs.keys())
            .cloned()
            .collect()
    }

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
        // 새 세션을 띄우는 agent task 는 세션이 뜰 때까지 그 종류의 세션 몫을 함께 잡는다. 세션이
        // 떠서 그 surface 의 항목으로 귀속되면 이 몫을 돌려준다.
        let session = match &task.command {
            tasty_agent::TaskCommand::Agent {
                provider,
                session: tasty_agent::task::AgentSession::New { .. },
                ..
            } => self.ctx.budget.session_amount(provider),
            _ => budget::Amount::default(),
        };
        if amount.is_zero() && session.is_zero() {
            return Ok(true);
        }
        let ws = task.workspace_id;
        let task_id = task.id.clone();
        let (runtime, clock) = (self.ctx.budget.clone(), self.holding_clock.clone());
        // 예산 값과 가용 메모리는 writer 본문 안에서 읽는다. 저장 실패로 본문이 다시 돌면 그때 다시 읽는다.
        let result = self.ctx.store(move |mem| {
            let ctx = runtime.snapshot(clock.now_ms()).context();
            transact(mem, |l| {
                // 방금 뜨거나 닫힌 세션을 먼저 반영해 남은 몫을 지금 상태로 판정한다.
                let seq = runtime.apply_sessions(l, &ctx);
                let decision =
                    budget::runner_request_with_session(l, ws, &task_id, amount, session, &ctx);
                (decision, seq)
            })
        });
        let result = result.map(|stored| {
            stored.map(|(decision, seq)| {
                self.ctx.budget.confirm_sessions(seq);
                decision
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

    /// spawn 이 (surface, 세대)로 답했다. 그 세션 항목을 이 task 의 것으로 표시하고 예약에서 세션
    /// 대기분을 돌려준다. 응답에 세대 표지가 없거나 항목이 없으면 대기분만 돌려준다. 저장하지 못하면
    /// 대기분이 회차 종결 때 함께 반환된다(그동안 그 몫이 두 번 잡힌다).
    pub(super) fn attribute_session(
        &self,
        workspace_id: u32,
        task_id: &TaskId,
        surface: u32,
        generation: Option<String>,
    ) {
        let id = task_id.clone();
        let (runtime, clock) = (self.ctx.budget.clone(), self.holding_clock.clone());
        let rt = runtime.clone();
        let res = self.ctx.with_memory(move |mem| {
            let ctx = rt.snapshot(clock.now_ms()).context();
            transact(mem, |l| {
                // 그 세션을 연 알림이 아직 쌓여 있을 수 있다. 먼저 반영해야 항목을 찾는다.
                let seq = rt.apply_sessions(l, &ctx);
                budget::direct::attribute(
                    l,
                    surface,
                    generation.as_deref(),
                    workspace_id,
                    &id,
                    &ctx,
                );
                seq
            })
        });
        match res {
            Ok(seq) => runtime.confirm_sessions(seq),
            Err(e) => tracing::warn!(
                "budget session of task {task_id} (surface {surface}) not attributed: {e}"
            ),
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

    /// 재시작 뒤 복원한 회차가 승인 예약을 쥐고 있으면 이 executor 의 기록으로 넘겨받는다. 그래야
    /// 회차가 끝날 때 `release_resources` 가 반환한다.
    pub(crate) fn adopt_budget(&mut self, workspace_id: u32, task_id: &TaskId) {
        let id = task_id.clone();
        // 저장소를 기다리다 못 읽으면(None) 넘겨받지 않는다. 그 예약은 다음 재시작 대조가 다시 판정한다.
        let granted = self.ctx.with_memory(move |mem| {
            Some(LedgerStore::new(mem, HOST_OWNER).load().is_ok_and(|l| {
                l.entries.iter().any(|e| {
                    e.state == EntryState::Granted
                        && matches!(&e.origin, EntryOrigin::Runner { workspace_id: w, task_id: t, .. }
                            if *w == workspace_id && *t == id)
                })
            }))
        });
        if granted == Some(true) {
            self.held_budget.insert(task_id.clone(), workspace_id);
        }
    }
}

/// runner 시작 때 이 workspace 의 runner 승인 예약을 실제 task·handle 과 맞추고, 부팅이 바뀌었으면 외부
/// 예약을, 주인이 사라진 외부 예약을 반환한다. 판정할 수 없는 항목은 남긴다.
pub(crate) fn reconcile_after_restart(ctx: &RunnerContext, workspace_id: u32) {
    reconcile(ctx, Some(workspace_id));
}

/// 부팅 정리: 장부 전체를 맞춘다. 복원하지 않은 workspace 의 승인 예약도 판정하고, 모든 runner 대기
/// 항목을 멈춤으로 표시한다(그 workspace 의 runner 가 시작하면 지운다).
pub(crate) fn reconcile_on_boot(ctx: &RunnerContext) {
    reconcile(ctx, None);
}

fn reconcile(ctx: &RunnerContext, only: Option<u32>) {
    let runtime = ctx.budget.clone();
    let boot = crate::budget::boot_id();
    let seq = ctx.agent_seq.clone();
    let res = ctx.with_memory(move |mem| {
        let ledger = LedgerStore::new(&mut *mem, HOST_OWNER)
            .load()
            .map_err(|e| e.to_string())?;
        let mut gone = Vec::new();
        for e in &ledger.entries {
            let EntryOrigin::Runner {
                workspace_id,
                task_id,
                ..
            } = &e.origin
            else {
                continue;
            };
            if only.is_some_and(|w| w != *workspace_id) || e.state != EntryState::Granted {
                continue;
            }
            let store = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref());
            let resume = match store.get(*workspace_id, task_id) {
                Ok(Some(task)) => budget_resumes_after_restart(&*mem, *workspace_id, &task),
                Ok(None) => BudgetResume::Return,
                Err(_) => BudgetResume::Unknown,
            };
            if resume == BudgetResume::Return {
                gone.push((*workspace_id, task_id.clone()));
            }
        }
        let ctx = runtime.snapshot(super::clock::now_ms()).context();
        transact(mem, |l| {
            let stopped = if only.is_none() {
                budget::runner_stop_all(l)
            } else {
                0
            };
            let externals = budget::external_boot_check(l, boot.as_deref());
            let dead = budget::sweep(l, &ctx).len();
            for (ws, id) in &gone {
                budget::runner_forget(l, *ws, id);
            }
            budget::settle(l, &ctx, None);
            (gone.len(), externals + dead, stopped)
        })
    });
    let scope = only.map_or_else(|| "boot".to_string(), |w| format!("ws{w}"));
    match res {
        Ok((0, 0, _)) => {}
        Ok((runners, externals, _)) => tracing::info!(
            "budget {scope}: returned {runners} runner and {externals} external reservation(s) after restart"
        ),
        Err(e) => tracing::warn!("budget {scope}: restart reconcile failed: {e}"),
    }
}

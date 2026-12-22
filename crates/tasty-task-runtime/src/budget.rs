//! 장비 예산 장부를 runner 와 IPC 가 함께 쓰는 자리. 장부 규칙은 [`tasty_agent::budget`] 에 있다.
//!
//! 예산 값은 설정(`agent.budget_*`)이 정하고 App 이 바뀔 때마다 넣는다. 장부 쓰기는 memory writer
//! 순서 안에서 한 번에 읽고 판정하고 쓴다.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use tasty_agent::budget::{
    self, Budget, Context, Ledger, LedgerStore, PressureReading, SystemProbe,
};
use tasty_memory::{HOST_OWNER, MemoryStorage};

mod boot;
mod memory;
pub(crate) mod sessions;
#[cfg(test)]
#[path = "budget/tests/sessions_tests.rs"]
mod sessions_tests;
mod usage;
pub(crate) use boot::boot_id;
pub use memory::SystemMemory;
pub use usage::{SessionUsage, session_averages};

/// 이 장비의 메모리를 잰다. 시험은 가짜 값을 넣는다.
pub trait MemoryProbe: Send + Sync {
    fn read(&self) -> PressureReading;
}

/// 잴 수단이 없는 장비.
pub struct Unmeasured;

impl MemoryProbe for Unmeasured {
    fn read(&self) -> PressureReading {
        PressureReading::Unmeasured
    }
}

/// 설정의 예산과 메모리 측정기. runner 와 IPC 처리가 같은 값을 본다.
pub struct BudgetRuntime {
    budget: Mutex<Budget>,
    /// 이 머신이 정의한 이름 붙인 한도.
    limits: Mutex<budget::Limits>,
    probe: Mutex<Arc<dyn MemoryProbe>>,
    sessions: Mutex<sessions::Sessions>,
}

impl Default for BudgetRuntime {
    fn default() -> Self {
        Self {
            budget: Mutex::new(Budget::default()),
            limits: Mutex::default(),
            probe: Mutex::new(Arc::new(Unmeasured)),
            sessions: Mutex::default(),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl BudgetRuntime {
    pub fn budget(&self) -> Budget {
        *lock(&self.budget)
    }

    /// 설정이 바뀌면 App 이 새 예산을 넣는다. 이미 승인된 예약은 그대로 둔다.
    pub fn set_budget(&self, budget: Budget) {
        *lock(&self.budget) = budget;
    }

    /// 이 머신이 정의한 이름 붙인 한도(이름 → 전체 양).
    pub fn limits(&self) -> budget::Limits {
        lock(&self.limits).clone()
    }

    /// 설정이 바뀌면 App 이 새 정의를 넣는다. 이미 승인된 항목은 그대로 둔다.
    pub fn set_limits(&self, limits: budget::Limits) {
        *lock(&self.limits) = limits;
    }

    pub fn set_probe(&self, probe: Arc<dyn MemoryProbe>) {
        *lock(&self.probe) = probe;
    }

    /// 예산이 있을 때만 메모리를 잰다(예산이 없으면 압박 보류도 없다).
    pub fn pressure(&self, budget: Budget) -> PressureReading {
        if budget.is_unlimited() {
            return PressureReading::Unmeasured;
        }
        let probe = lock(&self.probe).clone();
        probe.read()
    }

    /// 화면이 읽는 장부 조회 모양. 예산이 없으면 대기 사유가 생기지 않아 읽지 않는다. 장부를 읽지 못하면
    /// `None` 이라 부르는 쪽은 사유 없이 그린다(그래프 읽기를 실패시키지 않는다).
    pub fn ledger_view(
        &self,
        mem: &mut dyn MemoryStorage,
        now_ms: u64,
    ) -> Option<budget::LedgerView> {
        if self.budget().is_unlimited() {
            return None;
        }
        let ledger = LedgerStore::new(mem, HOST_OWNER).load().ok()?;
        Some(budget::view(&ledger, &self.snapshot(now_ms).context()))
    }

    /// 장부 한 번의 쓰기에 실을 바깥 값.
    pub(crate) fn snapshot(&self, now_ms: u64) -> Snapshot {
        let budget = self.budget();
        Snapshot {
            budget,
            now_ms,
            pressure: self.pressure(budget),
        }
    }
}

/// writer 로 넘기는 판정 입력(복사 가능).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Snapshot {
    pub budget: Budget,
    pub now_ms: u64,
    pub pressure: PressureReading,
}

impl Snapshot {
    pub(crate) fn context(&self) -> Context<'static> {
        Context {
            budget: self.budget,
            now_ms: self.now_ms,
            pressure: self.pressure,
            probe: &SystemProbe,
        }
    }
}

/// 장부를 읽어 바꾸고 쓴다. 저장소 오류는 문자열로 돌려준다.
pub(crate) fn transact<R>(
    mem: &mut dyn MemoryStorage,
    f: impl FnOnce(&mut Ledger) -> R,
) -> Result<R, String> {
    LedgerStore::new(mem, HOST_OWNER)
        .transact(f)
        .map_err(|e| e.to_string())
}

/// task metadata 가 적은 이름 붙인 한도의 사용량. 선언이 없으면 비어 있다.
pub(crate) fn task_limits(task: &tasty_agent::Task) -> Result<budget::Limits, String> {
    match task.metadata.get("resources") {
        None | Some(serde_json::Value::Null) => Ok(budget::Limits::new()),
        Some(v) => budget::units::parse_limits(v),
    }
}

/// task metadata 의 요구량. 선언이 없으면 0 이다.
pub(crate) fn task_demand(task: &tasty_agent::Task) -> Result<budget::Amount, String> {
    match task.metadata.get("resources") {
        None | Some(serde_json::Value::Null) => Ok(budget::Amount::default()),
        Some(v) => budget::units::parse_request(v),
    }
}

impl crate::TaskService {
    /// 설정 예산과 메모리 측정기. App 과 시험이 값을 넣는다.
    pub fn budget(&self) -> &Arc<BudgetRuntime> {
        &self.budget_runtime
    }
}

/// runner 가 이 workspace 에서 돌기 시작했거나 멈췄다. 멈춘 동안 그 대기 항목은 순서·보호에서 빠진다.
pub(crate) fn runner_presence(
    ctx: &crate::runner_host::RunnerContext,
    workspace_id: u32,
    stopped: bool,
) {
    let res = ctx.with_memory(move |mem| {
        transact(mem, |l| {
            budget::runner_set_stopped(l, workspace_id, stopped)
        })
        .map(|_| ())
    });
    if let Err(e) = res {
        tracing::warn!("budget runner presence for ws{workspace_id} not recorded: {e}");
    }
}

/// 그 task 의 저장 handle 이 없는가(읽지 못하면 아니다).
fn no_handle(mem: &dyn MemoryStorage, workspace_id: u32, task_id: &str) -> bool {
    let key = crate::runner_host::handle_key(task_id);
    matches!(
        mem.get(&tasty_memory::Scope::Workspace(workspace_id), &key),
        Ok(None)
    )
}

/// 예산 장부 정리 간격.
const PRUNE_INTERVAL_MS: u64 = 5_000;

/// runner tick 마다 부른다. 간격이 지났으면 [`prune_waiting`] 하고 다음 시각을 적은 뒤 `true` 다.
/// `owned` 는 그때 executor 가 아직 쥐거나 지켜보는 task 다.
pub(crate) fn prune_waiting_due(
    ctx: &crate::runner_host::RunnerContext,
    workspace_id: u32,
    now_ms: u64,
    next_at: &mut u64,
    owned: &dyn Fn() -> HashSet<String>,
) -> bool {
    if now_ms < *next_at {
        return false;
    }
    prune_waiting(ctx, workspace_id, owned());
    *next_at = now_ms + PRUNE_INTERVAL_MS;
    true
}

/// runner tick 의 정리. 이 workspace 의 대기 항목 가운데 task 가 Ready 가 아니게 된 것(취소·상태
/// 변경·삭제)을 지우고, 승인 항목 가운데 task 가 끝났거나 지워진 것을 반환한다(반환 저장이 실패해
/// 남은 몫). 반환은 그 회차의 종료를 확인한 뒤에만 한다: executor 가 그 task 를 쥐거나 지켜보지
/// 않고(`owned` 밖) 저장 handle 도 없어야 한다. task·handle 을 읽지 못하면 남긴다.
pub(crate) fn prune_waiting(
    ctx: &crate::runner_host::RunnerContext,
    workspace_id: u32,
    owned: HashSet<String>,
) {
    let seq = ctx.agent_seq.clone();
    let runtime = ctx.budget.clone();
    let res = ctx.with_memory(move |mem| {
        let ledger = LedgerStore::new(&mut *mem, HOST_OWNER)
            .load()
            .map_err(|e| e.to_string())?;
        let mut gone = HashSet::new();
        let mut ended = Vec::new();
        for e in &ledger.entries {
            let budget::EntryOrigin::Runner {
                workspace_id: w,
                task_id,
                ..
            } = &e.origin
            else {
                continue;
            };
            if *w != workspace_id {
                continue;
            }
            let store = tasty_agent::TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref());
            let task = store.get(workspace_id, task_id);
            match e.state {
                budget::EntryState::Waiting => match task {
                    Ok(Some(t)) if t.state == tasty_agent::TaskState::Ready => {}
                    Ok(_) => {
                        gone.insert(task_id.clone());
                    }
                    Err(_) => {}
                },
                budget::EntryState::Granted => match task {
                    Ok(Some(t)) if !t.state.is_terminal() => {}
                    Ok(_)
                        if !owned.contains(task_id) && no_handle(&*mem, workspace_id, task_id) =>
                    {
                        ended.push(task_id.clone())
                    }
                    _ => {}
                },
            }
        }
        if gone.is_empty() && ended.is_empty() {
            return Ok(0);
        }
        let ctx = runtime.snapshot(crate::runner_host::now_ms()).context();
        transact(mem, |l| {
            let pruned = budget::runner_prune_waiting(l, workspace_id, &|id| !gone.contains(id));
            for id in &ended {
                budget::runner_forget(l, workspace_id, id);
            }
            if !ended.is_empty() {
                budget::settle(l, &ctx, None);
            }
            pruned + ended.len()
        })
    });
    if let Err(e) = res {
        tracing::warn!("budget waiting entries of ws{workspace_id} not pruned: {e}");
    }
}

/// Single-task node admission shares the runner's reservation key. When the runner
/// sees the task it adopts this grant instead of accounting for the demand twice.
pub(crate) fn admit_remote(
    mem: &mut dyn MemoryStorage,
    plan: &tasty_agent::task::WorkflowPlan,
    runtime: &BudgetRuntime,
    now: u64,
) -> Result<bool, tasty_agent::AgentError> {
    let Some(task) = plan.tasks().find(|t| {
        matches!(
            t.metadata["workflow_admission"].as_str(),
            Some("try" | "queue")
        )
    }) else {
        return Ok(true);
    };
    if plan.tasks().count() != 1 {
        return Err(tasty_agent::AgentError::InvalidArgument(
            "placement requires a single independent task".into(),
        ));
    }
    let amount = task_demand(task).map_err(tasty_agent::AgentError::InvalidArgument)?;
    let session = match &task.command {
        tasty_agent::TaskCommand::Agent {
            provider,
            session: tasty_agent::task::AgentSession::New { .. },
            ..
        } => runtime.session_amount(provider),
        _ => budget::Amount::default(),
    };
    let limits = task_limits(task).map_err(tasty_agent::AgentError::InvalidArgument)?;
    let defined = runtime.limits();
    // 이 머신이 정의하지 않은 한도를 쓰는 task 는 받지 않는다. 맡기는 쪽은 한도 정의를 보고 이 머신을
    // 후보에서 뺀다.
    if let Some(reason) = budget::limits_never_fit(&defined, &limits) {
        tracing::info!("workflow admission declined: {reason}");
        return Ok(false);
    }
    let demand = budget::RunnerDemand {
        amount,
        session,
        limits,
    };
    if demand.is_zero() {
        return Ok(true);
    }
    let ctx = runtime.snapshot(now).context();
    LedgerStore::new(mem, HOST_OWNER).transact(|ledger| {
        runtime.apply_sessions(ledger, &ctx);
        budget::set_limits(ledger, &defined);
        matches!(
            budget::runner_request_for(ledger, plan.workspace_id, &task.id, demand, &ctx),
            budget::GateDecision::Granted
        ) || task.metadata["workflow_admission"] == "queue"
    })
}

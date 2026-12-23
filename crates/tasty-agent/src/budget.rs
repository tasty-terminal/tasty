//! 장비 예산 장부 — 한 Tasty 인스턴스가 이 장비의 CPU·메모리 예산을 대기열 요청에 나눠 준다.
//!
//! 장부 항목은 둘이다. 대기열 요청(runner task 의 dispatch, 외부 CI 예약)은 예산이 모자라면
//! 기다리고, 바로 뜬 사용량(직접 띄운 세션)은 기다리지 않고 남은 예산 계산에만 들어간다.
//! 예산이 없으면(기본) 대기열 요청도 바로 승인된다. 판정 규칙은 [`judge`], 단위는 [`units`],
//! 메모리 압박 보류 문턱은 [`pressure`] 에 있다.
//!
//! 영속: instance memory(scope Global)의 `tasty.budget.entry.<id>` 항목과 판정 상태
//! `tasty.budget.state`. 한 번의 장부 쓰기는 원자 묶음 하나다([`LedgerStore::transact`]).
//! 규칙과 운영은 `docs/dev-guide/agent-runner.md` "장비 예산".

pub mod direct;
pub mod instances;
pub mod judge;
pub mod pressure;
pub mod task_wait;
pub mod units;

#[cfg(test)]
#[path = "budget/tests/direct_tests.rs"]
mod direct_tests;
#[cfg(test)]
#[path = "budget/tests/judge_tests.rs"]
mod judge_tests;
#[cfg(test)]
#[path = "budget/tests/ops_tests.rs"]
mod ops_tests;
#[cfg(test)]
#[path = "budget/tests/units_tests.rs"]
mod units_tests;

use serde::{Deserialize, Serialize};
use tasty_memory::{BatchMode, ListOpts, MemoryStorage, MemoryValue, PutOpts, Scope, WriteOp};

pub use judge::{JudgeInput, Judgement, PROTECT_AFTER_MS, WaitReason};
pub use pressure::{PressureReading, PressureStatus};
pub use task_wait::{HeldFor, TaskWait, TaskWaitWhy, task_waits};
pub use units::{Amount, Budget, Limits, Rounding};

use crate::{AgentError, Result};

pub const ENTRY_KEY_PREFIX: &str = "tasty.budget.entry.";
pub const STATE_KEY: &str = "tasty.budget.state";

/// `--wait` 로 기다리는 외부 예약은 마지막 heartbeat 에서 이만큼 지나면 지운다.
pub const HEARTBEAT_TIMEOUT_MS: u64 = 30_000;

/// 항목의 출처.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryOrigin {
    /// runner task 회차의 요구량. 그 task 의 dispatch 시도에서만 승인된다.
    Runner {
        workspace_id: u32,
        task_id: String,
        /// 앞 게이트(자원 풀)에서 연달아 막힌 횟수. 예산 게이트에 이르면 0 이다.
        #[serde(default)]
        front_gate_failures: u32,
        /// 그 workspace 의 runner 가 멈춰 순서·보호 계산에서 빠졌다.
        #[serde(default)]
        runner_stopped: bool,
        /// 항목의 양 가운데 새 세션이 뜨기를 기다리며 잡아 둔 세션 몫. 세션이 떠서 그 surface 의
        /// 항목으로 귀속되면 이만큼 반환한다([`direct::attribute`]).
        #[serde(default, skip_serializing_if = "Amount::is_zero")]
        session_share: Amount,
    },
    /// Tasty 밖 프로세스의 예약(`agent.budget_reserve`).
    External {
        holder: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner_pid: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner_start: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_at: Option<u64>,
        /// `--wait` 로 기다리는 동안의 마지막 heartbeat 시각. 승인 뒤에는 보지 않는다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heartbeat_at: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_key: Option<String>,
    },
    /// 대기열을 거치지 않고 바로 뜬 세션의 사용량. 승인 판정 없이 늘 잡혀 있다.
    /// 키는 (surface, 생성 세대)다. 그 surface 가 없어질 때 빠진다.
    Direct {
        surface_id: u32,
        /// `<런타임 epoch>:<PTY 세대>`. 같은 surface id 의 다른 연결과 가른다.
        generation: String,
        /// 세션 종류(provider namespace). 사용량 값을 고른 기준이다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_kind: Option<String>,
        /// 이 세션을 띄운 runner task. 직접 띄운 세션이면 없다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<SessionOwner>,
    },
}

/// 세션 항목을 띄운 runner task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionOwner {
    pub workspace_id: u32,
    pub task_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryState {
    Waiting,
    Granted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub amount: Amount,
    /// 이름 붙인 한도에서 쓰는 양. 승인된 동안 그 이름의 남은 양에서 빠진다.
    #[serde(default, skip_serializing_if = "Limits::is_empty")]
    pub limits: Limits,
    pub state: EntryState,
    /// 처음 장부에 선 시각. 순서와 보호 시간의 기준이다.
    pub first_waiting_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_at: Option<u64>,
    #[serde(flatten)]
    pub origin: EntryOrigin,
}

/// 판정 사이에 이어지는 상태.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected: Option<String>,
    #[serde(default)]
    pub pressure_hold: bool,
    #[serde(default)]
    pub next_seq: u64,
    /// 외부 예약을 적은 부팅. 부팅이 바뀌면 외부 예약을 모두 반환한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_id: Option<String>,
    /// 이 머신이 정의한 이름 붙인 한도(이름 → 전체 양). 설정에서 읽어 판정 전에 적는다
    /// ([`set_limits`]).
    #[serde(default, skip_serializing_if = "Limits::is_empty")]
    pub limits: Limits,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ledger {
    pub entries: Vec<Entry>,
    pub state: LedgerState,
}

impl Ledger {
    fn next_id(&mut self, prefix: &str) -> String {
        self.state.next_seq += 1;
        format!("{prefix}{}", self.state.next_seq)
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn remove_where(&mut self, mut f: impl FnMut(&Entry) -> bool) -> Vec<Entry> {
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| f(e));
        self.entries = keep;
        if let Some(p) = &self.state.protected
            && gone.iter().any(|e| &e.id == p)
        {
            self.state.protected = None;
        }
        gone
    }

    fn runner_index(&self, workspace_id: u32, task_id: &str) -> Option<usize> {
        self.entries.iter().position(|e| {
            matches!(&e.origin, EntryOrigin::Runner { workspace_id: w, task_id: t, .. }
                if *w == workspace_id && t == task_id)
        })
    }
}

/// 외부 예약 주인의 생존을 묻는다. 시험은 가짜를 넣는다.
pub trait OwnerProbe {
    /// 등록 때 잡은 PID·시작 시각이 지금도 같은 프로세스인가. 판정할 수 없으면 `None`.
    fn same_process(&self, pid: u32, start: Option<u64>) -> Option<bool>;
}

/// 실제 프로세스를 보는 판정. 시작 시각을 읽지 못하면(권한·읽기 실패) 판정할 수 없다고 답해
/// 예약을 남긴다. 프로세스가 없을 때만 끝났다고 본다.
pub struct SystemProbe;

impl OwnerProbe for SystemProbe {
    fn same_process(&self, pid: u32, start: Option<u64>) -> Option<bool> {
        crate::platform::process_start::same_process_checked(pid, start)
    }
}

/// 한 번의 장부 쓰기에 쓰는 바깥 값.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub budget: Budget,
    pub now_ms: u64,
    pub pressure: PressureReading,
    pub probe: &'a dyn OwnerProbe,
}

impl Context<'_> {
    fn input<'b>(&self, requester: Option<&'b str>) -> JudgeInput<'b> {
        JudgeInput {
            budget: self.budget,
            now_ms: self.now_ms,
            pressure: self.pressure,
            requester,
        }
    }
}

/// 외부 예약의 주인이 사라졌거나 기한이 지났거나 기다리던 CLI 의 heartbeat 가 끊긴 항목을 지운다.
/// 생존을 판정할 수 없는 항목은 남긴다.
pub fn sweep(ledger: &mut Ledger, ctx: &Context<'_>) -> Vec<Entry> {
    let now = ctx.now_ms;
    ledger.remove_where(|e| match &e.origin {
        EntryOrigin::External {
            owner_pid,
            owner_start,
            expires_at,
            heartbeat_at,
            ..
        } => {
            expires_at.is_some_and(|t| now >= t)
                || (e.state == EntryState::Waiting
                    && heartbeat_at.is_some_and(|h| now.saturating_sub(h) > HEARTBEAT_TIMEOUT_MS))
                || owner_pid
                    .is_some_and(|pid| ctx.probe.same_process(pid, *owner_start) == Some(false))
        }
        _ => false,
    })
}

/// 판정해 반영하고 결과를 돌려준다. 판정 전에 늘 [`sweep`] 으로 주인이 사라졌거나 기한이 지난
/// 외부 항목을 지운다. 승인 후보는 이 판정 시각에 살아 있는 항목뿐이다.
pub fn settle(ledger: &mut Ledger, ctx: &Context<'_>, requester: Option<&str>) -> Judgement {
    sweep(ledger, ctx);
    let j = judge::judge(ledger, ctx.input(requester));
    judge::apply(ledger, &j, ctx.now_ms);
    j
}

/// runner 게이트의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision {
    Granted,
    Waiting(Vec<WaitReason>),
}

/// runner task 가 dispatch 시도에서 예산 게이트에 이르렀다. 항목이 없으면 새로 세우고,
/// 이 시도 안에서 승인할 수 있으면 예약으로 바꾼다.
pub fn runner_request(
    ledger: &mut Ledger,
    workspace_id: u32,
    task_id: &str,
    amount: Amount,
    ctx: &Context<'_>,
) -> GateDecision {
    runner_request_with_session(
        ledger,
        workspace_id,
        task_id,
        amount,
        Amount::default(),
        ctx,
    )
}

/// [`runner_request`] 에 새 세션의 대기분을 더한다. 항목의 양은 `amount + session` 이고, 세션이
/// 떠서 귀속되면 `session` 만큼 반환한다([`direct::attribute`]).
pub fn runner_request_with_session(
    ledger: &mut Ledger,
    workspace_id: u32,
    task_id: &str,
    amount: Amount,
    session: Amount,
    ctx: &Context<'_>,
) -> GateDecision {
    let demand = RunnerDemand {
        amount,
        session,
        limits: Limits::new(),
    };
    runner_request_for(ledger, workspace_id, task_id, demand, ctx)
}

/// runner task 하나가 요구하는 것: CPU·메모리, 새 세션의 대기분, 이름 붙인 한도.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunnerDemand {
    pub amount: Amount,
    pub session: Amount,
    pub limits: Limits,
}

impl RunnerDemand {
    /// 승인될 때 잡는 CPU·메모리: 요구량과 새 세션의 대기분을 더한 것. 다른 머신에 "지금 받을 수 있는가"를 답할
    /// 때도 이 양으로 판정한다.
    pub fn held(&self) -> Amount {
        Amount {
            cpu_millis: self
                .amount
                .cpu_millis
                .saturating_add(self.session.cpu_millis),
            memory_mib: self
                .amount
                .memory_mib
                .saturating_add(self.session.memory_mib),
        }
    }

    pub fn is_zero(&self) -> bool {
        self.amount.is_zero() && self.session.is_zero() && self.limits.is_empty()
    }
}

/// 요구한 이름 붙인 한도 가운데 이 머신이 받을 수 없는 것의 이유. 정의하지 않은 이름과 전체 양보다 큰
/// 요구는 기다려도 받을 수 없다.
pub fn limits_never_fit(defined: &Limits, wanted: &Limits) -> Option<String> {
    wanted
        .iter()
        .find_map(|(name, amount)| match defined.get(name) {
            None => Some(format!("limit '{name}' is not defined on this machine")),
            Some(total) if amount > total => Some(format!(
                "limit '{name}' is {total} on this machine and the task asks for {amount}"
            )),
            Some(_) => None,
        })
}

/// 이 머신이 정의한 이름 붙인 한도를 장부에 적는다. 이미 승인된 항목은 그대로 둔다.
pub fn set_limits(ledger: &mut Ledger, defined: &Limits) {
    if &ledger.state.limits != defined {
        ledger.state.limits = defined.clone();
    }
}

/// [`runner_request_with_session`] 에 이름 붙인 한도를 더한다.
pub fn runner_request_for(
    ledger: &mut Ledger,
    workspace_id: u32,
    task_id: &str,
    demand: RunnerDemand,
    ctx: &Context<'_>,
) -> GateDecision {
    let amount = demand.held();
    let RunnerDemand {
        session, limits, ..
    } = demand;
    let idx = match ledger.runner_index(workspace_id, task_id) {
        Some(i) => i,
        None => {
            let id = ledger.next_id("r");
            ledger.entries.push(Entry {
                id,
                amount,
                limits: Limits::new(),
                state: EntryState::Waiting,
                first_waiting_at: ctx.now_ms,
                granted_at: None,
                origin: EntryOrigin::Runner {
                    workspace_id,
                    task_id: task_id.to_string(),
                    front_gate_failures: 0,
                    runner_stopped: false,
                    session_share: Amount::default(),
                },
            });
            ledger.entries.len() - 1
        }
    };
    let entry = &mut ledger.entries[idx];
    if entry.state == EntryState::Granted {
        return GateDecision::Granted;
    }
    entry.amount = amount;
    entry.limits = limits;
    if let EntryOrigin::Runner {
        front_gate_failures,
        runner_stopped,
        session_share,
        ..
    } = &mut entry.origin
    {
        *front_gate_failures = 0;
        *runner_stopped = false;
        *session_share = session;
    }
    let id = entry.id.clone();
    let j = settle(ledger, ctx, Some(&id));
    if j.granted.contains(&id) {
        GateDecision::Granted
    } else {
        GateDecision::Waiting(j.waiting.get(&id).cloned().unwrap_or_default())
    }
}

/// runner task 의 dispatch 시도가 앞 게이트에서 막혔다. 대기 항목이 있으면 연속 실패 수를 센다.
pub fn runner_front_gate_deferred(ledger: &mut Ledger, workspace_id: u32, task_id: &str) -> bool {
    let Some(idx) = ledger.runner_index(workspace_id, task_id) else {
        return false;
    };
    match &mut ledger.entries[idx] {
        Entry {
            state: EntryState::Waiting,
            origin:
                EntryOrigin::Runner {
                    front_gate_failures,
                    ..
                },
            ..
        } => {
            *front_gate_failures = front_gate_failures.saturating_add(1);
            true
        }
        _ => false,
    }
}

/// runner task 의 항목(대기·예약)을 지우고, 풀린 몫으로 기다리던 외부 예약을 판정한다.
pub fn runner_release(
    ledger: &mut Ledger,
    workspace_id: u32,
    task_id: &str,
    ctx: &Context<'_>,
) -> bool {
    let gone = ledger.remove_where(|e| {
        matches!(&e.origin, EntryOrigin::Runner { workspace_id: w, task_id: t, .. }
            if *w == workspace_id && t == task_id)
    });
    if !gone.is_empty() {
        settle(ledger, ctx, None);
    }
    !gone.is_empty()
}

/// 승인받은 runner task 가 다른 조건(풀 요소)을 채우지 못해 실행하지 못했다. 예약을 대기 항목으로
/// 되돌리고(최초 대기 시각은 그대로) 앞 게이트 실패로 센 뒤, 풀린 몫으로 기다리던 요청을 판정한다.
pub fn runner_yield(
    ledger: &mut Ledger,
    workspace_id: u32,
    task_id: &str,
    ctx: &Context<'_>,
) -> bool {
    let Some(idx) = ledger.runner_index(workspace_id, task_id) else {
        return false;
    };
    let entry = &mut ledger.entries[idx];
    if entry.state != EntryState::Granted {
        return false;
    }
    entry.state = EntryState::Waiting;
    entry.granted_at = None;
    if let EntryOrigin::Runner {
        front_gate_failures,
        ..
    } = &mut entry.origin
    {
        *front_gate_failures = front_gate_failures.saturating_add(1);
    }
    settle(ledger, ctx, None);
    true
}

/// runner task 의 항목을 판정 없이 지운다. 판정 입력이 없는 정리 경로(재시작·runner 없는 취소 뒤
/// 점유 반환)가 쓴다. 풀린 몫은 다음 판정이 나눈다.
pub fn runner_forget(ledger: &mut Ledger, workspace_id: u32, task_id: &str) -> bool {
    !ledger
        .remove_where(|e| {
            matches!(&e.origin, EntryOrigin::Runner { workspace_id: w, task_id: t, .. }
                if *w == workspace_id && t == task_id)
        })
        .is_empty()
}

/// runner tick 의 정리: 그 workspace 의 대기 항목 가운데 task 가 더 이상 Ready 가 아닌 것을 지운다.
pub fn runner_prune_waiting(
    ledger: &mut Ledger,
    workspace_id: u32,
    still_ready: &dyn Fn(&str) -> bool,
) -> usize {
    ledger
        .remove_where(|e| {
            e.state == EntryState::Waiting
                && matches!(&e.origin, EntryOrigin::Runner { workspace_id: w, task_id, .. }
                    if *w == workspace_id && !still_ready(task_id))
        })
        .len()
}

/// 그 workspace 의 runner 가 멈췄거나 다시 시작했다. 멈춘 동안 그 대기 항목은 순서·보호에서 빠진다.
pub fn runner_set_stopped(ledger: &mut Ledger, workspace_id: u32, stopped: bool) -> usize {
    let mut n = 0;
    for e in &mut ledger.entries {
        if let EntryOrigin::Runner {
            workspace_id: w,
            runner_stopped,
            ..
        } = &mut e.origin
            && *w == workspace_id
            && e.state == EntryState::Waiting
            && *runner_stopped != stopped
        {
            *runner_stopped = stopped;
            n += 1;
        }
    }
    if stopped
        && let Some(p) = ledger.state.protected.clone()
        && ledger.get(&p).is_some_and(|e| {
            matches!(e.origin, EntryOrigin::Runner { workspace_id: w, .. } if w == workspace_id)
        })
    {
        ledger.state.protected = None;
    }
    n
}

/// 부팅 정리: 모든 workspace 의 runner 대기 항목을 멈춤으로 표시한다. 그 workspace 의 runner 가
/// 다시 시작하면 [`runner_set_stopped`] 로 지운다. runner 항목이 보호 대상이면 보호를 푼다.
pub fn runner_stop_all(ledger: &mut Ledger) -> usize {
    let mut n = 0;
    for e in &mut ledger.entries {
        if let EntryOrigin::Runner { runner_stopped, .. } = &mut e.origin
            && e.state == EntryState::Waiting
            && !*runner_stopped
        {
            *runner_stopped = true;
            n += 1;
        }
    }
    if let Some(p) = ledger.state.protected.clone()
        && ledger
            .get(&p)
            .is_some_and(|e| matches!(e.origin, EntryOrigin::Runner { .. }))
    {
        ledger.state.protected = None;
    }
    n
}

/// 외부 예약 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReserveRequest {
    pub amount: Amount,
    pub holder: String,
    pub owner_pid: Option<u32>,
    pub owner_start: Option<u64>,
    pub ttl_ms: Option<u64>,
    /// 기다리는 CLI 가 heartbeat 로 주인 노릇을 한다.
    pub wait: bool,
    pub request_key: Option<String>,
}

/// 외부 예약 등록의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveOutcome {
    /// 항목을 세웠거나(같은 `request_key` 면) 기존 항목을 찾았다.
    Entry(String),
    /// `wait` 인데 예산 전체보다 커서 항목을 남기지 않았다.
    NoCandidate,
}

pub fn external_reserve(
    ledger: &mut Ledger,
    req: ReserveRequest,
    ctx: &Context<'_>,
) -> ReserveOutcome {
    sweep(ledger, ctx);
    if let Some(key) = &req.request_key
        && let Some(e) = ledger.entries.iter().find(
            |e| matches!(&e.origin, EntryOrigin::External { request_key: Some(k), .. } if k == key),
        )
    {
        return ReserveOutcome::Entry(e.id.clone());
    }
    if req.wait && ctx.budget.exceeded_by(req.amount) {
        return ReserveOutcome::NoCandidate;
    }
    let id = ledger.next_id("b");
    ledger.entries.push(Entry {
        id: id.clone(),
        amount: req.amount,
        limits: Default::default(),
        state: EntryState::Waiting,
        first_waiting_at: ctx.now_ms,
        granted_at: None,
        origin: EntryOrigin::External {
            holder: req.holder,
            owner_pid: req.owner_pid,
            owner_start: req.owner_start,
            expires_at: req.ttl_ms.map(|t| ctx.now_ms.saturating_add(t)),
            heartbeat_at: req.wait.then_some(ctx.now_ms),
            request_key: req.request_key,
        },
    });
    settle(ledger, ctx, None);
    ReserveOutcome::Entry(id)
}

/// 외부 예약을 조회한다. 먼저 기한·heartbeat 가 지난 항목을 지우고, `heartbeat` 면 남은 대기
/// 항목의 heartbeat 를 새로 적는다. 이미 끊긴 항목을 heartbeat 가 되살리지 않는다.
pub fn external_touch(ledger: &mut Ledger, id: &str, heartbeat: bool, ctx: &Context<'_>) {
    sweep(ledger, ctx);
    if heartbeat
        && let Some(e) = ledger.entries.iter_mut().find(|e| e.id == id)
        && e.state == EntryState::Waiting
        && let EntryOrigin::External { heartbeat_at, .. } = &mut e.origin
    {
        *heartbeat_at = Some(ctx.now_ms);
    }
    settle(ledger, ctx, None);
}

/// 외부 예약을 반환한다. 예약 id 로만 받고, 이미 반환된 id 는 아무것도 하지 않는다.
pub fn external_release(ledger: &mut Ledger, id: &str, ctx: &Context<'_>) -> bool {
    let gone =
        ledger.remove_where(|e| e.id == id && matches!(e.origin, EntryOrigin::External { .. }));
    settle(ledger, ctx, None);
    !gone.is_empty()
}

/// 부팅이 바뀌었으면 외부 예약을 모두 반환한다(재부팅을 넘어 산 주인은 없다).
pub fn external_boot_check(ledger: &mut Ledger, boot_id: Option<&str>) -> usize {
    let Some(boot) = boot_id else {
        return 0;
    };
    if ledger.state.boot_id.as_deref() == Some(boot) {
        return 0;
    }
    let had_boot = ledger.state.boot_id.is_some();
    ledger.state.boot_id = Some(boot.to_string());
    if !had_boot {
        return 0;
    }
    ledger
        .remove_where(|e| matches!(e.origin, EntryOrigin::External { .. }))
        .len()
}

/// 항목 하나의 조회 모양.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryView {
    #[serde(flatten)]
    pub entry: Entry,
    pub cpu: String,
    pub memory: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<WaitReason>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protected: bool,
}

/// 장부 전체의 조회 모양.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerView {
    pub budget: Budget,
    pub used: Amount,
    pub direct: Amount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure: Option<PressureStatus>,
    /// 이름 붙인 한도마다 전체 양과 승인된 항목이 쓰는 양.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub limits: std::collections::BTreeMap<String, LimitView>,
    pub entries: Vec<EntryView>,
}

/// 이름 붙인 한도 하나의 조회 모양.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitView {
    pub total: u32,
    pub used: u32,
}

/// 정의된 이름 붙인 한도마다 승인된 항목이 쓰는 양을 센다.
fn limit_views(ledger: &Ledger) -> std::collections::BTreeMap<String, LimitView> {
    let mut views: std::collections::BTreeMap<String, LimitView> = ledger
        .state
        .limits
        .iter()
        .map(|(name, total)| {
            let view = LimitView {
                total: *total,
                used: 0,
            };
            (name.clone(), view)
        })
        .collect();
    let granted = ledger
        .entries
        .iter()
        .filter(|e| e.state == EntryState::Granted);
    for (name, amount) in granted.flat_map(|e| e.limits.iter()) {
        if let Some(view) = views.get_mut(name) {
            view.used = view.used.saturating_add(*amount);
        }
    }
    views
}

fn clamp(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// 반영하지 않은 판정으로 사유를 붙여 조회 모양을 만든다. 장부는 바꾸지 않으며, 다음 쓰기가 지울
/// 항목(주인이 끝났거나 기한이 지난 외부 예약)은 빼고 보인다.
pub fn view(ledger: &Ledger, ctx: &Context<'_>) -> LedgerView {
    let mut swept = ledger.clone();
    sweep(&mut swept, ctx);
    let ledger = &swept;
    let j = judge::judge(ledger, ctx.input(None));
    let (queue, direct) = judge::usage(ledger);
    let mut entries: Vec<EntryView> = ledger.entries.iter().map(|e| entry_view(e, &j)).collect();
    entries.sort_by(|a, b| {
        (a.entry.first_waiting_at, &a.entry.id).cmp(&(b.entry.first_waiting_at, &b.entry.id))
    });
    LedgerView {
        budget: ctx.budget,
        used: Amount {
            cpu_millis: clamp(queue.cpu),
            memory_mib: clamp(queue.mem),
        },
        direct: Amount {
            cpu_millis: clamp(direct.cpu),
            memory_mib: clamp(direct.mem),
        },
        pressure: j.pressure_status,
        limits: limit_views(ledger),
        entries,
    }
}

pub fn entry_view(e: &Entry, j: &Judgement) -> EntryView {
    EntryView {
        entry: e.clone(),
        cpu: units::format_cpu(e.amount.cpu_millis),
        memory: units::format_memory(e.amount.memory_mib),
        reasons: j.waiting.get(&e.id).cloned().unwrap_or_default(),
        protected: j.protected.as_deref() == Some(e.id.as_str()),
    }
}

/// 장부를 instance memory 에서 읽고 쓴다.
pub struct LedgerStore<'a> {
    mem: &'a mut dyn MemoryStorage,
    owner: String,
}

fn entry_key(id: &str) -> Result<String> {
    crate::component_key(ENTRY_KEY_PREFIX, "budget entry id", id)
}

fn json_value<T: serde::de::DeserializeOwned>(value: MemoryValue, what: &str) -> Result<T> {
    match value {
        MemoryValue::Json(v) => Ok(serde_json::from_value(v)?),
        _ => Err(AgentError::InvalidArgument(format!("{what} is not json"))),
    }
}

impl<'a> LedgerStore<'a> {
    pub fn new(mem: &'a mut dyn MemoryStorage, owner: impl Into<String>) -> Self {
        Self {
            mem,
            owner: owner.into(),
        }
    }

    pub fn load(&self) -> Result<Ledger> {
        let opts = ListOpts {
            prefix: Some(ENTRY_KEY_PREFIX.to_string()),
            ..ListOpts::default()
        };
        let mut entries = Vec::new();
        for e in self.mem.list(&Scope::Global, &opts)? {
            entries.push(json_value::<Entry>(e.value, &e.key)?);
        }
        let state = match self.mem.get(&Scope::Global, STATE_KEY)? {
            Some(e) => json_value(e.value, STATE_KEY)?,
            None => LedgerState::default(),
        };
        Ok(Ledger { entries, state })
    }

    /// 바뀐 항목만 원자 묶음 하나로 쓴다. 거절이든 저장 실패든 아무것도 남지 않는다.
    fn commit(&mut self, before: &Ledger, after: &Ledger) -> Result<()> {
        let mut ops = Vec::new();
        for e in &after.entries {
            if before.get(&e.id) != Some(e) {
                ops.push(WriteOp::Put {
                    owner: self.owner.clone(),
                    scope: Scope::Global,
                    key: entry_key(&e.id)?,
                    value: MemoryValue::Json(serde_json::to_value(e)?),
                    opts: PutOpts::default(),
                });
            }
        }
        for e in &before.entries {
            if after.get(&e.id).is_none() {
                ops.push(WriteOp::Delete {
                    owner: self.owner.clone(),
                    scope: Scope::Global,
                    key: entry_key(&e.id)?,
                    cas: None,
                });
            }
        }
        if before.state != after.state {
            ops.push(WriteOp::Put {
                owner: self.owner.clone(),
                scope: Scope::Global,
                key: STATE_KEY.to_string(),
                value: MemoryValue::Json(serde_json::to_value(&after.state)?),
                opts: PutOpts::default(),
            });
        }
        if ops.is_empty() {
            return Ok(());
        }
        let results = self
            .mem
            .write_batch(BatchMode::Atomic, &ops)
            .map_err(|f| AgentError::Memory(f.error))?;
        for r in results {
            r?;
        }
        Ok(())
    }

    /// 장부를 읽어 `f` 로 바꾸고 바뀐 만큼 한 번에 쓴다.
    pub fn transact<R>(&mut self, f: impl FnOnce(&mut Ledger) -> R) -> Result<R> {
        let before = self.load()?;
        let mut after = before.clone();
        let out = f(&mut after);
        self.commit(&before, &after)?;
        Ok(out)
    }
}

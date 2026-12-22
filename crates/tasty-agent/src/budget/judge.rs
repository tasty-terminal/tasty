//! 장부 한 번의 승인 판정. 순수 함수이며 저장은 호출자가 한다.
//!
//! 한 번의 판정은 (1) 보호 대상의 자격 재확인과 해제 (2) 보호 대상 승인 시도 (3) 나머지를
//! 최초 대기 시각 순으로 훑으며 남은 몫에 드는 요청 승인(앞 요청이 안 들어가도 뒤의 작은 요청은
//! 들어가면 승인한다)을 이 순서로 한다. runner task 의 대기 항목은 그 task 자신의 dispatch
//! 시도(`requester`)에서만 승인된다. 다른 판정에서는 순서와 보호 몫 계산에 쓰이고, 남은 몫에
//! 드는 runner 항목은 자기 몫을 남겨 두어 뒤 요청이 그 몫을 먼저 가져가지 못한다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::pressure::{self, PressureReading, PressureStatus};
use super::units::{Amount, Budget, Limits};
use super::{Entry, EntryOrigin, EntryState, Ledger};

/// 대기 시간이 이보다 길면 보호 대상이 될 수 있다(T5, 16분).
pub const PROTECT_AFTER_MS: u64 = 960_000;

/// runner 항목이 앞 게이트(자원 풀)에서 연달아 막힌 횟수가 이 값에 이르면 보호를 잃는다.
pub const FRONT_GATE_LOSS: u32 = 2;

/// 대기 사유. 한 요청에 여럿이 함께 붙을 수 있다(CPU·메모리 모두 부족 등).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum WaitReason {
    InsufficientCpu,
    InsufficientMemory,
    /// 보호 대상에게 모으는 몫 때문에 기다린다.
    ProtectedFor {
        request: String,
    },
    /// 예산 전체보다 커서 지금 예산으로는 승인될 수 없다.
    NoCandidate,
    /// 실제 가용 메모리가 진입선 아래라 새 승인을 보류한다.
    MemoryPressure,
    /// 보호 대상인데 바로 뜬 사용량 때문에 보호 몫을 잡을 수 없어 보호를 잠시 멈췄다.
    BlockedByDirect,
    /// 이름 붙인 한도의 남은 양이 모자란다.
    InsufficientLimit {
        name: String,
    },
    /// 이 머신이 정의하지 않은 이름이거나 전체 양보다 큰 요구라 지금 정의로는 승인될 수 없다.
    UndefinedLimit {
        name: String,
    },
}

/// 판정에 쓰는 바깥 값.
#[derive(Debug, Clone, Copy)]
pub struct JudgeInput<'a> {
    pub budget: Budget,
    pub now_ms: u64,
    pub pressure: PressureReading,
    /// 이번 판정을 부른 runner 항목 id. runner 항목은 자기 시도에서만 승인된다.
    pub requester: Option<&'a str>,
}

/// 판정 결과. [`apply`] 가 장부에 반영한다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judgement {
    pub granted: Vec<String>,
    pub protected: Option<String>,
    pub pressure_hold: bool,
    /// 예산이 없으면 `None`(압박을 판정하지 않는다).
    pub pressure_status: Option<PressureStatus>,
    /// 승인되지 않은 대기 항목의 사유.
    pub waiting: BTreeMap<String, Vec<WaitReason>>,
}

/// 축마다 u64 로 더한 사용량.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    pub cpu: u64,
    pub mem: u64,
}

impl Usage {
    fn add(&mut self, a: Amount) {
        self.cpu += u64::from(a.cpu_millis);
        self.mem += u64::from(a.memory_mib);
    }
}

/// 제한 있는 축의 남은 몫(음수면 0). 제한 없는 축은 `None`.
#[derive(Debug, Clone, Copy)]
struct Room {
    cpu: Option<u64>,
    mem: Option<u64>,
}

impl Room {
    fn from(budget: Budget, used: Usage) -> Self {
        Self {
            cpu: budget
                .cpu_millis
                .map(|b| u64::from(b).saturating_sub(used.cpu)),
            mem: budget
                .memory_mib
                .map(|b| u64::from(b).saturating_sub(used.mem)),
        }
    }

    fn short(&self, a: Amount) -> (bool, bool) {
        (
            self.cpu.is_some_and(|r| u64::from(a.cpu_millis) > r),
            self.mem.is_some_and(|r| u64::from(a.memory_mib) > r),
        )
    }

    fn fits(&self, a: Amount) -> bool {
        self.short(a) == (false, false)
    }

    fn take(&mut self, a: Amount) {
        if let Some(r) = self.cpu.as_mut() {
            *r = r.saturating_sub(u64::from(a.cpu_millis));
        }
        if let Some(r) = self.mem.as_mut() {
            *r = r.saturating_sub(u64::from(a.memory_mib));
        }
    }
}

/// 이름 붙인 한도마다 남은 양. 정의한 전체 양에서 승인된 항목이 쓰는 양을 뺀 것이다.
struct LimitRoom<'a> {
    defined: &'a Limits,
    used: BTreeMap<&'a str, u64>,
}

impl<'a> LimitRoom<'a> {
    fn from(ledger: &'a Ledger) -> Self {
        let mut room = Self {
            defined: &ledger.state.limits,
            used: BTreeMap::new(),
        };
        for e in &ledger.entries {
            if !is_direct(e) && e.state == EntryState::Granted {
                room.take(e);
            }
        }
        room
    }

    fn take(&mut self, e: &'a Entry) {
        for (name, amount) in &e.limits {
            *self.used.entry(name.as_str()).or_default() += u64::from(*amount);
        }
    }

    /// 이 항목이 지금 들어가지 못하는 이유. 비어 있으면 들어간다.
    fn short(&self, e: &Entry) -> Vec<WaitReason> {
        let mut reasons = Vec::new();
        for (name, amount) in &e.limits {
            let used = self.used.get(name.as_str()).copied().unwrap_or(0);
            match self.defined.get(name) {
                Some(total) if amount <= total => {
                    if used + u64::from(*amount) > u64::from(*total) {
                        reasons.push(WaitReason::InsufficientLimit { name: name.clone() });
                    }
                }
                _ => reasons.push(WaitReason::UndefinedLimit { name: name.clone() }),
            }
        }
        reasons
    }
}

fn is_direct(e: &Entry) -> bool {
    matches!(e.origin, EntryOrigin::Direct { .. })
}

fn runner_fields(e: &Entry) -> Option<(u32, bool)> {
    match e.origin {
        EntryOrigin::Runner {
            front_gate_failures,
            runner_stopped,
            ..
        } => Some((front_gate_failures, runner_stopped)),
        _ => None,
    }
}

/// 승인 합과 바로 뜬 사용량 합(축마다).
pub(crate) fn usage(ledger: &Ledger) -> (Usage, Usage) {
    let (mut queue, mut direct) = (Usage::default(), Usage::default());
    for e in &ledger.entries {
        if is_direct(e) {
            direct.add(e.amount);
        } else if e.state == EntryState::Granted {
            queue.add(e.amount);
        }
    }
    (queue, direct)
}

/// 보호 자격. `retain` 이면 이미 보호 대상인 항목이 계속 쥘 수 있는지를 본다.
fn protectable(e: &Entry, input: &JudgeInput<'_>, retain: bool) -> bool {
    if e.state != EntryState::Waiting || e.amount.is_zero() || input.budget.exceeded_by(e.amount) {
        return false;
    }
    if let Some((k, stopped)) = runner_fields(e) {
        let limit = if retain { FRONT_GATE_LOSS } else { 1 };
        if stopped || k >= limit {
            return false;
        }
    }
    retain || input.now_ms.saturating_sub(e.first_waiting_at) > PROTECT_AFTER_MS
}

/// 이 판정에서 승인할 수 있는 항목인가(runner 항목은 자기 시도에서만).
fn may_grant(e: &Entry, input: &JudgeInput<'_>) -> bool {
    match runner_fields(e) {
        Some((_, stopped)) => !stopped && input.requester == Some(e.id.as_str()),
        None => true,
    }
}

/// 예산이 없을 때의 판정: 이름 붙인 한도에 들어가는 요청을 최초 대기 시각 순으로 승인한다.
fn judge_limits_only<'a>(
    waiting: &[&'a Entry],
    mut limits: LimitRoom<'a>,
    input: &JudgeInput<'_>,
    out: &mut Judgement,
) {
    for e in waiting {
        let reasons = limits.short(e);
        if !reasons.is_empty() {
            out.waiting.insert(e.id.clone(), reasons);
        } else if may_grant(e, input) {
            out.granted.push(e.id.clone());
            limits.take(e);
        } else if runner_fields(e).is_some_and(|(k, _)| k == 0) {
            // 자기 시도에서 승인받을 runner 항목의 몫은 남겨 둔다.
            limits.take(e);
        }
    }
}

/// 장부 한 번의 판정.
pub fn judge(ledger: &Ledger, input: JudgeInput<'_>) -> Judgement {
    let mut out = Judgement::default();
    let mut waiting: Vec<&Entry> = ledger
        .entries
        .iter()
        .filter(|e| !is_direct(e) && e.state == EntryState::Waiting)
        .filter(|e| runner_fields(e).is_none_or(|(_, stopped)| !stopped))
        .collect();
    waiting.sort_by(|a, b| {
        (a.first_waiting_at, a.id.as_str()).cmp(&(b.first_waiting_at, b.id.as_str()))
    });

    let mut limits = LimitRoom::from(ledger);

    // 예산이 없으면 CPU·메모리 요구량과 상관없이 승인한다(압박 판정도 없다). 이름 붙인 한도만 본다.
    if input.budget.is_unlimited() {
        judge_limits_only(&waiting, limits, &input, &mut out);
        return out;
    }

    let (hold, status) = pressure::next(input.pressure, ledger.state.pressure_hold);
    out.pressure_hold = hold;
    out.pressure_status = Some(status);

    let (queue, direct) = usage(ledger);
    let mut used = queue;
    used.cpu += direct.cpu;
    used.mem += direct.mem;
    let mut room = Room::from(input.budget, used);

    // (1) 보호 대상: 지금 대상이 자격을 지키면 그대로, 아니면 자격 있는 가장 오래된 요청.
    let current = ledger
        .state
        .protected
        .as_deref()
        .and_then(|id| waiting.iter().find(|e| e.id == id))
        .filter(|e| protectable(e, &input, true));
    let protected = current.or_else(|| waiting.iter().find(|e| protectable(e, &input, false)));
    // 진행 보장: 보호 몫은 "예산 − 바로 뜬 사용량" 안에서만 잡는다. 승인된 요청이 모두 끝나도
    // 들어갈 수 없으면 보호를 잠시 멈추고 일반 순서로 승인한다.
    let cap = Room::from(input.budget, direct);
    let mut share: Option<&Entry> = None;
    if let Some(p) = protected {
        out.protected = Some(p.id.clone());
        if cap.fits(p.amount) {
            share = Some(p);
        }
    }

    // (2) 보호 대상 승인 시도: 자기 몫을 빼지 않은 실제 잔여에 들어가면 승인한다.
    let mut granted_protected = false;
    if let Some(p) = share
        && !hold
        && may_grant(p, &input)
        && room.fits(p.amount)
        && limits.short(p).is_empty()
    {
        room.take(p.amount);
        limits.take(p);
        out.granted.push(p.id.clone());
        granted_protected = true;
        out.protected = None;
    }
    let reserve = share.filter(|_| !granted_protected).map(|p| p.amount);

    // (3) 나머지: 최초 대기 시각 순, 들어가면 승인(추월).
    for e in &waiting {
        if out.granted.iter().any(|g| g == &e.id) {
            continue;
        }
        let mut reasons = Vec::new();
        if e.amount.is_zero() && e.limits.is_empty() {
            if may_grant(e, &input) {
                out.granted.push(e.id.clone());
            }
            continue;
        }
        if input.budget.exceeded_by(e.amount) {
            out.waiting
                .insert(e.id.clone(), vec![WaitReason::NoCandidate]);
            continue;
        }
        let is_share = share.is_some_and(|p| p.id == e.id);
        let mut avail = room;
        if let Some(r) = reserve.filter(|_| !is_share) {
            avail.take(r);
        }
        let (cpu_short, mem_short) = avail.short(e.amount);
        if hold {
            reasons.push(WaitReason::MemoryPressure);
        }
        if protected.is_some_and(|p| p.id == e.id) && share.is_none() {
            reasons.push(WaitReason::BlockedByDirect);
        }
        if cpu_short || mem_short {
            let (raw_cpu, raw_mem) = room.short(e.amount);
            if raw_cpu {
                reasons.push(WaitReason::InsufficientCpu);
            }
            if raw_mem {
                reasons.push(WaitReason::InsufficientMemory);
            }
            if !raw_cpu
                && !raw_mem
                && let Some(p) = share
            {
                reasons.push(WaitReason::ProtectedFor {
                    request: p.id.clone(),
                });
            }
        }
        reasons.extend(limits.short(e));
        if reasons.is_empty() && may_grant(e, &input) {
            room.take(e.amount);
            limits.take(e);
            out.granted.push(e.id.clone());
        } else {
            // 남은 몫에 드는 앞선 자격 있는 runner 항목(직전 시도에서 앞 게이트를 통과한 k = 0)은
            // 자기 시도에서 승인받을 몫을 남겨 둔다. 다른 판정에서 뒤 요청이 그 몫을 먼저 가져가지
            // 않게 한다(최초 대기 시각 순). 보호 대상의 몫은 `reserve` 로 이미 뺐다.
            if reasons.is_empty() && !is_share && runner_fields(e).is_some_and(|(k, _)| k == 0) {
                room.take(e.amount);
                limits.take(e);
            }
            out.waiting.insert(e.id.clone(), reasons);
        }
    }
    out
}

/// 판정을 장부에 반영한다. 승인한 항목을 `Granted` 로 바꾸고 보호 대상·압박 보류를 적는다.
pub fn apply(ledger: &mut Ledger, j: &Judgement, now_ms: u64) {
    for e in &mut ledger.entries {
        if j.granted.iter().any(|g| g == &e.id) {
            e.state = EntryState::Granted;
            e.granted_at = Some(now_ms);
        }
    }
    ledger.state.protected = j.protected.clone();
    ledger.state.pressure_hold = j.pressure_hold;
}

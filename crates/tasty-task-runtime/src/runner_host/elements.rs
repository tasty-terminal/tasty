//! 실행 전에 task 의 조건(풀 요소·이름 붙인 한도·예산)을 한꺼번에 차지한다.
//!
//! 요소는 task 의 요소 입력 필드에 이어진다([`crate::pool::Owner::Task`]). 앞 task 의 요소와 터미널이 받아 둔
//! 요소는 이미 배정된 것의 주인을 바꾸는 연결이라 먼저 잇는다. 풀에서 새로 받는 요소(`take`)는 예산과 이름
//! 붙인 한도를 승인받은 그 dispatch 시도에서만 받고, 받지 못하면 승인받은 예약을 대기로 되돌린다. 그래서
//! 기다리는 task 는 한쪽만 차지한 채로 있지 않다. 다른 요청이 그 풀을 읽는 중이면 예약을 승인받지 않고 다음
//! tick 에 다시 본다. 예약을 쥔 채로는 어느 풀에서도 다른 요청의 차례를 기다리지 않는다. 차례를 얻지 못한 것은
//! 빈 요소가 없는 것이 아니므로 바로 실패하는 정책(`"fail"`)의 task 도 실패시키지 않고 미룬다. 기다리는 시간을
//! 정한 정책(`wait_ms`)은 그 시간을 센다. 이 task 의 풀 스크립트가 실제로 도는 동안에는 차지하는 중이라 예약을
//! 유지한다.
//! 끝난 task 의 요소를 넘기고 돌려주는 일은 [`super::acquire`] 가 한다.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tasty_agent::pool::{ElementSource, HeldRef, TakeRequest, UnavailablePolicy};
use tasty_agent::runner::DispatchOutcome;
use tasty_agent::task::binding::{InputBinding, element_inputs};
use tasty_agent::task::task_run::ElementOrigin;
use tasty_agent::{Task, TaskId, TaskState, TaskStore};
use tasty_memory::HOST_OWNER;

use super::HostExecutor;
use super::budget_gate::BudgetGate;
use crate::pool::{AcquireError, Moved, Owner, PoolManager};
use crate::script_exec::ScriptStop;

/// 빈 요소가 없다고 확인한 풀을 스크립트로 다시 읽기까지의 간격. 그 사이 반납이나 문제 표시 해제가 있으면
/// 바로 다시 읽는다.
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// 풀에서 새로 받을 요소 하나: 입력 필드와 요청.
type Wanted = (String, TakeRequest);
/// 받지 못한 풀과 그 이유.
type Refused = (String, AcquireError);
/// 이번 시도에 풀에서 새로 받은 요소: 풀, 요소 id, 주인.
pub(super) type Taken = (String, String, Owner);

static POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 요청 스레드가 결과를 두는 자리.
enum Slot {
    Running,
    Done(Result<Vec<Taken>, Refused>),
    /// 러너가 결과를 가져갔거나 이 요청을 버렸다.
    Left,
}

fn slot(at: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    tasty_utils::poison::recover_mutex(at.lock(), "pool request", &POISON_REPORTED)
}

/// 스크립트를 실행하는 풀에서 요소를 받는 중인 요청. 스크립트는 오래 걸릴 수 있어 러너 스레드 밖에서
/// 실행하고, 러너는 tick 마다 결과가 왔는지만 본다. 러너가 결과를 가져가지 않은 채 이 요청을 버리면(task 가
/// 끝났거나 러너가 사라졌다) 요청을 그만두게 하고, 이미 받은 요소는 풀로 돌려준다.
pub(super) struct ElementJob {
    slot: Arc<Mutex<Slot>>,
    thread: std::thread::JoinHandle<()>,
    pools: PoolManager,
    stop: Arc<ScriptStop>,
    /// 러너가 이 요청의 결과를 마지막으로 물은 tick. 묻지 않게 된 요청은 그만둔다.
    asked_at: u64,
}

/// 요청 스레드에 물은 답.
enum Asked {
    Running,
    Done(Result<Vec<Taken>, Refused>),
    /// 스레드가 결과 없이 끝났다.
    Lost,
}

impl ElementJob {
    fn ask(&self) -> Asked {
        // 끝났는지를 먼저 본다. 결과를 둔 뒤에 끝나므로, 끝났는데 결과가 없으면 결과 없이 끝난 것이다.
        let ended = self.thread.is_finished();
        let mut at = slot(&self.slot);
        match std::mem::replace(&mut *at, Slot::Left) {
            Slot::Done(result) => Asked::Done(result),
            Slot::Running if !ended => {
                *at = Slot::Running;
                Asked::Running
            }
            _ => Asked::Lost,
        }
    }
}

impl Drop for ElementJob {
    fn drop(&mut self) {
        self.stop.cancel();
        let left = std::mem::replace(&mut *slot(&self.slot), Slot::Left);
        if let Slot::Done(Ok(taken)) = left {
            tracing::debug!("a pool request was dropped unread; its new elements go back");
            give_back(&self.pools, taken);
        }
    }
}

/// 빈 요소가 없다는 답을 받은 기억. 풀이 바뀌거나 [`RETRY_AFTER`] 가 지나면 다시 요청한다.
pub(super) struct Unavailable {
    pool: String,
    generation: u64,
    at: Instant,
}

/// 실행 전에 조건을 차지한 결과.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Claim {
    /// 필드마다 요소가 이어졌고 예산과 한도를 승인받았다.
    Ready,
    /// 요소를 받는 중이거나 앞 task 가 아직 끝나지 않았다. 다음 tick 에 다시 본다.
    Pending,
    /// 지금은 차지할 수 없다. task 의 정책에 따라 기다리거나 실패한다.
    Unavailable(Short),
}

/// 모자란 것.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Short {
    /// 그 풀에 빈 요소가 없다.
    Pool(String),
    /// 다른 요청이 그 풀을 읽거나 고르는 중이다.
    Turn(String),
    /// 배정 표 파일을 읽거나 쓰지 못해 요소를 잇지 못한다.
    Store,
    /// 예산이나 이름 붙인 한도가 모자란다.
    Budget,
}

impl std::fmt::Display for Short {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Short::Pool(pool) => write!(f, "a free element of pool '{pool}'"),
            Short::Turn(pool) => write!(f, "pool '{pool}', which another request is reading,"),
            Short::Store => f.write_str("the pool assignment record"),
            Short::Budget => f.write_str("the machine budget"),
        }
    }
}

/// 앞 task 의 요소를 넘겨받으려 한 결과.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Pulled {
    Done,
    /// 앞 task 가 아직 끝나지 않았다.
    NotEnded,
    /// 배정 표 파일에 쓰지 못했다. 요소는 앞 task 에 그대로 있다.
    NotSaved,
}

/// 요소 입력 필드의 출처.
enum Source {
    Take(TakeRequest),
    Held(HeldRef),
    Passed { from: TaskId, slot: String },
}

/// 풀 요소를 받는 입력 필드.
fn element_fields(task: &Task) -> Vec<String> {
    match (&task.run, &task.contract) {
        (Some(run), _) => run.elements.keys().cloned().collect(),
        (None, Some(contract)) => element_inputs(contract)
            .into_iter()
            .map(|(field, _)| field.clone())
            .collect(),
        (None, None) => Vec::new(),
    }
}

/// 받은 것을 풀로 돌려준다.
fn give_back(pools: &PoolManager, taken: Vec<Taken>) {
    for (pool, id, owner) in taken {
        if pools.release(&pool, &id, &owner).is_err() {
            tracing::debug!("pool '{pool}': element '{id}' was already returned");
        }
    }
}

/// 요청한 것을 차례로 모두 받고 받은 것을 돌려준다. 하나라도 받지 못하면 이번에 받은 것을 풀로 돌려준다. 다른
/// 요청이 풀을 읽는 중이면 차례를 기다리지 않는다(예약을 승인받은 채로 부르기 때문이다). 스크립트를 실행하지
/// 않는 풀도 같다: 정의는 받을 때 다시 읽으므로, 그 사이 정의가 바뀌었거나 앞 정의의 스크립트가 아직 차례를
/// 쥐고 있을 수 있다.
///
/// `scripts` 가 거짓이면 풀 스크립트를 실행하지 않는다(러너 스레드에서 부를 때다). 받을 때 읽은 정의가
/// 스크립트를 쓰면 받지 않고 그렇다고 답한다.
fn take_all(
    pools: &PoolManager,
    (workspace_id, task_id): (u32, &str),
    wanted: &[Wanted],
    scripts: bool,
    stop: &Arc<ScriptStop>,
) -> Result<Vec<Taken>, Refused> {
    let mut taken: Vec<Taken> = Vec::new();
    let mut refused = None;
    for (field, request) in wanted {
        let owner = Owner::task(workspace_id, task_id, field);
        let got = pools.acquire_now(&request.take, &owner, request.input.as_ref(), scripts, stop);
        match got {
            Ok(element) => taken.push((request.take.clone(), element.id, owner)),
            Err(e) => {
                refused = Some((request.take.clone(), e));
                break;
            }
        }
    }
    if refused.is_none() && stop.is_cancelled() {
        refused = Some((String::new(), AcquireError::Cancelled));
    }
    let Some(refused) = refused else {
        return Ok(taken);
    };
    give_back(pools, taken);
    Err(refused)
}

/// 그 필드를 채우는 앞 task 의 요소 자리. `pointer` 는 `/<자리>` 다.
fn passed_slot(pointer: &str) -> String {
    pointer
        .strip_prefix('/')
        .unwrap_or(pointer)
        .replace("~1", "/")
        .replace("~0", "~")
}

impl HostExecutor {
    /// task 의 조건을 모두 차지한다. 차지하지 못했으면 이 dispatch 시도의 결과를 돌려준다. 실행하지 못하고
    /// 끝나는 task 는 쥔 것을 모두 돌려준다.
    pub(super) fn claim_resources(&mut self, task: &Task) -> Result<(), DispatchOutcome> {
        let outcome = match self.claim(task) {
            Ok(Claim::Ready) => return Ok(()),
            Ok(Claim::Pending) => DispatchOutcome::Deferred,
            Ok(Claim::Unavailable(short)) => {
                let listed = !matches!(short, Short::Turn(_));
                self.on_unavailable(task, &short.to_string(), listed)
            }
            Err(e) => DispatchOutcome::PermanentFail(e),
        };
        if !matches!(outcome, DispatchOutcome::Deferred) {
            self.release_budget(&task.id, false);
            self.release_elements(task);
        }
        Err(outcome)
    }

    /// 요소 입력 필드마다 요소를 잇고 예산과 한도를 승인받는다. 정의가 잘못됐거나 풀 스크립트가 실패했거나
    /// 넘겨받을 요소가 없으면 `Err` 다. 없어진 표기(`metadata.lease` 등)를 쓴 채 저장돼 있던 task 도 제출 때와
    /// 같은 이유로 `Err` 다.
    pub(super) fn claim(&mut self, task: &Task) -> Result<Claim, String> {
        if let Some(reason) = tasty_agent::pool::removed_gate_reason(&task.metadata) {
            return Err(format!("task {}: {reason}", task.id));
        }
        self.fresh_takes.remove(&task.id);
        let fields = element_fields(task);
        let ws = task.workspace_id;
        if let Some(mut job) = self.element_jobs.remove(&task.id) {
            match job.ask() {
                Asked::Done(Ok(taken)) => {
                    self.fresh_takes.insert(task.id.clone(), taken);
                }
                Asked::Done(Err(refused)) => return self.refused(task, refused),
                Asked::Running => {
                    job.asked_at = self.tick;
                    self.element_jobs.insert(task.id.clone(), job);
                    return Ok(Claim::Pending);
                }
                // 아래에서 새로 요청한다.
                Asked::Lost => {}
            }
        }
        let pools = self.ctx.pools.clone();
        // 배정 표를 읽지 못하는 동안에는 누가 무엇을 쥐었는지 모른다. 이어진 요소가 없다고 보고 넘겨받기를
        // 실패시키거나 새로 받지 않고, 예산도 승인받지 않은 채 읽을 수 있을 때까지 미룬다.
        if !fields.is_empty()
            && let Some(fault) = pools.store_fault()
        {
            tracing::debug!("agent task {}: {fault}", task.id);
            self.note_front_gate_deferred(task);
            return Ok(Claim::Unavailable(Short::Store));
        }
        // 접수가 확보한 요소를 들고 이 workspace 의 계획을 저장하는 중이다. 저장된 task 는 이미 보이지만
        // 요소는 저장된 뒤에 이어진다. 그 전에 스스로 받으려 들면 접수가 쥔 요소를 터미널의 것이 아니라고
        // 실패시키거나 따로 하나를 더 받는다. 접수가 끝난 다음 tick 에 다시 본다. 표지를 이어진 요소보다 먼저
        // 읽는다: 표지가 없다고 본 뒤에 읽은 요소는 접수가 다 이은 뒤의 것이다(task 가 보인다면 표지는 그 전에
        // 섰다). 거꾸로 읽으면 그 사이에 이어진 요소를 놓친다.
        if !fields.is_empty() && pools.admitting(ws) {
            self.note_front_gate_deferred(task);
            return Ok(Claim::Pending);
        }
        let held = if fields.is_empty() {
            Vec::new()
        } else {
            pools.held_by_tasks(Some((ws, &task.id)))
        };
        let missing: Vec<String> = fields
            .into_iter()
            .filter(|field| !held.iter().any(|h| &h.slot == field))
            .collect();
        let pool_error = |e: String| format!("pool: {e}");
        let mut wanted: Vec<Wanted> = Vec::new();
        for (field, source) in self.sources(task, &missing).map_err(pool_error)? {
            let owner = Owner::task(ws, &task.id, &field);
            match source {
                Source::Take(request) => wanted.push((field, request)),
                Source::Held(held) => {
                    match pools.try_take_from_terminal(&held.pool, &held.id, owner) {
                        Moved::Done(_) => {}
                        Moved::NotHeld => {
                            return Err(format!(
                                "pool: input '{field}': element '{}' of pool '{}' is not held by a terminal",
                                held.id, held.pool
                            ));
                        }
                        // 요소는 그 터미널에 그대로 있다. 쓸 수 있게 되면 옮긴다.
                        Moved::NotSaved => {
                            self.note_front_gate_deferred(task);
                            return Ok(Claim::Unavailable(Short::Store));
                        }
                    }
                }
                Source::Passed { from, slot } => {
                    match self
                        .pull_passed(ws, &from, &slot, owner)
                        .map_err(pool_error)?
                    {
                        Pulled::Done => {}
                        Pulled::NotEnded => {
                            self.note_front_gate_deferred(task);
                            return Ok(Claim::Pending);
                        }
                        // 요소는 앞 task 에 그대로 이어져 있다. 쓸 수 있게 되면 넘겨받는다.
                        Pulled::NotSaved => {
                            self.note_front_gate_deferred(task);
                            return Ok(Claim::Unavailable(Short::Store));
                        }
                    }
                }
            }
        }
        // 풀 정의가 없거나 잘못됐으면 기다려도 받을 수 없다. 예산이 모자라 기다리는 것보다 먼저 가린다.
        let mut scripted = false;
        for (_, request) in &wanted {
            scripted |= pools
                .runs_scripts(&request.take)
                .map_err(|e| pool_error(e.to_string()))?;
        }
        // 방금 빈 요소가 없다고 확인한 풀은 바뀐 것이 있을 때까지 다시 묻지 않는다. 예산도 승인받지 않는다.
        if !wanted.is_empty()
            && let Some(seen) = self.unavailable.get(&task.id)
            && seen.at.elapsed() < RETRY_AFTER
            && pools.generation(&seen.pool) == seen.generation
        {
            let pool = seen.pool.clone();
            self.note_front_gate_deferred(task);
            return Ok(Claim::Unavailable(Short::Pool(pool)));
        }
        // 다른 요청이 그 풀을 읽거나 고르는 중이면 예산을 승인받지 않는다.
        if let Some((_, request)) = wanted.iter().find(|(_, r)| pools.turn_taken(&r.take)) {
            let pool = request.take.clone();
            self.note_front_gate_deferred(task);
            return Ok(Claim::Unavailable(Short::Turn(pool)));
        }
        match self
            .budget_gate(task)
            .map_err(|e| format!("resources: {e}"))?
        {
            BudgetGate::Granted => {}
            BudgetGate::Retry => return Ok(Claim::Pending),
            BudgetGate::Waiting => return Ok(Claim::Unavailable(Short::Budget)),
        }
        self.unavailable.remove(&task.id);
        if wanted.is_empty() {
            return Ok(Claim::Ready);
        }
        let stop = Arc::new(ScriptStop::new());
        if !scripted {
            return match take_all(&pools, (ws, &task.id), &wanted, false, &stop) {
                Ok(taken) => {
                    self.fresh_takes.insert(task.id.clone(), taken);
                    Ok(Claim::Ready)
                }
                Err(refused) => self.refused(task, refused),
            };
        }
        let at = Arc::new(Mutex::new(Slot::Running));
        let hub = self.ctx.task_waker_hub.clone();
        let (in_thread, id, to, from) = (stop.clone(), task.id.clone(), at.clone(), pools.clone());
        let spawned = std::thread::Builder::new()
            .name("agent-pool-acquire".into())
            .spawn(move || {
                let taken = take_all(&from, (ws, &id), &wanted, true, &in_thread);
                let mut at = slot(&to);
                if matches!(*at, Slot::Running) {
                    *at = Slot::Done(taken);
                } else if let Ok(taken) = taken {
                    // 러너가 이 요청을 버렸다. 이번에 받은 것을 돌려준다. 넘겨받은 요소는 건드리지 않는다.
                    tracing::debug!("agent task {id} no longer asks; its new elements go back");
                    give_back(&from, taken);
                }
                drop(at);
                hub.wake_runner(ws);
            });
        match spawned {
            Ok(thread) => {
                let job = ElementJob {
                    slot: at,
                    thread,
                    pools,
                    stop,
                    asked_at: self.tick,
                };
                self.element_jobs.insert(task.id.clone(), job);
            }
            Err(e) => {
                tracing::warn!(
                    "agent task {}: pool request thread not started; retrying on a later tick: {e}",
                    task.id
                );
                self.yield_budget(&task.id);
            }
        }
        Ok(Claim::Pending)
    }

    /// 요소를 받지 못했다. 승인받은 예약을 대기로 되돌린다.
    fn refused(&mut self, task: &Task, (pool, error): Refused) -> Result<Claim, String> {
        match error {
            AcquireError::Unavailable | AcquireError::TimedOut => {
                self.yield_budget(&task.id);
                let seen = Unavailable {
                    generation: self.ctx.pools.generation(&pool),
                    pool: pool.clone(),
                    at: Instant::now(),
                };
                self.unavailable.insert(task.id.clone(), seen);
                Ok(Claim::Unavailable(Short::Pool(pool)))
            }
            // 미리 볼 때는 스크립트를 쓰지 않던 풀의 정의가 그 사이 바뀌었다. 러너 스레드에서는 스크립트를
            // 실행하지 않는다. 예약을 되돌리고, 다음 tick 에 바뀐 정의를 보고 요청 스레드에서 받는다.
            AcquireError::Cancelled | AcquireError::Scripted => {
                self.yield_budget(&task.id);
                Ok(Claim::Pending)
            }
            // 그 사이 다른 요청이 풀을 읽기 시작했다. 기다리지 않고 예약을 되돌린다.
            AcquireError::Busy => {
                self.yield_budget(&task.id);
                Ok(Claim::Unavailable(Short::Turn(pool)))
            }
            AcquireError::Store(fault) => {
                tracing::warn!("agent task {}: pool '{pool}': {fault}", task.id);
                self.yield_budget(&task.id);
                let seen = Unavailable {
                    generation: self.ctx.pools.generation(&pool),
                    pool: pool.clone(),
                    at: Instant::now(),
                };
                self.unavailable.insert(task.id.clone(), seen);
                Ok(Claim::Unavailable(Short::Store))
            }
            e => Err(format!("pool: pool '{pool}': {e}")),
        }
    }

    /// 요소가 이어지지 않은 필드의 출처. workflow 입력이 출처인 필드는 그 실행의 입력 값을 읽는다.
    /// 실행 기록은 요청이 출처를 적는다.
    fn sources(&self, task: &Task, missing: &[String]) -> Result<Vec<(String, Source)>, String> {
        if let Some(run) = &task.run {
            let mut sources = Vec::new();
            for field in missing {
                let source = match run.elements.get(field) {
                    None => continue,
                    Some(ElementOrigin::Take(request)) => Source::Take(request.clone()),
                    // 앞 회차가 끝나며 풀로 돌아간 요소다. 지금 터미널이 쥐고 있어도 요청이 준 배정이 아니다.
                    Some(ElementOrigin::Held(held)) if run.retried => {
                        return Err(format!(
                            "input '{field}': element '{}' of pool '{}' was given to the run before \
                             this retry and is not taken again",
                            held.id, held.pool
                        ));
                    }
                    Some(ElementOrigin::Held(held)) => Source::Held(held.clone()),
                    Some(ElementOrigin::Handover { task_run, field }) => Source::Passed {
                        from: task_run.clone(),
                        slot: field.clone(),
                    },
                };
                sources.push((field.clone(), source));
            }
            return Ok(sources);
        }
        let missing: Vec<(&String, &InputBinding)> = task
            .contract
            .as_ref()
            .map(element_inputs)
            .unwrap_or_default()
            .into_iter()
            .filter(|(field, _)| missing.contains(field))
            .collect();
        let reads_inputs = missing
            .iter()
            .any(|(_, b)| matches!(b, InputBinding::FromInput { .. }));
        let inputs = if reads_inputs {
            let (seq, subject) = (self.ctx.agent_seq.clone(), task.clone());
            self.ctx.with_memory(move |mem| {
                let store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
                tasty_agent::task::workflow::run::run_of(&subject)
                    .and_then(|run| store.workflow_run_inputs(subject.workspace_id, run))
            })
        } else {
            None
        };
        let mut sources = Vec::new();
        for (field, binding) in &missing {
            let source = match binding {
                InputBinding::Take { request } => Source::Take(request.clone()),
                InputBinding::FromTask { source, .. } => Source::Passed {
                    from: source.from_task.clone(),
                    slot: passed_slot(&source.pointer),
                },
                InputBinding::FromInput { source, .. } => {
                    let value = inputs
                        .as_ref()
                        .and_then(|inputs| inputs.get(&source.from_input))
                        .ok_or_else(|| {
                            format!(
                                "input '{field}': workflow input '{}' has no value",
                                source.from_input
                            )
                        })?;
                    match ElementSource::from_value(value)
                        .map_err(|e| format!("input '{field}': {e}"))?
                    {
                        ElementSource::Take(request) => Source::Take(request),
                        ElementSource::Held(held) => Source::Held(held),
                    }
                }
                _ => return Err(format!("input '{field}': no pool element source")),
            };
            sources.push(((*field).clone(), source));
        }
        Ok(sources)
    }

    /// 앞 task 가 넘기는 요소를 넘겨받는다.
    pub(super) fn pull_passed(
        &self,
        ws: u32,
        from: &TaskId,
        slot: &str,
        owner: Owner,
    ) -> Result<Pulled, String> {
        let (seq, id) = (self.ctx.agent_seq.clone(), from.clone());
        let source = self
            .ctx
            .with_memory(move |mem| {
                let store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
                match store.task_run(&id)? {
                    Some(run) => Ok(Some(run)),
                    None => store.get(ws, &id),
                }
            })
            .map_err(|e| format!("task {from} not read: {e}"))?;
        let none = || format!("task {from} passed no pool element at '{slot}'");
        let Some(source) = source else {
            return Err(none());
        };
        if !source.state.is_terminal() {
            return Ok(Pulled::NotEnded);
        }
        if source.state != TaskState::Succeeded {
            return Err(none());
        }
        // 실행 기록은 다른 workspace 에서 돈 실행의 요소도 넘겨받는다.
        let ws = source.workspace_id;
        let pools = &self.ctx.pools;
        // 앞 task 의 자리가 비었으면, 그 사이 끝난 task 의 정리(종결 처리나 주기 점검)가 이 필드로 이미 옮긴
        // 것일 수 있다. 미리 읽은 내 자리로 결론을 내리지 않고 지금 이어져 있는지 다시 본다.
        let arrived = |owner: &Owner| {
            if pools.connected(owner) {
                Ok(Pulled::Done)
            } else {
                Err(none())
            }
        };
        let held = pools.held_by_tasks(Some((ws, from)));
        let Some(held) = held.into_iter().find(|h| h.slot == slot) else {
            return arrived(&owner);
        };
        let from_owner = Owner::task(ws, from, slot);
        match pools.try_transfer(&held.pool, &held.element.id, &from_owner, owner.clone()) {
            Moved::Done(_) => Ok(Pulled::Done),
            Moved::NotSaved => Ok(Pulled::NotSaved),
            Moved::NotHeld => arrived(&owner),
        }
    }

    /// 조건을 바로 차지하지 못했다. task 의 정책대로 기다리거나 실패한다. `what` 은 받지 못한 것이다.
    /// `listed` 가 거짓이면 풀의 차례를 얻지 못해 목록을 보지도 못한 것이다. 빈 요소가 없는 것이 아니므로 바로
    /// 실패하는 정책의 task 도 미룬다. 기다리는 시간을 정한 정책은 그 시간을 센다.
    pub(super) fn on_unavailable(
        &mut self,
        task: &Task,
        what: &str,
        listed: bool,
    ) -> DispatchOutcome {
        let policy = match UnavailablePolicy::from_metadata(&task.metadata) {
            Ok(policy) => policy,
            Err(e) => return DispatchOutcome::PermanentFail(e),
        };
        if !listed && policy == UnavailablePolicy::Fail {
            return DispatchOutcome::Deferred;
        }
        let since = *self
            .gate_waits
            .entry(task.id.clone())
            .or_insert_with(Instant::now);
        let waited = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
        if policy.keeps_waiting(waited) {
            return DispatchOutcome::Deferred;
        }
        self.gate_waits.remove(&task.id);
        let limit = match policy {
            UnavailablePolicy::WaitFor(ms) => format!("after waiting {ms} ms"),
            _ => "and the task does not wait".to_string(),
        };
        DispatchOutcome::PermanentFail(format!("{what} is not available {limit}"))
    }

    /// 이 task 가 쥔 요소를 모두 돌려주고 받는 중이던 요청을 그만둔다. 실행하지 못하고 끝나는 task 에 쓴다.
    pub(super) fn release_elements(&mut self, task: &Task) {
        self.drop_element_job(&task.id);
        for (pool, id) in self.ctx.pools.release_task(task.workspace_id, &task.id) {
            tracing::debug!("pool '{pool}': element '{id}' returned by task {}", task.id);
        }
    }

    /// 회차를 시작하지 못했다. 이번 시도에 풀에서 새로 받은 요소를 돌려준다. 넘겨받은 요소와 앞 회차부터
    /// 이어진 요소는 그 task 의 것이라 그대로 둔다.
    pub(super) fn return_fresh_takes(&mut self, task_id: &TaskId) {
        if let Some(taken) = self.fresh_takes.remove(task_id) {
            give_back(&self.ctx.pools, taken);
        }
    }

    pub(super) fn drop_element_job(&mut self, task_id: &TaskId) {
        self.unavailable.remove(task_id);
        self.fresh_takes.remove(task_id);
        // 버려지는 요청은 스스로 그만두고, 이미 받은 요소를 돌려준다.
        self.element_jobs.remove(task_id);
    }

    /// 이번 tick 에 묻지 못한 요청을 물은 것으로 친다. 다른 까닭으로 시작을 미룬 task 의 요청이 버려지지 않게
    /// 한다.
    pub(super) fn keep_element_job(&mut self, task_id: &TaskId) {
        let now = self.tick;
        if let Some(job) = self.element_jobs.get_mut(task_id) {
            job.asked_at = now;
        }
    }

    /// 러너가 더 묻지 않는 요청을 그만둔다. 요청한 뒤 종결됐거나 지워진 task 의 것이다. tick 시작에 부른다.
    pub(super) fn drop_unasked_element_jobs(&mut self) {
        self.tick += 1;
        let now = self.tick;
        let stale: Vec<TaskId> = self
            .element_jobs
            .iter()
            .filter(|(_, job)| job.asked_at + 1 < now)
            .map(|(id, _)| id.clone())
            .collect();
        for task_id in stale {
            self.drop_element_job(&task_id);
            // 요소를 받는 동안 유지하던 예약도 놓는다.
            self.release_budget(&task_id, false);
        }
    }
}

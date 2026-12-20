//! 회차가 얻은 semaphore·lease 를 handle 에 적어 두는 기록과, 재시작 뒤 그 점유를 누가 정리하는가. 부팅 정리·handle 복원·복원한 회차의 확정이 같은 판정을 쓴다.
//!
//! 재시작 뒤에도 Run·후처리 프로세스는 살아 있을 수 있다. 생사를 모르는 동안 같은 자원을 다른
//! task 에 넘기지 않도록, 저장된 handle 로 다시 감시할 회차는 부팅 정리가 점유를 풀지 않는다.
//! 프로세스가 살아 있으면 점유를 유지하고, 끝난 것을 확인한 뒤(저장 결과로 확정하거나 결과
//! 불명) 반환한다.

use serde::Deserialize as _;
use serde_json::{Value, json};
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::task::workflow::placed::RUN_METHOD;
use tasty_agent::{AgentError, LeaseStore, SemaphoreStore, Task, TaskCommand, TaskId};
use tasty_memory::{HOST_OWNER, ListOpts, MemoryStorage, MemoryValue, PutOpts, Scope};

use super::store_keys::{HANDLE_KEY_PREFIX, handle_key};
use super::ttl_renewal::{Holding, holding_ttl};
use super::{HANDLE_ATTEMPT_FIELD, HostExecutor};

/// handle 레코드에 회차가 실제로 얻은 점유를 적는 필드. 종류마다 `{name, holder, acquired_at}` 하나다. metadata
/// 만으로는 `candidates` 풀에서 어느 자원을 얻었는지, 다른 holder 의 점유를 정말 얻었는지 알 수 없다.
const HOLDINGS_FIELD: &str = "holdings";

const KINDS: [Holding; 2] = [Holding::Permit, Holding::Lease];

/// task 가 자기 id 로 쥐는 semaphore 이름. 다른 holder 를 지정한 점유는 handle 의 기록으로만 찾는다.
pub(crate) fn own_semaphore(task: &Task) -> Option<String> {
    own_holding(task, "semaphore", "name")
}

/// task 가 자기 id 로 쥐는 lease 자원. `candidates` 만 지정한 pool 에서 얻은 자원은 handle 의 기록으로만
/// 찾는다.
pub(crate) fn own_lease(task: &Task) -> Option<String> {
    own_holding(task, "lease", "resource")
}

fn own_holding(task: &Task, kind: &str, field: &str) -> Option<String> {
    let meta = task.metadata.get(kind)?.as_object()?;
    let holder = meta.get("holder").and_then(Value::as_str);
    if holder.is_some_and(|h| h != task.id) {
        return None;
    }
    Some(meta.get(field)?.as_str()?.to_string())
}

/// 저장소의 lease 나 permit 하나.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    pub(super) ws: u32,
    pub(super) name: String,
    pub(super) holder: String,
    /// 저장소에 적힌 획득 시각. handle 에 기록이 없는 점유를 넘겨받으면 모른다.
    pub(super) since: Option<u64>,
}

impl Held {
    pub(super) fn new(ws: u32, name: String, holder: String, since: Option<u64>) -> Self {
        Self {
            ws,
            name,
            holder,
            since,
        }
    }

    /// 저장소에서 같은 점유인가. 같은 holder 로 여러 task 가 함께 쥘 수 있다.
    pub(super) fn is_same(&self, other: &Held) -> bool {
        (self.ws, &self.name, &self.holder) == (other.ws, &other.name, &other.holder)
    }

    /// 로그에 적을 이름.
    pub(super) fn describe(&self, kind: Holding) -> String {
        format!("{} '{}' ({})", kind.label(), self.name, self.holder)
    }
}

/// metadata 로 아는, task 가 자기 id 로 쥔 점유. 획득 시각은 모른다.
fn own_held(ws: u32, task: &Task, kind: Holding) -> Option<Held> {
    let name = match kind {
        Holding::Permit => own_semaphore(task),
        Holding::Lease => own_lease(task),
    }?;
    Some(Held::new(ws, name, task.id.clone(), None))
}

/// 회차의 점유: handle 에 적힌 것, 없으면 metadata 로 아는 자기 id 의 것.
fn held_by(ws: u32, task: &Task, handle: &Value, kind: Holding) -> Option<Held> {
    recorded(ws, handle, kind).or_else(|| own_held(ws, task, kind))
}

/// handle 에 적힌 점유.
fn recorded(ws: u32, handle: &Value, kind: Holding) -> Option<Held> {
    let record = handle.get(HOLDINGS_FIELD)?.get(kind.label())?;
    let text = |field: &str| Some(record.get(field)?.as_str()?.to_string());
    let since = record.get("acquired_at").and_then(Value::as_u64);
    Some(Held::new(ws, text("name")?, text("holder")?, since))
}

fn record(handle: &mut Value, kind: Holding, held: &Held) {
    if let Some(fields) = handle.as_object_mut() {
        let holdings = fields.entry(HOLDINGS_FIELD).or_insert_with(|| json!({}));
        holdings[kind.label()] =
            json!({"name": held.name, "holder": held.holder, "acquired_at": held.since});
    }
}

/// 지금 회차의 handle 에 얻은 점유가 적혀 있는가.
pub(crate) fn records_holdings(handle: &Value, task: &Task) -> bool {
    handle.get(HANDLE_ATTEMPT_FIELD).and_then(Value::as_str)
        == task.attempt.as_ref().map(|a| a.id.as_str())
        && handle.get(HOLDINGS_FIELD).is_some()
}

/// 같은 workspace 의 다른 task 가운데 저장된 handle 에 같은 점유를 적은 것.
fn sharing(
    mem: &dyn MemoryStorage,
    task_id: &str,
    kind: Holding,
    held: &Held,
) -> tasty_agent::Result<Vec<(String, Value, Held)>> {
    let opts = ListOpts {
        prefix: Some(HANDLE_KEY_PREFIX.to_string()),
        ..Default::default()
    };
    let mine = handle_key(task_id);
    let entries = mem.list(&Scope::Workspace(held.ws), &opts)?;
    Ok(entries
        .into_iter()
        .filter(|entry| entry.key != mine)
        .filter_map(|entry| match entry.value {
            MemoryValue::Json(value) => {
                let other = recorded(held.ws, &value, kind).filter(|other| other.is_same(held))?;
                Some((entry.key, value, other))
            }
            _ => None,
        })
        .collect())
}

/// handle 을 저장한다. 같은 holder 의 재획득은 저장소의 획득 시각을 바꾸므로, 점유를 함께 쥔 회차들의 기록을
/// 가장 늦은 시각으로 맞춘다. 그러지 않으면 먼저 얻은 회차가 나중에 끝날 때 남의 점유로 보고 풀지 않는다.
pub(super) fn put_handle(
    mem: &mut dyn MemoryStorage,
    ws: u32,
    task_id: &str,
    value: &MemoryValue,
) -> tasty_agent::Result<()> {
    let (scope, opts) = (Scope::Workspace(ws), PutOpts::default());
    let mut value = value.clone();
    if let MemoryValue::Json(handle) = &mut value {
        for kind in KINDS {
            let Some(mut held) = recorded(ws, handle, kind).filter(|h| h.holder != task_id) else {
                continue;
            };
            let others = sharing(mem, task_id, kind, &held)?;
            held.since = others.iter().map(|o| o.2.since).fold(held.since, Ord::max);
            record(handle, kind, &held);
            for (key, mut other, its) in others {
                if its.since != held.since {
                    record(&mut other, kind, &held);
                    mem.put(HOST_OWNER, &scope, &key, &MemoryValue::Json(other), &opts)?;
                }
            }
        }
    }
    mem.put(HOST_OWNER, &scope, &handle_key(task_id), &value, &opts)?;
    Ok(())
}

/// 저장소의 같은 holder 점유의 획득 시각. 점유나 시각이 없으면 `None` 이다.
fn stored_since(
    mem: &mut dyn MemoryStorage,
    kind: Holding,
    held: &Held,
) -> tasty_agent::Result<Option<u64>> {
    Ok(match kind {
        Holding::Permit => {
            let semaphore = SemaphoreStore::new(mem, HOST_OWNER).get(held.ws, &held.name)?;
            let holders = semaphore.map(|s| s.holders).unwrap_or_default();
            let stored = holders.iter().find(|h| h.id == held.holder);
            stored.and_then(|h| h.acquired_at)
        }
        Holding::Lease => LeaseStore::new(mem, HOST_OWNER)
            .get(held.ws, &held.name)?
            .filter(|lease| lease.holder == held.holder)
            .map(|lease| lease.acquired_at),
    })
}

/// 자기가 얻은 뒤에 누가 같은 holder 로 다시 얻었는가. 시각을 모르면 아니라고 본다.
fn taken_again(
    mem: &mut dyn MemoryStorage,
    kind: Holding,
    held: &Held,
) -> tasty_agent::Result<bool> {
    let stored = stored_since(mem, kind, held)?;
    Ok(held.since.zip(stored).is_some_and(|(own, now)| own != now))
}

/// 저장소에서 점유를 푼다. `late` 는 앞에서 저장하지 못한 반환을 다시 하는 것이다. 그때는 자기가 얻은 뒤에
/// 누가 같은 holder 로 다시 얻은 점유를 풀지 않는다.
pub(super) fn release_stored(
    mem: &mut dyn MemoryStorage,
    kind: Holding,
    held: &Held,
    late: bool,
) -> tasty_agent::Result<()> {
    let (ws, name, holder) = (held.ws, &held.name, &held.holder);
    match kind {
        Holding::Permit => {
            let released = taken_again(mem, kind, held).and_then(|again| {
                if late && again {
                    return Ok(());
                }
                let mut store = SemaphoreStore::new(mem, HOST_OWNER);
                store.release(ws, name, holder).map(drop)
            });
            match released {
                // 지워졌거나 레코드를 해석할 수 없는 semaphore 에서는 돌려줄 permit 을 찾을 수 없다.
                Err(AgentError::InvalidArgument(why)) => {
                    tracing::warn!("{} has no permit to return: {why}", held.describe(kind));
                    Ok(())
                }
                released => released,
            }
        }
        Holding::Lease => {
            if late && taken_again(mem, kind, held)? {
                return Ok(());
            }
            let mut store = LeaseStore::new(mem, HOST_OWNER);
            store.release(ws, name, holder).map(drop)
        }
    }
}

/// 머신 네트워크에 배치를 맡긴 task 인가.
pub(super) fn is_placed(task: &Task) -> bool {
    matches!(&task.command, TaskCommand::Custom { ipc_method, .. } if ipc_method == RUN_METHOD)
}

/// 저장된 handle(지금 회차의 것)로 다시 이어 갈 Running task 인가. 본 작업 중이면 Run handle,
/// 후처리 실행을 시작한(`Started`) 회차면 후처리 handle 이다. 후처리를 기다리는(`Pending`, 재시도
/// 대기 포함) 회차는 실행 중인 프로세스가 없지만 예약대로 후처리를 실행하므로 점유를 쥔 채
/// 이어 간다(점유가 없는 같은 단계의 task 와 같다). 그때 저장된 handle 은 직전 본 작업이나
/// 후처리 실행의 것이다. 다른 머신에 맡긴 회차도 이어 간다. 그 실행은 이 호스트가 꺼진 동안에도 돈다.
/// 전처리 중이던 회차는 이어 가지 않지만, 남은 전처리가 끝난 것을 확인한 뒤에 점유를 돌려주도록 여기서는
/// 이어 갈 것으로 본다.
pub(crate) fn handle_resumes(value: &Value, task: &Task) -> bool {
    let attempt = task.attempt.as_ref();
    let phase = attempt
        .and_then(|a| a.postprocess.as_ref())
        .map(|p| p.phase);
    let saved_attempt = value.get(HANDLE_ATTEMPT_FIELD).and_then(Value::as_str);
    let current_attempt = attempt.map(|a| a.id.as_str());
    if saved_attempt != current_attempt {
        return false;
    }
    let preparing = super::run_stop::is_preparing(value);
    match (DispatchHandle::deserialize(value), phase) {
        (Ok(DispatchHandle::AwaitDispatchAnswer { .. }), None) => preparing,
        (Ok(DispatchHandle::ShellProcess { .. }), None) => true,
        (Ok(DispatchHandle::PolledDispatch { poll_method, .. }), None) => poll_method == RUN_METHOD,
        (
            Ok(DispatchHandle::PostprocessProcess { run, .. }),
            Some(PostprocessPhase::Started { run: started, .. }),
        ) => run == started,
        (
            Ok(DispatchHandle::ShellProcess { .. } | DispatchHandle::PostprocessProcess { .. }),
            Some(PostprocessPhase::Pending { .. }),
        ) => true,
        _ => false,
    }
}

/// 재시작 뒤 runner task 의 예산 예약을 어떻게 할지. 프로세스 없이 살아 있는 대기도 유지하고,
/// 판정할 수 없으면 반환하지 않는다(예산을 넘는 쪽보다 대기가 길어지는 쪽이 안전하다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BudgetResume {
    /// 지금 회차의 복원 대상 handle 로 이어 간다.
    Keep,
    /// handle 이 없거나 다른 회차의 것이거나 기한이 지난 대기다.
    Return,
    /// memory 를 읽지 못했거나 종결한 task 의 handle 이 남았다. 다음 복원이나 정리가 다시 판정한다.
    Unknown,
}

/// 예산용 재시작 판정. [`handle_resumes`] 가 인정하는 Run·후처리 handle 에 더해 기한 안의
/// `AwaitExternal`·`PolledDispatch`·`BarrierPoll` 도 복원되므로 유지한다. 기한이 지난
/// `AwaitExternal` 은 복원하지 않고 실패로 확정하므로 반환한다. 종결한 task 라도 handle 이 남았으면
/// 그 프로세스가 끝난 것을 아직 확인하지 못했으므로 판정하지 않는다. handle 은 한 번만 읽는다.
pub(crate) fn budget_resumes_after_restart(
    mem: &dyn MemoryStorage,
    workspace_id: u32,
    task: &Task,
) -> BudgetResume {
    match super::read_handle(mem, workspace_id, &task.id) {
        Err(_) => BudgetResume::Unknown,
        Ok(handle) => budget_judgement(handle.as_ref(), task),
    }
}

/// 읽은 handle 로 하는 예산용 재시작 판정.
pub(crate) fn budget_judgement(handle: Option<&Value>, task: &Task) -> BudgetResume {
    let Some(value) = handle else {
        return BudgetResume::Return;
    };
    if !matches!(task.state, tasty_agent::TaskState::Running) {
        return BudgetResume::Unknown;
    }
    let saved_attempt = value.get(HANDLE_ATTEMPT_FIELD).and_then(Value::as_str);
    if saved_attempt != task.attempt.as_ref().map(|a| a.id.as_str()) {
        return BudgetResume::Return;
    }
    let waits = match DispatchHandle::deserialize(value) {
        Ok(DispatchHandle::AwaitExternal { deadline_ms, .. }) => deadline_ms > super::now_ms(),
        Ok(DispatchHandle::PolledDispatch { .. } | DispatchHandle::BarrierPoll { .. }) => true,
        _ => false,
    };
    if waits || handle_resumes(value, task) {
        BudgetResume::Keep
    } else {
        BudgetResume::Return
    }
}

/// 끝난 것을 확인한 회차의 점유를 저장된 handle 의 기록과 metadata 로 찾아 반환한다. 그 사이 TTL 이 지나 다른
/// holder 가 쥔 자원은 holder 가 달라 건드리지 않는다. 하나가 실패해도 나머지를 반환하고 첫 오류를 돌려준다.
/// handle 을 읽지 못하면 metadata 로 아는 것만 반환하고 그 오류를 돌려준다. 호출자는 그때 다시 반환할
/// 근거(handle·예약)를 남긴다. 이미 반환한 것을 다시 반환해도 효과가 없다.
pub(crate) fn release_own_holdings(
    mem: &mut dyn MemoryStorage,
    workspace_id: u32,
    task: &Task,
) -> tasty_agent::Result<()> {
    let handle = super::read_handle(mem, workspace_id, &task.id);
    let found = handle.as_ref().ok().and_then(Option::as_ref);
    let released = release_recorded(mem, workspace_id, task, found.unwrap_or(&Value::Null));
    handle.map(drop).and(released)
}

/// [`release_own_holdings`] 를 이미 읽은 handle 로 한다.
pub(crate) fn release_recorded(
    mem: &mut dyn MemoryStorage,
    workspace_id: u32,
    task: &Task,
    handle: &Value,
) -> tasty_agent::Result<()> {
    let mut release = |kind| match held_by(workspace_id, task, handle, kind) {
        Some(held) if held.holder == task.id => release_stored(&mut *mem, kind, &held, false),
        // 여러 task 가 함께 쓰는 holder 일 수 있다. 저장된 handle 이 남은 다른 회차도 쥐고 있으면 마지막 회차가
        // 돌려준다.
        Some(held) if sharing(mem, &task.id, kind, &held)?.is_empty() => {
            release_stored(&mut *mem, kind, &held, true)
        }
        _ => Ok(()),
    };
    let permit = release(Holding::Permit);
    let lease = release(Holding::Lease);
    let id = task.id.clone();
    let budget = tasty_agent::budget::LedgerStore::new(&mut *mem, HOST_OWNER)
        .transact(|l| tasty_agent::budget::runner_forget(l, workspace_id, &id))
        .map(drop);
    permit.and(lease).and(budget)
}

/// 복원한 회차가 넘겨받을 점유. 다른 holder 로 얻은 것은 러너가 없던 동안 누가 다시 얻었으면 넘겨받지 않는다.
/// 넘겨받으면 남의 TTL 을 늦추고 끝날 때 남의 점유를 푼다.
pub(crate) fn holdings_to_adopt(
    mem: &mut dyn MemoryStorage,
    ws: u32,
    task: &Task,
    handle: &Value,
) -> tasty_agent::Result<Vec<(Holding, Held)>> {
    let mut adopted = Vec::new();
    for kind in KINDS {
        let Some(held) = held_by(ws, task, handle, kind) else {
            continue;
        };
        if held.holder == task.id || !taken_again(mem, kind, &held)? {
            adopted.push((kind, held));
        }
    }
    Ok(adopted)
}

impl HostExecutor {
    /// 재시작 뒤 복원한 회차(Run·후처리·다른 머신의 실행)의 점유와 저장된 handle(`handle`)을 이 executor 의
    /// 기록으로 되살린다. 그래야 회차가 끝날 때 `release_resources` 가 반환한다. `held` 는
    /// [`holdings_to_adopt`] 가 찾은 점유다.
    pub(crate) fn adopt_run(
        &mut self,
        workspace_id: u32,
        task: &Task,
        handle: &Value,
        held: Vec<(Holding, Held)>,
    ) {
        self.held_handles.insert(task.id.clone(), workspace_id);
        self.adopt_placement(task);
        if let Some(proc) = super::process_of_record(handle) {
            self.adopt_process(&task.id, proc);
        }
        for (kind, held) in held {
            self.held(kind).insert(task.id.clone(), held);
            // 내려가 있던 동안 지난 시간을 모르니 다음 tick 에 바로 늦춘다.
            if let Some(ttl) = holding_ttl(task, kind) {
                self.track_renewal(&task.id, kind, ttl, 0);
            }
        }
    }

    /// 저장할 handle 값에 이 executor 가 그 task 로 쥔 점유를 적는다.
    pub(super) fn with_holdings(&self, task_id: &TaskId, mut value: MemoryValue) -> MemoryValue {
        if let MemoryValue::Json(handle) = &mut value {
            for (kind, all) in [
                (Holding::Permit, &self.held_permits),
                (Holding::Lease, &self.held_leases),
            ] {
                if let Some(held) = all.get(task_id) {
                    record(handle, kind, held);
                }
            }
        }
        value
    }

    /// 시험 전용. 저장된 handle 을 읽어 [`Self::adopt_run`] 한다.
    #[cfg(test)]
    pub(crate) fn adopt_restored_run(&mut self, workspace_id: u32, task: &Task) {
        let id = task.id.clone();
        let of = task.clone();
        let found = self.ctx.with_memory(move |mem| -> tasty_agent::Result<_> {
            let handle = super::read_handle(mem, workspace_id, &id)?.unwrap_or_default();
            let held = holdings_to_adopt(mem, workspace_id, &of, &handle)?;
            Ok((handle, held))
        });
        let (handle, held) = found.expect("the stored handle and holdings");
        self.adopt_run(workspace_id, task, &handle, held);
    }
}

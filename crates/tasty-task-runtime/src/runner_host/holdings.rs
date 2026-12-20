//! task 가 metadata 로 자기 id 를 holder 삼아 쥐는 semaphore·lease 와, 재시작 뒤 그 점유를
//! 누가 정리하는가. 부팅 정리·handle 복원·복원한 회차의 확정이 같은 판정을 쓴다.
//!
//! 재시작 뒤에도 Run·후처리 프로세스는 살아 있을 수 있다. 생사를 모르는 동안 같은 자원을 다른
//! task 에 넘기지 않도록, 저장된 handle 로 다시 감시할 회차는 부팅 정리가 점유를 풀지 않는다.
//! 프로세스가 살아 있으면 점유를 유지하고, 끝난 것을 확인한 뒤(저장 결과로 확정하거나 결과
//! 불명) 반환한다.

use serde_json::Value;
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::task::workflow::placed::RUN_METHOD;
use tasty_agent::{AgentError, LeaseStore, SemaphoreStore, Task, TaskCommand};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, Scope};

use super::ttl_renewal::{Holding, holding_ttl};
use super::{HANDLE_ATTEMPT_FIELD, HostExecutor, handle_key};

/// task 가 자기 id 로 쥐는 semaphore 이름. 다른 holder 를 지정한 외부 점유는 러너가 다루지 않는다.
pub(crate) fn own_semaphore(task: &Task) -> Option<String> {
    own_holding(task, "semaphore", "name")
}

/// task 가 자기 id 로 쥐는 lease 자원. `candidates` 만 지정한 pool 은 얻은 자원을 metadata 에
/// 남기지 않아 여기서 찾지 못한다.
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
pub(super) struct Held {
    pub(super) ws: u32,
    pub(super) name: String,
    pub(super) holder: String,
    /// 저장소에 적힌 획득 시각. 재시작 뒤 넘겨받은 점유는 모른다.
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

/// task 가 자기 id 로 쥔 점유. 획득 시각은 모른다.
fn own_held(ws: u32, name: String, task: &Task) -> Held {
    Held::new(ws, name, task.id.clone(), None)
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
    let taken_again =
        |stored: Option<u64>| late && held.since.zip(stored).is_some_and(|(own, now)| own != now);
    match kind {
        Holding::Permit => {
            let mut store = SemaphoreStore::new(mem, HOST_OWNER);
            let released = store.get(ws, name).and_then(|semaphore| {
                let holders = semaphore.map(|s| s.holders).unwrap_or_default();
                let stored = holders.iter().find(|h| h.id == *holder);
                if taken_again(stored.and_then(|h| h.acquired_at)) {
                    return Ok(());
                }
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
            let mut store = LeaseStore::new(mem, HOST_OWNER);
            if taken_again(store.get(ws, name)?.map(|l| l.acquired_at)) {
                return Ok(());
            }
            store.release(ws, name, holder).map(drop)
        }
    }
}

/// 저장된 handle(지금 회차의 것)로 다시 이어 갈 Running task 인가. 본 작업 중이면 Run handle,
/// 후처리 실행을 시작한(`Started`) 회차면 후처리 handle 이다. 후처리를 기다리는(`Pending`, 재시도
/// 대기 포함) 회차는 실행 중인 프로세스가 없지만 예약대로 후처리를 실행하므로 점유를 쥔 채
/// 이어 간다(점유가 없는 같은 단계의 task 와 같다). 그때 저장된 handle 은 직전 본 작업이나
/// 후처리 실행의 것이다. 다른 머신에 맡긴 회차도 이어 간다. 그 실행은 이 호스트가 꺼진 동안에도 돈다.
/// 전처리 중이던 회차는 이어 가지 않지만, 남은 전처리가 끝난 것을 확인한 뒤에 점유를 돌려주도록 여기서는
/// 이어 갈 것으로 본다. 그 handle 을 읽지 못하면 실행이 남은 것으로 본다.
pub(crate) fn resumes_after_restart(
    mem: &dyn MemoryStorage,
    workspace_id: u32,
    task: &Task,
) -> bool {
    match mem.get(&Scope::Workspace(workspace_id), &handle_key(&task.id)) {
        Ok(Some(entry)) => handle_resumes(entry.value, task),
        Ok(None) => false,
        Err(_) => is_placed(task),
    }
}

/// 머신 네트워크에 배치를 맡긴 task 인가.
pub(super) fn is_placed(task: &Task) -> bool {
    matches!(&task.command, TaskCommand::Custom { ipc_method, .. } if ipc_method == RUN_METHOD)
}

/// 지금 회차의 Run, 후처리, 다른 머신의 실행을 복원할 수 있는지 확인한다.
fn handle_resumes(value: MemoryValue, task: &Task) -> bool {
    let attempt = task.attempt.as_ref();
    let phase = attempt
        .and_then(|a| a.postprocess.as_ref())
        .map(|p| p.phase);
    let MemoryValue::Json(value) = value else {
        return false;
    };
    let saved_attempt = value.get(HANDLE_ATTEMPT_FIELD).and_then(Value::as_str);
    let current_attempt = attempt.map(|a| a.id.as_str());
    if saved_attempt != current_attempt {
        return false;
    }
    let preparing = super::run_stop::is_preparing(&value);
    match (serde_json::from_value::<DispatchHandle>(value), phase) {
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

/// 예산용 재시작 판정. [`resumes_after_restart`] 가 인정하는 Run·후처리 handle 에 더해 기한 안의
/// `AwaitExternal`·`PolledDispatch`·`BarrierPoll` 도 복원되므로 유지한다. 기한이 지난
/// `AwaitExternal` 은 복원하지 않고 실패로 확정하므로 반환한다. 종결한 task 라도 handle 이 남았으면
/// 그 프로세스가 끝난 것을 아직 확인하지 못했으므로 판정하지 않는다. handle 은 한 번만 읽는다.
pub(crate) fn budget_resumes_after_restart(
    mem: &dyn MemoryStorage,
    workspace_id: u32,
    task: &Task,
) -> BudgetResume {
    let running = matches!(task.state, tasty_agent::TaskState::Running);
    let value = match mem.get(&Scope::Workspace(workspace_id), &handle_key(&task.id)) {
        Err(_) => return BudgetResume::Unknown,
        Ok(None) => return BudgetResume::Return,
        Ok(Some(_)) if !running => return BudgetResume::Unknown,
        Ok(Some(entry)) => entry.value,
    };
    let MemoryValue::Json(json) = &value else {
        return BudgetResume::Return;
    };
    let saved_attempt = json.get(HANDLE_ATTEMPT_FIELD).and_then(Value::as_str);
    if saved_attempt != task.attempt.as_ref().map(|a| a.id.as_str()) {
        return BudgetResume::Return;
    }
    let waits = match serde_json::from_value::<DispatchHandle>(json.clone()) {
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

/// 끝난 것을 확인한 회차의 점유를 반환한다. 그 사이 TTL 이 지나 다른 holder 가 쥔 자원은
/// holder 가 달라 건드리지 않는다. 하나가 실패해도 나머지를 반환하고 첫 오류를 돌려준다. 호출자는 그때
/// 다시 반환할 근거(handle·예약)를 남긴다. 이미 반환한 것을 다시 반환해도 효과가 없다.
pub(crate) fn release_own_holdings(
    mem: &mut dyn MemoryStorage,
    workspace_id: u32,
    task: &Task,
) -> tasty_agent::Result<()> {
    let mut release = |kind, name: Option<String>| {
        name.map_or(Ok(()), |name| {
            release_stored(&mut *mem, kind, &own_held(workspace_id, name, task), false)
        })
    };
    let permit = release(Holding::Permit, own_semaphore(task));
    let lease = release(Holding::Lease, own_lease(task));
    let id = task.id.clone();
    let budget = tasty_agent::budget::LedgerStore::new(&mut *mem, HOST_OWNER)
        .transact(|l| tasty_agent::budget::runner_forget(l, workspace_id, &id))
        .map(drop);
    permit.and(lease).and(budget)
}

impl HostExecutor {
    /// 복원할 때 저장소를 읽지 못해 넘겨받지 못한 점유를 후처리를 시작하기 전에 넘겨받는다. `task` 는 이미 읽은
    /// 것이라 실패하지 않는다. 이 executor 가 이미 아는 회차에는 아무것도 하지 않는다.
    pub(super) fn adopt_missed_holdings(&mut self, task: &Task) {
        let known = self.held_handles.contains_key(&task.id)
            || self.held_permits.contains_key(&task.id)
            || self.held_leases.contains_key(&task.id);
        if !known && (own_semaphore(task).is_some() || own_lease(task).is_some()) {
            self.adopt_restored_run(task.workspace_id, task);
        }
    }

    /// 재시작 뒤 복원한 회차(Run·후처리·다른 머신의 실행)의 점유와 저장된 handle 을 이 executor 의 기록으로
    /// 되살린다. 그래야 회차가 끝날 때 `release_resources` 가 반환한다.
    pub(crate) fn adopt_restored_run(&mut self, workspace_id: u32, task: &Task) {
        self.held_handles.insert(task.id.clone(), workspace_id);
        self.adopt_placement(task);
        let id = task.id.clone();
        let proc = self
            .ctx
            .with_memory(move |mem| super::stored_process(mem, workspace_id, &id));
        if let Some(proc) = proc {
            self.adopt_process(&task.id, proc);
        }
        if let Some(name) = own_semaphore(task) {
            self.held_permits
                .insert(task.id.clone(), own_held(workspace_id, name, task));
            // 내려가 있던 동안 지난 시간을 모르니 다음 tick 에 바로 늦춘다.
            if let Some(ttl) = holding_ttl(task, Holding::Permit) {
                self.track_renewal(&task.id, Holding::Permit, ttl, 0);
            }
        }
        if let Some(resource) = own_lease(task) {
            self.held_leases
                .insert(task.id.clone(), own_held(workspace_id, resource, task));
            if let Some(ttl) = holding_ttl(task, Holding::Lease) {
                self.track_renewal(&task.id, Holding::Lease, ttl, 0);
            }
        }
    }
}

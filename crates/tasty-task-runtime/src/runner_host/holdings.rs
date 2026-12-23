//! task 가 쥔 풀 요소를 누가 언제 정리하는가와, 재시작 뒤 이어 갈 회차의 판정. 부팅 정리·handle 복원·복원한
//! 회차의 확정이 같은 판정을 쓴다.
//!
//! 요소의 배정은 풀 관리자가 task id 로 기억하고 파일에도 쓴다([`crate::pool`]). 호스트가 다시 떠도 task 의
//! 배정은 그대로 남으므로 handle 에는 적지 않는다. task 가 끝난 것을 확인하면, 성공한 task 의 요소는 정의의
//! 연결대로 받는 task 로 옮기고 나머지는 풀로 돌려준다([`settle_task_elements`]).

use std::sync::atomic::AtomicU64;

use serde::Deserialize as _;
use serde_json::Value;
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::binding::{InputBinding, SourceRead, element_inputs};
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::task::workflow::placed::RUN_METHOD;
use tasty_agent::{Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, PutOpts, Scope};

use super::pool_ops::PoolOps;
use super::store_keys::{handle_key, read_handle};
use super::{HANDLE_ATTEMPT_FIELD, HostExecutor};
use crate::pool::Owner;

/// task 가 풀 요소를 입력으로 받는가.
pub(crate) fn wants_elements(task: &Task) -> bool {
    if let Some(run) = &task.run {
        return !run.elements.is_empty();
    }
    task.contract
        .as_ref()
        .is_some_and(|c| !element_inputs(c).is_empty())
}

/// `task` 가 `from` 이 `slot` 에서 넘기는 요소를 받는 입력 필드.
fn receiving_field<'a>(task: &'a Task, from: &str, slot: &str) -> Option<&'a String> {
    let pointer = format!("/{}", slot.replace('~', "~0").replace('/', "~1"));
    element_inputs(task.contract.as_ref()?)
        .into_iter()
        .find(|(_, binding)| {
            matches!(binding, InputBinding::FromTask { source, .. }
                if source.from_task == from
                    && source.read == SourceRead::Element
                    && source.pointer == pointer)
        })
        .map(|(field, _)| field)
}

/// 제출·생성 때 task 의 자원 표기를 검사한다. 없어진 표기(`metadata.lease`·`metadata.semaphore`·
/// `metadata.holder`)와 잘못 적은 대기 정책을 이유와 함께 거절한다. 인라인 fallback 도 본다.
pub(crate) fn check_pool_requests(
    task: &str,
    metadata: &Value,
    on_failure: &tasty_agent::OnFailure,
) -> Result<(), String> {
    if let Some(reason) = tasty_agent::pool::removed_gate_reason(metadata) {
        return Err(format!("task {task}: {reason}"));
    }
    tasty_agent::pool::UnavailablePolicy::from_metadata(metadata)
        .map_err(|reason| format!("task {task}: {reason}"))?;
    if let tasty_agent::OnFailure::Fallback {
        inline: Some(spec), ..
    } = on_failure
    {
        check_pool_requests(
            &format!("{task} (inline fallback {})", spec.name),
            &spec.metadata,
            &spec.on_failure,
        )?;
    }
    Ok(())
}

/// handle 을 저장한다. handle 은 호스트 전체가 한 곳에 있으므로 값에 그 task 가 지정한 workspace 를
/// 함께 적는다. task 가 지워진 뒤에도 어느 러너가 그 handle 을 정리할지 이 값으로 가린다.
pub(super) fn put_handle(
    mem: &mut dyn MemoryStorage,
    ws: u32,
    task_id: &str,
    value: &MemoryValue,
) -> tasty_agent::Result<()> {
    let (scope, opts) = (Scope::Global, PutOpts::default());
    let value = super::store_keys::with_workspace(value, ws);
    mem.put(HOST_OWNER, &scope, &handle_key(task_id), &value, &opts)?;
    Ok(())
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

/// 끝난 task 가 쥔 요소를 어떻게 정리할지 정해 `ops` 에 적는다. 저장소 본문 안에서 부르고, 풀은 읽기만 한다.
/// 적은 것은 본문이 끝난 뒤에 실행된다([`PoolOps`]). 누가 받는지는 정의의 연결(받는 task 의 `from_task` …
/// `read: "element"` binding)만으로 정한다. 성공한 task 의 요소는, 그것을 받는 끝나지 않은 task 가 정확히 하나일
/// 때 그 task 로 옮긴다. 그 밖의 요소(받는 task 가 없는 것, 실패·취소·건너뛴 task 의 것)는 풀로 돌려준다. 끝나지
/// 않은 task 의 요소는 그대로 둔다. 저장소에 없는 task 의 요소는 돌려준다. 결과 불명(`Unknown`)인 task 는 종결이
/// 아니지만, 이 함수는 그 회차의 프로세스가 끝난 것을 확인한 뒤에만 불리므로 요소를 돌려준다. 재시도하면 다시
/// 받는다.
///
/// 호출자는 그 task 의 프로세스가 끝난 것을 확인한 쪽이다(`swept` 가 거짓). 취소됐거나 결과 불명인 task 의
/// 요소는 그때까지 이어져 있다. `swept` 는 주기 점검이 부른 경우다. 그때는 종결된 지 얼마 안 됐거나 프로세스가
/// 끝난 것을 아직 확인하지 못한(handle 이 남은) task 를 건드리지 않고, 실행했던 task 에 요소가 남아 있었으면
/// 경고로 남긴다.
pub(crate) fn settle_task_elements(
    mem: &mut dyn MemoryStorage,
    ops: &PoolOps,
    workspace_id: u32,
    task_id: &str,
    swept: bool,
) -> tasty_agent::Result<()> {
    let held = ops.pools().held_by_tasks(Some((workspace_id, task_id)));
    if held.is_empty() {
        return Ok(());
    }
    let id = task_id.to_string();
    // 주기 점검만 handle 을 본다. 종결을 처리하는 쪽은 프로세스가 끝난 것을 이미 확인했다.
    let handle_left = swept && read_handle(&*mem, workspace_id, task_id)?.is_some();
    let seq = AtomicU64::new(0);
    let store = TaskStore::new(mem, HOST_OWNER, &seq);
    let task = store.get(workspace_id, &id)?;
    let Some(task) = task else {
        // 요소마다 짚어 돌려준다. 넘기지 못해 이어 둔 요소도 여기서는 돌려준다: 넘길 task 가 없다.
        for h in held {
            let from = Owner::task(workspace_id, task_id, &h.slot);
            let why = format!("was connected to deleted task {task_id}");
            ops.give_back(&h.pool, &h.element.id, from, Some(why));
        }
        return Ok(());
    };
    let ended = task.state.is_terminal() || matches!(task.state, TaskState::Unknown { .. });
    if !ended {
        return Ok(());
    }
    if swept {
        let settled_long_ago = task
            .finished_at
            .is_some_and(|at| at + super::acquire::SWEEP_AFTER_MS <= super::now_ms());
        if handle_left || !settled_long_ago {
            return Ok(());
        }
    }
    let succeeded = task.state == TaskState::Succeeded;
    // 실행 기록에는 받는 task 가 없다. 요청이 남기라고 한 요소만 그 실행의 것으로 둔다.
    let keeps =
        |slot: &String| succeeded && task.run.as_ref().is_some_and(|run| run.keep.contains(slot));
    let others = if succeeded && task.run.is_none() {
        store.list(workspace_id)?
    } else {
        Vec::new()
    };
    for h in held.into_iter().filter(|h| !keeps(&h.slot)) {
        let from = Owner::task(workspace_id, task_id, &h.slot);
        let receivers: Vec<(&Task, &String)> = others
            .iter()
            .filter(|t| !t.state.is_terminal())
            .filter_map(|t| receiving_field(t, task_id, &h.slot).map(|field| (t, field)))
            .collect();
        if let [(receiver, field)] = receivers.as_slice()
            && succeeded
        {
            let to = Owner::task(workspace_id, &receiver.id, field);
            ops.hand_on(&h.pool, &h.element.id, from, to);
            continue;
        }
        if receivers.len() > 1 {
            tracing::error!(
                "pool '{}': element '{}' of task {task_id} has {} receivers; returned to the pool",
                h.pool,
                h.element.id,
                receivers.len()
            );
        }
        let why = (swept && task.attempt.is_some())
            .then(|| format!("was still connected to ended task {task_id}"));
        ops.give_back(&h.pool, &h.element.id, from, why);
    }
    Ok(())
}

/// 방금 요소를 넘겨받은 task 가 그 사이 끝났거나 지워졌으면 그 요소를 정리한다. 끝나지 않았으면 아무것도 하지
/// 않는다. handle 이 남은 task 는 그 회차의 끝을 처리하는 쪽이 정리하므로 건드리지 않는다. 러너가 그 task 의
/// 회차를 시작하고 있는 중이어도 건드리지 않는다: 러너는 시작 표시를 한 뒤에 task 를 읽으므로, 취소가 저장되기
/// 전에 읽고 프로세스를 띄웠으나 handle 을 아직 저장하지 못한 회차가 그 요소를 쓰고 있을 수 있다. 그 회차의
/// 끝을 처리하는 쪽이 정리한다.
pub(crate) fn settle_ended_receiver(
    mem: &mut dyn MemoryStorage,
    ops: &PoolOps,
    hub: &crate::task_waker::TaskWakerHub,
    workspace_id: u32,
    task_id: &str,
) -> tasty_agent::Result<()> {
    if hub.is_starting(workspace_id, &task_id.to_string()) {
        return Ok(());
    }
    let seq = AtomicU64::new(0);
    let task =
        TaskStore::new(&mut *mem, HOST_OWNER, &seq).get(workspace_id, &task_id.to_string())?;
    match task {
        Some(task) if !task.state.is_terminal() => return Ok(()),
        Some(_) if read_handle(&*mem, workspace_id, task_id)?.is_some() => return Ok(()),
        _ => {}
    }
    settle_task_elements(mem, ops, workspace_id, task_id, false)
}

/// 끝난 것을 확인한 회차가 쥔 풀 요소와 예산 예약을 돌려준다. 성공한 task 의 요소 가운데 받는 task 가 있는 것은 그 task 로
/// 옮긴다([`settle_task_elements`]). 그 밖의 task 는(끝나기 직전의 것 포함) 쥔 요소를 모두 돌려준다. 요소의
/// 정리는 `ops` 에 적고 본문이 끝난 뒤에 실행된다. 이미 돌려준 것을 다시 돌려줘도 효과가 없다. 예약을 돌려주지
/// 못하면 그 오류를 돌려준다. 호출자는 그때 다시 반환할 근거(handle·예약)를 남긴다.
pub(crate) fn release_own_holdings(
    mem: &mut dyn MemoryStorage,
    ops: &PoolOps,
    workspace_id: u32,
    task_id: &str,
) -> tasty_agent::Result<()> {
    settle_task_elements(&mut *mem, ops, workspace_id, task_id, false)?;
    let id = task_id.to_string();
    let seq = AtomicU64::new(0);
    // 성공한 실행 기록의 요소는 위에서 다 정했다. 남은 것은 요청이 남기라고 한 것이다.
    let settled = TaskStore::new(&mut *mem, HOST_OWNER, &seq)
        .get(workspace_id, &id)?
        .is_some_and(|t| t.run.is_some() && t.state == TaskState::Succeeded);
    // 끝나지 않은 채 정리되는 회차(재시작 뒤 이어 가지 못하는 것)의 요소는 위에서 남는다. 여기서 돌려준다.
    // 받는 task 로 넘기는 것을 쓰지 못해 이어 둔 요소는 건드리지 않는다.
    if !settled {
        ops.give_back_all(workspace_id, task_id);
    }
    tasty_agent::budget::LedgerStore::new(&mut *mem, HOST_OWNER)
        .transact(|l| tasty_agent::budget::runner_forget(l, workspace_id, &id))
        .map(drop)
}

impl HostExecutor {
    /// 재시작 뒤 복원한 회차(Run·후처리·다른 머신의 실행)와 저장된 handle(`handle`)을 이 executor 의 기록으로
    /// 되살린다. 그래야 회차가 끝날 때 `release_resources` 가 반환한다. 풀 요소의 배정은 풀 관리자가 task id 로
    /// 이어 가므로 여기서 되살릴 것이 없다.
    pub(crate) fn adopt_run(&mut self, workspace_id: u32, task: &Task, handle: &Value) {
        self.held_handles.insert(task.id.clone(), workspace_id);
        self.adopt_placement(task);
        if let Some(proc) = super::process_of_record(handle) {
            self.adopt_process(&task.id, proc);
        }
    }

    /// 시험 전용. 저장된 handle 을 읽어 [`Self::adopt_run`] 한다.
    #[cfg(test)]
    pub(crate) fn adopt_restored_run(&mut self, workspace_id: u32, task: &Task) {
        let id = task.id.clone();
        let found = self
            .ctx
            .with_memory(move |mem| super::read_handle(mem, workspace_id, &id));
        let handle = found.expect("the stored handle").unwrap_or_default();
        self.adopt_run(workspace_id, task, &handle);
    }
}

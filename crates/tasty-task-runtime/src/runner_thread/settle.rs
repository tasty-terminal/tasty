//! 러너가 지켜보지 않는 동안 종결된 task 의 정리. 러너가 꺼진 동안 취소한 task 가 대상이다.
//!
//! 남은 Run·후처리 프로세스를 끝내고 끝난 것을 확인한 뒤에 handle 을 지우고 점유를 반환한다.
//! 생사를 모르는 프로세스가 쥔 자원을 다른 task 에 넘기지 않기 위해서다. 확인하지 못하면 둘 다
//! 남기고, 러너가 켜져 있는 동안 tick 마다 다시 본다([`settle_unwatched_handles`]). 정리는 확인한
//! 회차의 handle 일 때만 지우고 반환한다. 옛 회차의 handle 이 남은 동안 그 task 의 새 회차는
//! 시작하지 않는다(`HostExecutor::dispatch`).
//!
//! 취소 IPC 는 기다리지 않는다([`settle_ended_tasks_in_background`]). IPC 는 앱의 처리 경로에서
//! 차례로 처리되므로, SIGKILL 이 늦게 듣는 프로세스(D 상태 등)가 다른 IPC 를 막지 않게 한다.
//! 확인과 반환은 별도 스레드가 하고, 그 전까지 점유는 그대로 남는다.
//!
//! 다른 머신에 맡긴 실행도 같은 규칙으로 정리한다. 맡은 머신에서 취소하고 끝난 것을 확인하는 일은
//! [`withdraw`] 가 한다.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_agent::{Task, TaskId, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryValue, Scope};

use super::RunnerContext;
use crate::runner_host::network::withdraw;
use crate::runner_host::{
    HANDLE_ATTEMPT_FIELD, HANDLE_KEY_PREFIX, Recorded, RunProc, Termination, end_as_unknown,
    handle_key, may_have_started, read_handle, release_own_holdings,
};

/// 프로세스 묶음을 끝낸 뒤 종료를 확인할 때까지 기다리는 상한. SIGKILL·job 종료는 보통 수 ms
/// 안에 끝나고 회수(같은 호스트는 watcher, 재시작 뒤는 init)도 곧 따른다. 정리를 부르는 IPC·부팅이
/// 오래 멈추지 않도록 짧게 둔다. 넘으면 켜져 있는 러너가 tick 마다, 없으면 다음 reload 가 다시 확인한다.
pub(crate) const KILL_CONFIRM_WAIT: Duration = Duration::from_secs(2);
/// 취소 IPC 뒤 백그라운드에서 종료를 기다리는 상한. 그 안에 끝나지 않는 프로세스는 러너 tick 의
/// 재확인과 reload 에 맡긴다. 스레드가 끝없이 남지 않게 하는 상한이며, 넘어도 점유는 남는다.
pub(crate) const BACKGROUND_CONFIRM_WAIT: Duration = Duration::from_secs(600);
const KILL_CONFIRM_STEP: Duration = Duration::from_millis(10);

/// 종결된 task 의 저장된 handle 을 정리한다. 정리를 마쳤거나 정리할 handle 이 없으면 `true`.
/// reload 경로에서 쓰며 최대 [`KILL_CONFIRM_WAIT`] 를 기다린다.
pub(crate) fn settle_ended_task(ctx: &RunnerContext, workspace_id: u32, task: &Task) -> bool {
    settle_within(ctx, workspace_id, task, || {
        Instant::now() + KILL_CONFIRM_WAIT
    })
}

/// Immutable task/handle pair captured together by the ordered confirmation read.
/// A delayed continuation must never reread a successor's handle as its own cleanup target.
#[derive(Clone)]
pub(crate) struct CapturedSettlement {
    task: Task,
    revision: u64,
    handle: tasty_memory::MemoryEntry,
    stored: Stored,
}

impl CapturedSettlement {
    pub(crate) fn new(task: Task, revision: u64, handle: tasty_memory::MemoryEntry) -> Self {
        let stored = match &handle.value {
            MemoryValue::Json(value) => Stored::of(value),
            _ => Stored {
                run: None,
                attempt: None,
            },
        };
        Self {
            task,
            revision,
            handle,
            stored,
        }
    }

    fn matches(
        &self,
        mem: &dyn tasty_memory::MemoryStorage,
        workspace: u32,
    ) -> tasty_agent::Result<bool> {
        let Some((task, revision)) = TaskStore::read_record(mem, workspace, &self.task.id)? else {
            return Ok(false);
        };
        Ok(revision == self.revision
            && task.state.is_terminal()
            && task.created_at == self.task.created_at
            && task.attempt.as_ref().map(|a| &a.id) == self.task.attempt.as_ref().map(|a| &a.id)
            && self
                .stored
                .attempt
                .as_ref()
                .is_none_or(|id| task.attempt.as_ref().map(|a| &a.id) == Some(id))
            && mem.get(&Scope::Global, &self.handle.key)?.as_ref() == Some(&self.handle))
    }
}

pub(super) fn settle_captured(
    ctx: &RunnerContext,
    workspace: u32,
    captured: &CapturedSettlement,
) -> bool {
    if let MemoryValue::Json(handle) = &captured.handle.value
        && withdraw::takes_over(ctx, workspace, &captured.task.id, handle)
    {
        return false;
    }
    let check = captured.clone();
    match ctx.store(move |mem| check.matches(mem, workspace)) {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => return true,
        error => {
            tracing::warn!(
                ?error,
                "captured cancellation identity could not be confirmed"
            );
            return false;
        }
    }
    // Signal the captured run only, never a newly read one. Its identity is checked before each
    // signal; a concurrent retry cannot redirect this signal to its new handle.
    if let Some(run) = captured.stored.confirmable()
        && !end_by(run, &ctx.run_root, Instant::now() + BACKGROUND_CONFIRM_WAIT)
    {
        return false;
    }
    // 끝난 전처리의 handle 이면 러너가 본 작업을 시작하고 있을 수 있다. 그 handle 이 저장될 때까지 기다린다.
    let deadline = Instant::now() + BACKGROUND_CONFIRM_WAIT;
    loop {
        match release_captured(ctx, workspace, captured) {
            Ok(true) => return true,
            Ok(false) if Instant::now() < deadline => tasty_utils::time::sleep(KILL_CONFIRM_STEP),
            Ok(false) => return false,
            Err(error) => {
                tracing::warn!(%error, "captured cancellation cleanup remains unconfirmed");
                return false;
            }
        }
    }
}

/// 잡아 둔 handle 이 그대로면 점유를 돌려주고 지운다. 러너가 그 task 의 실행을 시작하고 있으면 아무것도
/// 하지 않고 거짓을 돌려준다. 러너는 표시한 뒤에 task 를 읽으므로, 취소가 저장된 뒤에 표시가 없으면 새로
/// 시작하지 않는다.
fn release_captured(
    ctx: &RunnerContext,
    workspace: u32,
    captured: &CapturedSettlement,
) -> tasty_agent::Result<bool> {
    let (target, hub) = (captured.clone(), ctx.task_waker_hub.clone());
    let task_id = captured.task.id.clone();
    let released = ctx.settling(
        &[(workspace, task_id.as_str())],
        move |mem, ops| -> tasty_agent::Result<_> {
            let captured = &target;
            if hub.is_starting(workspace, &captured.task.id) {
                return Ok(Released::Starting);
            }
            // Revalidate both identities in the same unit as CAS deletion and holdings release.
            // 점유를 먼저 돌려준다. 예산 반환이 실패하면 handle 을 남겨 다음 정리가 다시 한다.
            if captured.matches(mem, workspace)? {
                release_own_holdings(mem, ops, workspace, &captured.task.id)?;
                mem.delete(
                    HOST_OWNER,
                    &Scope::Global,
                    &captured.handle.key,
                    Some(captured.handle.version),
                )?;
                return Ok(Released::Deleted);
            }
            Ok(Released::Superseded)
        },
    );
    if matches!(released, Ok(Released::Deleted)) {
        captured.stored.remove_dir(&ctx.run_root);
    }
    Ok(!matches!(released?, Released::Starting))
}

/// [`release_captured`] 의 저장 단위가 한 일.
enum Released {
    /// 러너가 그 task 의 실행을 시작하고 있어 아무것도 하지 않았다.
    Starting,
    /// 점유를 돌려주고 handle 을 지웠다.
    Deleted,
    /// 잡아 둔 handle 이 이미 바뀌었거나 없다.
    Superseded,
}

/// 취소한 task 들을 별도 스레드에서 정리한다. 호출은 기다리지 않는다.
pub(crate) fn settle_ended_tasks_in_background(
    ctx: RunnerContext,
    workspace_id: u32,
    tasks: Vec<CapturedSettlement>,
) {
    let spawned = std::thread::Builder::new()
        .name(format!("agent-cancel-settle-ws{workspace_id}"))
        .spawn(move || {
            for task in &tasks {
                settle_captured(&ctx, workspace_id, task);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(
            "agent cancel (ws {workspace_id}): settle thread spawn failed: {e}; the next reload stops the processes and returns the holdings"
        );
    }
}

/// 저장된 handle 을 읽고, 그 프로세스를 끝내 `deadline` 까지 기다린 뒤 정리한다. `deadline` 은 handle 을 읽은
/// 뒤에 정한다.
fn settle_within(
    ctx: &RunnerContext,
    workspace_id: u32,
    task: &Task,
    deadline: impl FnOnce() -> Instant,
) -> bool {
    let id = task.id.clone();
    let handle = match ctx.with_memory(move |mem| read_handle(mem, workspace_id, &id)) {
        Ok(Some(handle)) => handle,
        Ok(None) => return true,
        Err(error) => {
            tracing::warn!(%error, "agent task {} (ws {workspace_id}): handle read failed; it stays until the runner retries", task.id);
            return false;
        }
    };
    if withdraw::takes_over(ctx, workspace_id, &task.id, &handle) {
        return false;
    }
    let stored = Stored::of(&handle);
    // 시작 시각이 없는 옛 handle 은 같은 프로세스인지 알 수 없어 기다리지 않는다(이전 동작).
    if let Some(run) = stored.confirmable() {
        // 리더가 이미 끝났어도 그룹 구성원이 남았을 수 있어 신호를 보냈는지와 관계없이 확인한다.
        if !end_by(run, &ctx.run_root, deadline()) {
            tracing::warn!(
                "agent task {} (ws {workspace_id}): pid {} was not confirmed to have ended in time; its holdings stay until the runner confirms the exit",
                task.id,
                run.proc().pid
            );
            return false;
        }
    }
    finalize(ctx, workspace_id, &task.id, &stored)
}

/// 러너가 지켜보지 않는 handle 가운데 정리하지 못해 경고를 남긴 task.
#[derive(Default)]
pub(crate) struct Unsettled {
    /// 상태를 읽지 못했다.
    unread: HashSet<TaskId>,
    /// 점유를 돌려주지 못했다.
    unreturned: HashSet<TaskId>,
}

/// 러너가 지켜보지 않는 handle 을 tick 마다 다시 본다. 대상은 task 가 없거나 Running 이 아닌
/// handle 이다(취소된 회차, 재시도로 Ready 가 된 task 의 옛 회차). 남은 프로세스 묶음을 끝내고,
/// 끝난 것을 확인한 tick 에 정리한다. 기다리지 않으므로 확인이 늦어도 tick 을 막지 않고, 백그라운드
/// 확인의 상한이나 reload 의 2초를 넘긴 handle 도 러너가 켜져 있는 동안 계속 다시 본다.
///
/// 읽지 못했거나 점유를 돌려주지 못한 task 는 `unsettled` 에 남는다. 경고는 거기에 처음 들어갈 때만 남긴다.
pub(crate) fn settle_unwatched_handles(
    ctx: &RunnerContext,
    workspace_id: u32,
    unsettled: &mut Unsettled,
    watched: impl Fn(&TaskId) -> bool,
) {
    let entries = ctx.with_memory(move |mem| {
        crate::runner_host::list_handles(mem, workspace_id).unwrap_or_default()
    });
    for e in entries {
        let Some(task_id) = e.key.strip_prefix(HANDLE_KEY_PREFIX).map(str::to_string) else {
            continue;
        };
        if watched(&task_id) {
            continue;
        }
        let id = task_id.clone();
        // 읽지 못하면 정리하지 않는다. Running 인 task 의 프로세스나 맡긴 실행을 끝낼 수 있다.
        let running = ctx
            .store(move |mem| {
                TaskStore::new(mem, HOST_OWNER)
                    .get(workspace_id, &id)
                    .map(|task| task.is_some_and(|t| matches!(t.state, TaskState::Running)))
            })
            .unwrap_or_else(|error| Err(error.to_memory_error().into()));
        match running {
            Ok(running) => {
                unsettled.unread.remove(&task_id);
                // Running 인데 러너가 모르는 handle 은 reload 가 정한다(여기서 끝내지 않는다).
                if running {
                    continue;
                }
            }
            Err(error) if unsettled.unread.contains(&task_id) => {
                tracing::debug!(%error, "agent task {task_id}: state still not read");
                continue;
            }
            Err(error) => {
                tracing::warn!(%error, "agent task {task_id}: state not read; its handle stays");
                unsettled.unread.insert(task_id);
                continue;
            }
        }
        let stored = match &e.value {
            MemoryValue::Json(v) if withdraw::takes_over(ctx, workspace_id, &task_id, v) => {
                continue;
            }
            MemoryValue::Json(v) => Stored::of(v),
            _ => Stored {
                run: None,
                attempt: None,
            },
        };
        // 시작 시각이 없는 옛 handle 은 같은 프로세스인지 알 수 없어 기다리지 않는다(이전 동작).
        if let Some(run) = stored.confirmable() {
            run.terminate(&ctx.run_root);
            if !run.has_ended(&ctx.run_root) {
                continue;
            }
        }
        match try_finalize(ctx, workspace_id, &task_id, &stored) {
            Ok(()) => {
                unsettled.unreturned.remove(&task_id);
            }
            Err(error) if unsettled.unreturned.contains(&task_id) => {
                tracing::debug!(%error, "agent task {task_id}: holdings still not returned");
            }
            Err(error) => {
                warn_unreturned(workspace_id, &task_id, &error);
                unsettled.unreturned.insert(task_id);
            }
        }
    }
}

/// 러너가 끝날 때, 종결된 task 에 남은 handle 을 `deadline` 안에서 한 번 정리한다. 러너가 취소를 보기 전이나
/// 본 바로 뒤에 멈추면 이 뒤로는 끝난 것을 확인하고 점유를 돌려줄 곳이 없다. 끝내 저장하지 못한 handle 이 있는
/// task 는 저장된 것이 앞의 handle 이라 그대로 둔다.
pub(super) fn settle_at_runner_end(ctx: &RunnerContext, workspace_id: u32, deadline: Instant) {
    let hub = ctx.task_waker_hub.clone();
    let ended = ctx.with_memory(move |mem| -> tasty_agent::Result<Vec<Task>> {
        let mut ended = Vec::new();
        for id in stored_handle_ids(&*mem, workspace_id)? {
            if hub.is_starting(workspace_id, &id) {
                continue;
            }
            let task = TaskStore::new(&mut *mem, HOST_OWNER).get(workspace_id, &id)?;
            ended.extend(task.filter(|task| task.state.is_terminal()));
        }
        Ok(ended)
    });
    match ended {
        Ok(ended) => {
            for (at, task) in ended.iter().enumerate() {
                // 기한은 새 정리를 시작할지와 프로세스를 언제까지 기다릴지를 정한다. 이미 시작한 저장소 요청은
                // 끝까지 기다린다.
                if Instant::now() >= deadline {
                    tracing::warn!(
                        left = ended.len() - at,
                        "agent runner ws{workspace_id}: ended handles not settled before the runner shutdown wait ran out; the next start settles them"
                    );
                    return;
                }
                settle_within(ctx, workspace_id, task, || deadline);
            }
        }
        Err(error) => {
            tracing::warn!(%error, "agent runner ws{workspace_id}: ended handles not read at stop; the next start settles them")
        }
    }
}

/// handle 이 남은 task id. Running 이 아닌 task 에 남았으면 이전 회차의 종료를 확인하는 중이다. 읽지
/// 못하면 남은 handle 이 없는 것으로 돌려주지 않고 오류를 낸다.
pub(crate) fn stored_handle_ids(
    mem: &dyn tasty_memory::MemoryStorage,
    workspace_id: u32,
) -> tasty_memory::Result<std::collections::HashSet<TaskId>> {
    Ok(crate::runner_host::list_handles(mem, workspace_id)?
        .into_iter()
        .filter_map(|e| e.key.strip_prefix(HANDLE_KEY_PREFIX).map(str::to_string))
        .collect())
}

/// 저장된 handle 한 건의 실행과 회차. 정리할 handle 이 확인한 그 handle 인지 가리는 데 쓴다
/// (v1 task 는 회차 id 가 없어 프로세스로 가린다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stored {
    run: Option<Recorded>,
    attempt: Option<String>,
}

impl Stored {
    pub(crate) fn of(value: &Value) -> Self {
        Self {
            run: Recorded::of(value),
            attempt: record_attempt(value),
        }
    }

    /// 끝난 것을 확인할 수 있는 실행. 시작 시각이 없으면 같은 프로세스인지 알 수 없어 뺀다.
    fn confirmable(&self) -> Option<&Recorded> {
        self.run
            .as_ref()
            .filter(|run| run.proc().started_at.is_some())
    }

    /// 지운 handle 의 실행이 남긴 폴더를 지운다.
    fn remove_dir(&self, root: &Path) {
        if let Some(run) = &self.run {
            run.remove_dir(root);
        }
    }
}

fn record_attempt(value: &Value) -> Option<String> {
    value
        .get(HANDLE_ATTEMPT_FIELD)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// 확인한 handle(`expected`, 회차와 프로세스)이 아직 그대로면, task 가 Running 이 아닐 때 그 task 가 쥔
/// 풀 요소와 예산 예약을 반환하고 handle 을 지운다. handle 이 이미 지워졌거나 다른 회차·프로세스의
/// 것이면 아무것도 하지 않는다. 그 handle 은 다른 정리나 새 회차의 것이다. 옛 회차의 handle 이 남은 동안
/// 새 회차는 시작하지 않으므로(dispatch 가 미룬다) 그 task 가 쥔 것은 옛 회차의 것이다.
///
/// `ready` 인 task 에 다음 회차의 handle 이나 시작 표시가 남았으면 그 회차를 시작했을 수 있다. 그 회차는 결과
/// 불명으로 끝낸다. 그대로 두면 다음 러너가 처음부터 다시 실행한다.
///
/// 쥔 것을 먼저 돌려준다. task 를 읽지 못했거나 반환이 실패하면 handle 을 남기고 거짓을 돌려준다. 다음
/// 정리가 그 handle 로 다시 한다. 이미 돌려준 것을 다시 돌려주는 것은 효과가 없다.
pub(crate) fn finalize(
    ctx: &RunnerContext,
    workspace_id: u32,
    task_id: &str,
    expected: &Stored,
) -> bool {
    let settled = try_finalize(ctx, workspace_id, task_id, expected);
    if let Err(error) = &settled {
        warn_unreturned(workspace_id, task_id, error);
    }
    settled.is_ok()
}

fn warn_unreturned(workspace_id: u32, task_id: &str, error: &tasty_agent::AgentError) {
    tracing::warn!(%error, "agent task {task_id} (ws {workspace_id}): holdings not returned; its handle stays until a later cleanup returns them");
}

/// [`finalize`] 의 본문. 경고는 호출자가 남긴다.
fn try_finalize(
    ctx: &RunnerContext,
    workspace_id: u32,
    task_id: &str,
    expected: &Stored,
) -> tasty_agent::Result<()> {
    let scope = Scope::Global;
    let key = handle_key(task_id);
    let (id, wanted) = (task_id.to_string(), expected.clone());
    let now = super::now_ms();
    let deleted = ctx.settling(
        &[(workspace_id, task_id)],
        move |mem, ops| -> tasty_agent::Result<Option<Option<Task>>> {
            let current = match mem.get(&scope, &key)?.map(|entry| entry.value) {
                Some(MemoryValue::Json(value)) => Stored::of(&value),
                Some(_) => Stored {
                    run: None,
                    attempt: None,
                },
                None => return Ok(None),
            };
            if current != wanted {
                return Ok(None);
            }
            let mut ended = None;
            let task = TaskStore::new(&mut *mem, HOST_OWNER).get(workspace_id, &id)?;
            match task {
                Some(task) if matches!(task.state, TaskState::Running) => {}
                // 시작했는지 모르는 회차를 다시 시작하지 않는다.
                Some(task) if may_have_started(&task, current.attempt.as_deref()) => {
                    ended = Some(end_as_unknown(&mut *mem, workspace_id, &task, now)?);
                    release_own_holdings(mem, ops, workspace_id, &task.id)?;
                }
                Some(task) => release_own_holdings(mem, ops, workspace_id, &task.id)?,
                // 지워진 task 의 handle 이다. 그 task 에 이어진 풀 요소는 handle 과 함께 놓는다.
                None => ops.give_back_all(workspace_id, &id),
            }
            mem.delete(HOST_OWNER, &scope, &key, None)?;
            Ok(Some(ended))
        },
    )?;
    let Some(ended) = deleted else {
        return Ok(());
    };
    expected.remove_dir(&ctx.run_root);
    if ended.is_some() {
        ctx.fire_terminal_tasks(workspace_id, ended);
    }
    Ok(())
}

/// 프로세스 묶음을 끝내고 [`KILL_CONFIRM_WAIT`] 안에 끝난 것을 확인했는가. 시작 시각이 없는 기록은 같은
/// 프로세스인지 알 수 없어 기다리지 않는다.
pub(super) fn end_process(ctx: &RunnerContext, proc: RunProc) -> bool {
    if proc.started_at.is_none() {
        return true;
    }
    let deadline = Instant::now() + KILL_CONFIRM_WAIT;
    end_by(&Recorded::Process(proc), &ctx.run_root, deadline)
}

/// 묶음을 끝내고 `deadline` 까지 끝난 것을 확인했는가. 기한이 이미 지났어도 한 번은 확인한다. 신호를 보낼지
/// 판정하지 못했으면 기다리는 동안 다시 판정한다. 기한이 지난 뒤에는 새 신호를 보내지 않고 끝났는지만 본다.
fn end_by(run: &Recorded, root: &Path, deadline: Instant) -> bool {
    end_by_on(run, root, deadline, Instant::now, tasty_utils::time::sleep)
}

/// [`end_by`] 의 본문. 시각과 잠은 인자로 받는다.
pub(super) fn end_by_on(
    run: &Recorded,
    root: &Path,
    deadline: Instant,
    now: impl Fn() -> Instant,
    sleep: impl Fn(Duration),
) -> bool {
    let mut sent = run.terminate(root);
    loop {
        if run.has_ended(root) {
            return true;
        }
        let left = deadline.saturating_duration_since(now());
        if left.is_zero() {
            return false;
        }
        sleep(left.min(KILL_CONFIRM_STEP));
        if sent == Termination::Undecided && now() < deadline {
            sent = run.terminate(root);
        }
    }
}

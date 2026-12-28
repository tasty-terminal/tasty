//! 종결된 task 의 프로세스를 끝내고, 끝난 것을 확인한 뒤에 점유를 놓는다.
//!
//! 취소 등으로 task 가 종결돼도 Run·후처리 프로세스는 스스로 끝나지 않는다. 그 프로세스가 아직
//! 자원을 쓰고 있을 수 있어, 생사를 모르는 동안 같은 semaphore·lease 를 다른 task 에 넘기지
//! 않는다. 프로세스 묶음을 끝내고 종료를 확인한 다음 tick 에서 반환한다. Run 은 감독의 기록으로
//! ([`super::supervised`]), 후처리는 PID 와 시작 시각으로([`super::run_group`]) 판정한다.

use std::path::Path;

use serde_json::Value;
use tasty_agent::TaskId;
use tasty_agent::runner::{DispatchHandle, PollOutcome};
#[cfg(all(test, unix))]
use tasty_memory::MemoryStorage;
use tasty_memory::MemoryValue;

use super::run_group::{self, Liveness, Termination};
use super::supervised::SupervisedRun;
use super::supervised::recover::Judged;
use super::{HostExecutor, RUN_RESULT_LOST};

/// 저장한 handle 레코드에서 프로세스 시작 시각을 담는 키. handle 의 `kind`·`data` 옆에 둔다.
const HANDLE_STARTED_AT_FIELD: &str = "started_at";

/// 저장한 handle 레코드에서 실행 중인 전처리의 PID 와 시작 시각을 담는 키. handle 의 `kind`·`data` 옆에 둔다.
const HANDLE_PREPROCESS_FIELD: &str = "preprocess";

/// task 의 프로세스. 시작 시각이 없으면(읽기 실패) PID 생존만으로 판단한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunProc {
    pub(crate) pid: u32,
    pub(crate) started_at: Option<u64>,
}

impl RunProc {
    pub(crate) fn liveness(&self) -> Liveness {
        run_group::liveness(self.pid, self.started_at)
    }

    /// 같은 프로세스가 살아 있거나 이 호스트가 아직 지켜보는 묶음이 남았으면 묶음을 끝낸다.
    pub(crate) fn terminate(&self) -> Termination {
        run_group::terminate(self.pid, self.started_at)
    }

    /// 끝낸 묶음이 모두 끝났는가(리더와 남은 그룹 구성원).
    pub(crate) fn has_ended(&self) -> bool {
        run_group::has_ended(self.pid, self.started_at)
    }
}

/// 저장된 handle 이 가리키는 실행.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Recorded {
    /// 본 작업. 감독이 돌린다.
    Run(SupervisedRun),
    /// 전처리·후처리.
    Process(RunProc),
}

impl Recorded {
    /// 레코드 JSON 에서 실행을 읽는다. 전처리가 도는 동안 저장한 레코드면 전처리의 것이다.
    pub(crate) fn of(value: &Value) -> Option<Self> {
        let run = (!is_preparing(value)).then(|| SupervisedRun::of_record(value));
        match run.flatten() {
            Some(run) => Some(Self::Run(run)),
            None => process_of_record(value).map(Self::Process),
        }
    }

    pub(crate) fn proc(&self) -> RunProc {
        match self {
            Self::Run(run) => run.proc,
            Self::Process(proc) => *proc,
        }
    }

    /// 남은 것을 끝낸다. `root` 는 실행 폴더를 두는 곳이다.
    pub(crate) fn terminate(&self, root: &Path) -> Termination {
        match self {
            Self::Run(run) => run.terminate(root),
            Self::Process(proc) => proc.terminate(),
        }
    }

    pub(crate) fn has_ended(&self, root: &Path) -> bool {
        match self {
            Self::Run(run) => run.has_ended(root),
            Self::Process(proc) => proc.has_ended(),
        }
    }

    /// 실행이 남긴 폴더를 지운다. 전처리·후처리에는 없다.
    pub(crate) fn remove_dir(&self, root: &Path) {
        if let Self::Run(run) = self {
            run.remove_dir(root);
        }
    }
}

/// 프로세스 handle 이면 PID.
fn process_pid(handle: &DispatchHandle) -> Option<u32> {
    match handle {
        DispatchHandle::ShellProcess { pid } | DispatchHandle::PostprocessProcess { pid, .. } => {
            Some(*pid)
        }
        _ => None,
    }
}

/// 저장할 handle 값에 그 프로세스의 시작 시각을 붙인다. handle 을 읽는 쪽은 이 키를 무시한다.
pub(crate) fn with_started_at(
    mut value: MemoryValue,
    proc: Option<&RunProc>,
    handle: &DispatchHandle,
) -> MemoryValue {
    if let (MemoryValue::Json(Value::Object(obj)), Some(proc), Some(pid)) =
        (&mut value, proc, process_pid(handle))
        && proc.pid == pid
        && let Some(t) = proc.started_at
    {
        obj.insert(HANDLE_STARTED_AT_FIELD.into(), t.into());
    }
    value
}

/// 저장할 handle 값에 실행 중인 전처리의 프로세스를 붙인다.
pub(crate) fn with_preprocess(mut value: MemoryValue, proc: Option<RunProc>) -> MemoryValue {
    if let (MemoryValue::Json(Value::Object(obj)), Some(proc)) = (&mut value, proc) {
        let record = serde_json::json!({"pid": proc.pid, HANDLE_STARTED_AT_FIELD: proc.started_at});
        obj.insert(HANDLE_PREPROCESS_FIELD.into(), record);
    }
    value
}

/// 전처리가 도는 동안 저장한 레코드인가.
pub(crate) fn is_preparing(value: &Value) -> bool {
    value.get(HANDLE_PREPROCESS_FIELD).is_some()
}

/// 레코드 JSON 에서 프로세스를 읽는다. 전처리가 도는 동안 저장한 레코드면 전처리의 것이다.
pub(crate) fn process_of_record(value: &Value) -> Option<RunProc> {
    if let Some(preprocess) = value.get(HANDLE_PREPROCESS_FIELD) {
        return Some(RunProc {
            pid: u32::try_from(preprocess.get("pid")?.as_u64()?).ok()?,
            started_at: preprocess
                .get(HANDLE_STARTED_AT_FIELD)
                .and_then(Value::as_u64),
        });
    }
    let started_at = value.get(HANDLE_STARTED_AT_FIELD).and_then(Value::as_u64);
    let handle: DispatchHandle = serde_json::from_value(value.clone()).ok()?;
    Some(RunProc {
        pid: process_pid(&handle)?,
        started_at,
    })
}

/// 시험 전용. 저장된 handle 의 프로세스. 프로세스 handle 도 전처리 중의 handle 도 아니면 없다.
#[cfg(all(test, unix))]
pub(crate) fn stored_process(
    mem: &dyn MemoryStorage,
    workspace_id: u32,
    task_id: &str,
) -> Option<RunProc> {
    process_of_record(&super::read_handle(mem, workspace_id, task_id).ok()??)
}

/// 감독이 결과를 남기지 않고 끝났고 명령도 남아 있지 않다.
pub(super) fn run_result_lost(pid: u32) -> PollOutcome {
    PollOutcome::Lost(format!(
        "{RUN_RESULT_LOST}: the supervisor of the run (pid {pid}) ended without leaving its result"
    ))
}

impl HostExecutor {
    /// task 의 프로세스가 아직 살아 있으면 묶음을 끝내고 종료 대기에 넣는다(`true`). 살아 있는지 읽지
    /// 못했어도 종료 대기에 넣고 다음 tick 에 다시 판정한다. 결과를 얻은 Run 은 끝낼 것이 없다.
    pub(super) fn stop_run(&mut self, task_id: &TaskId) -> bool {
        let Some(proc) = self.run_procs.get(task_id).copied() else {
            return false;
        };
        let signalled = match self.end_task_process(task_id, proc) {
            Termination::NothingToEnd => return false,
            Termination::Signalled => {
                tracing::info!(
                    "agent task {task_id}: ended; stopping its process group (pid {}) before releasing its holdings",
                    proc.pid
                );
                true
            }
            Termination::Undecided => {
                tracing::warn!(
                    "agent task {task_id}: ended, but whether pid {} still runs could not be decided; its holdings stay until it can be",
                    proc.pid
                );
                false
            }
        };
        *self.stopping_runs.entry(task_id.clone()).or_default() |= signalled;
        true
    }

    /// 본 작업이면 감독의 기록으로, 아니면 PID 와 시작 시각으로 끝낸다.
    fn end_task_process(&mut self, task_id: &TaskId, proc: RunProc) -> Termination {
        self.stop_supervised(task_id)
            .unwrap_or_else(|| proc.terminate())
    }

    /// 종료 대기 중 점유를 놓아도 되는 task. 신호를 보낸 것은 종료를 확인했을 때, 판정하지 못했던 것은
    /// 끝낼 것이 없다고 판정했을 때다. 남은 것은 다음 tick 에 다시 본다.
    pub(super) fn stopped_runs(&mut self) -> Vec<TaskId> {
        let mut stopping = std::mem::take(&mut self.stopping_runs);
        let stopped = stopping
            .extract_if(|task_id, signalled| self.is_stopped(task_id, signalled))
            .map(|(task_id, _)| task_id)
            .collect();
        self.stopping_runs = stopping;
        stopped
    }

    fn is_stopped(&mut self, task_id: &TaskId, signalled: &mut bool) -> bool {
        let Some(proc) = self.run_procs.get(task_id).copied() else {
            return true;
        };
        if !*signalled {
            match self.end_task_process(task_id, proc) {
                Termination::NothingToEnd => return true,
                Termination::Undecided => return false,
                Termination::Signalled => *signalled = true,
            }
        }
        match self.supervised.get(task_id) {
            Some(watched) => watched.run.has_ended(&self.ctx.run_root),
            None => proc.has_ended(),
        }
    }

    /// 본 작업의 진행. 끝났으면 감독이 남긴 결과다. 지켜보는 감독이 없으면 기다린다. PID 만으로는 결과 불명으로
    /// 끝내지 않는다.
    pub(super) fn poll_run(&mut self, task_id: &TaskId) -> PollOutcome {
        let Some(watched) = self.supervised.get_mut(task_id) else {
            return PollOutcome::Active;
        };
        match watched.judge(&self.ctx, task_id) {
            Judged::Running => PollOutcome::Active,
            Judged::Ended(outcome) => outcome,
            Judged::Unread(error) => self.wait_unread(task_id, "its run", &error),
        }
    }

    /// 저장된 것을 읽지 못한 회차를 다음 조회까지 기다린다. 경고는 처음 읽지 못했을 때만 남긴다.
    pub(super) fn wait_unread(
        &mut self,
        task_id: &TaskId,
        what: &str,
        error: &dyn std::fmt::Display,
    ) -> PollOutcome {
        if self.unread.insert(task_id.clone()) {
            tracing::warn!(%error, "agent task {task_id}: {what} not read; it waits until it can be");
        } else {
            tracing::debug!(%error, "agent task {task_id}: {what} still not read");
        }
        PollOutcome::Active
    }

    /// 재시작 뒤 넘겨받은 회차의 프로세스를 기록한다. 취소하면 이 기록으로 끝낸다.
    pub(crate) fn adopt_process(&mut self, task_id: &TaskId, proc: RunProc) {
        self.run_procs.insert(task_id.clone(), proc);
    }
}

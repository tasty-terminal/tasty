//! 종결된 task 의 프로세스를 끝내고, 끝난 것을 확인한 뒤에 점유를 놓는다.
//!
//! 취소 등으로 task 가 종결돼도 Run·후처리 프로세스는 스스로 끝나지 않는다. 그 프로세스가 아직
//! 자원을 쓰고 있을 수 있어, 생사를 모르는 동안 같은 semaphore·lease 를 다른 task 에 넘기지
//! 않는다. 프로세스 묶음을 끝내고([`super::run_group`]) 종료를 확인한 다음 tick 에서 반환한다.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use tasty_agent::TaskId;
use tasty_agent::runner::{DispatchHandle, PollOutcome};
#[cfg(all(test, unix))]
use tasty_memory::MemoryStorage;
use tasty_memory::MemoryValue;

use super::run_group::{self, Liveness, Termination};
use super::{HostExecutor, RUN_RESULT_LOST};

/// 저장한 handle 레코드에서 프로세스 시작 시각을 담는 키. handle 의 `kind`·`data` 옆에 둔다.
pub(crate) const HANDLE_STARTED_AT_FIELD: &str = "started_at";

/// 저장한 handle 레코드에서 실행 중인 전처리의 PID 와 시작 시각을 담는 키. handle 의 `kind`·`data` 옆에 둔다.
const HANDLE_PREPROCESS_FIELD: &str = "preprocess";

/// task 의 프로세스. 시작 시각이 없으면(옛 레코드·읽기 실패) PID 생존만으로 판단한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunProc {
    pub(crate) pid: u32,
    pub(crate) started_at: Option<u64>,
}

impl RunProc {
    pub(crate) fn liveness(&self) -> Liveness {
        run_group::liveness(self.pid, self.started_at)
    }

    /// 같은 프로세스가 살아 있거나 이 호스트의 Run 이 아직 끝나지 않았으면 묶음을 끝낸다.
    pub(crate) fn terminate(&self) -> Termination {
        run_group::terminate(self.pid, self.started_at)
    }

    /// 끝낸 묶음이 모두 끝났는가(리더와 남은 그룹 구성원).
    pub(crate) fn has_ended(&self) -> bool {
        run_group::has_ended(self.pid, self.started_at)
    }
}

/// handle 의 PID 로 본 프로세스. 시작 시각은 같은 PID 의 기록(`known`)에서 얻는다.
pub(crate) fn proc_of(pid: u32, known: Option<RunProc>) -> RunProc {
    known.filter(|proc| proc.pid == pid).unwrap_or(RunProc {
        pid,
        started_at: None,
    })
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

/// 넘겨받은 Run 이 끝났고 저장된 결과가 없다.
pub(super) fn run_result_lost(pid: u32) -> PollOutcome {
    PollOutcome::Lost(format!(
        "{RUN_RESULT_LOST}: pid {pid} ended after a host restart and its exit status could not be collected"
    ))
}

/// 이 호스트의 watcher 가 `proc` 의 끝을 확인했는가. 그 뒤에 넘겨받은 다른 프로세스에는 적용하지 않는다.
fn end_is_confirmed(
    ends: &HashMap<TaskId, (RunProc, Arc<AtomicBool>)>,
    task_id: &TaskId,
    proc: &RunProc,
) -> bool {
    ends.get(task_id)
        .is_some_and(|(of, ended)| of == proc && ended.load(Ordering::Acquire))
}

impl HostExecutor {
    /// task 의 프로세스가 아직 살아 있으면 묶음을 끝내고 종료 대기에 넣는다(`true`). 살아 있는지 읽지
    /// 못했어도 종료 대기에 넣고 다음 tick 에 다시 판정한다. watcher 가 끝을 확인한 Run 은 끝낼 것이 없다.
    pub(super) fn stop_run(&mut self, task_id: &TaskId) -> bool {
        let Some(proc) = self.run_procs.get(task_id) else {
            return false;
        };
        if end_is_confirmed(&self.confirmed_ends, task_id, proc) {
            return false;
        }
        let signalled = match proc.terminate() {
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
                    "agent task {task_id}: ended, but the start time of pid {} could not be read; its holdings stay until it can be",
                    proc.pid
                );
                false
            }
        };
        *self.stopping_runs.entry(task_id.clone()).or_default() |= signalled;
        true
    }

    /// 종료 대기 중 점유를 놓아도 되는 task. 신호를 보낸 것은 종료를 확인했을 때, 판정하지 못했던 것은
    /// 끝낼 것이 없다고 판정했을 때다. 남은 것은 다음 tick 에 다시 본다.
    pub(super) fn stopped_runs(&mut self) -> Vec<TaskId> {
        let (procs, ends) = (&self.run_procs, &self.confirmed_ends);
        self.stopping_runs
            .extract_if(|task_id, signalled| {
                let Some(proc) = procs.get(task_id) else {
                    return true;
                };
                if !*signalled {
                    if end_is_confirmed(ends, task_id, proc) {
                        return true;
                    }
                    match proc.terminate() {
                        Termination::NothingToEnd => return true,
                        Termination::Undecided => return false,
                        Termination::Signalled => *signalled = true,
                    }
                }
                proc.has_ended()
            })
            .map(|(task_id, _)| task_id)
            .collect()
    }

    /// 재시작 뒤 넘겨받은 Run 의 프로세스가 살아 있는가. 넘겨받은 기록이 없으면 PID 만 본다.
    pub(super) fn restored_run_liveness(&self, pid: u32) -> Liveness {
        let started_at = self
            .run_procs
            .values()
            .find(|p| p.pid == pid)
            .and_then(|p| p.started_at);
        run_group::liveness(pid, started_at)
    }

    /// 이 executor 가 띄우지 않은 Run(재시작 뒤 넘겨받은 것)의 진행. 같은 프로세스가 살아 있거나 앞 watcher 가
    /// 출력을 모으는 동안 기다리고, 끝났으면 그 watcher 가 저장한 결과를 쓴다. 저장된 결과가 없으면 종료 코드를
    /// 받을 수 없으므로(부모가 아니다) 결과 불명이다. 시작 시각이나 결과를 읽지 못했으면 다음 조회에 다시 읽는다.
    pub(super) fn poll_restored_run(&mut self, ws: u32, task_id: &TaskId, pid: u32) -> PollOutcome {
        match self.restored_run_liveness(pid) {
            Liveness::Running => return PollOutcome::Active,
            Liveness::Unknown => {
                let error = format!("the start time of pid {pid} could not be read");
                return self.wait_unread(task_id, "process start time", &error);
            }
            Liveness::Ended => {}
        }
        if self.ctx.task_waker_hub.is_collecting(ws, task_id, pid) {
            return PollOutcome::Active;
        }
        let proc = proc_of(pid, self.run_procs.get(task_id).copied());
        match super::load_run_result(&self.ctx, ws, task_id, proc) {
            Ok(Some(outcome)) => outcome,
            Ok(None) => run_result_lost(pid),
            Err(error) => self.wait_unread(task_id, "run result", &error),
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

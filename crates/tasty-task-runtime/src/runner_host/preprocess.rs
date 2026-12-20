//! 전처리 — 본 작업을 시작하기 전에 task 가 선언한 CLI 하나를 실행한다.
//!
//! 전처리가 도는 동안 러너는 [`DispatchHandle::AwaitDispatchAnswer`] 를 든다. 전처리가 0 으로
//! 끝나면 여기서 본 작업을 시작하고 그 handle 로 이어 간다(늦은 응답을 잇는 것과 같은 길). 0 이
//! 아닌 종료·시간 초과·시작 실패면 본 작업을 시작하지 않고 회차가 실패한다.
//!
//! 프로세스 실행·시간 제한·묶음 종료는 후처리와 같은 실행기를 쓴다. 출력은 쓰지 않고 stderr 의
//! 끝부분만 실패 사유에 싣는다. 진행은 이 executor 에만 있어, 전처리 도중 호스트가 다시 뜨면
//! 회차는 결과 불명으로 끝난다(전처리를 다시 실행하지 않는다).
//!
//! 취소하면 프로세스가 끝난 것을 확인한 tick 에 점유를 놓는다. 이 executor 밖의 정리(러너가 꺼진 동안의
//! 취소, 재시작)도 확인할 수 있게 저장하는 handle 에 프로세스를 함께 적는다.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tasty_agent::runner::{DispatchHandle, PollOutcome};
use tasty_agent::task::postprocess::{
    PostprocessCause, PostprocessOutcome, PostprocessReport, StdoutFormat, StdoutSpec,
};
use tasty_agent::task::preprocess::{PREPROCESS_FAILED, PreprocessSpec, stdin_document};
use tasty_agent::{Task, TaskId, TaskState, TaskStore};
use tasty_memory::HOST_OWNER;

use super::dispatch::DispatchFailure;
use super::postprocess::process;
use super::{DISPATCH_OUTCOME_UNKNOWN, HostExecutor, RunProc, dispatch_attempt, run_group};

/// 러너가 드는 handle 의 `ipc_method` 자리에 적는 이름.
pub(super) const HANDLE_METHOD: &str = "preprocess";
/// 실패 사유에 싣는 stderr 끝부분의 길이(바이트).
const STDERR_IN_MESSAGE: usize = 2048;
static RESULT_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// 시험용: 전처리 감시 스레드의 스택 크기. 줄 수 없는 크기면 스레드를 만들지 못한다.
    pub(crate) static WATCHER_STACK: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// 실행 중인 전처리 하나. 버려지면 프로세스 묶음을 끝낸다.
pub(super) struct Flight {
    result: Arc<Mutex<Option<Result<(), String>>>>,
    stop: Arc<AtomicU8>,
    /// 스레드가 묶음에 종료 신호를 보내고 리더를 회수했다.
    done: Arc<AtomicBool>,
    proc: RunProc,
    /// 전처리가 끝난 뒤 시작할 본 작업. 입력 해석을 마친 회차의 task 다. 앞 호스트가 남긴 전처리면 없다.
    task: Option<Task>,
}

impl Flight {
    fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// 묶음이 비었는가. 리더를 회수했어도 구성원이 남았으면 Run 처럼 묶음에 신호를 보내고 기다린다.
    /// 시작 시각을 읽지 못했으면 묶음을 확인할 수 없어 리더의 회수로 판단한다.
    fn ended(&self) -> bool {
        if !self.is_done() {
            return false;
        }
        if self.proc.started_at.is_none() || self.proc.has_ended() {
            return true;
        }
        self.proc.terminate();
        false
    }
}

/// executor 가 소유한 전처리들.
#[derive(Default)]
pub(super) struct PreprocessRuns {
    active: HashMap<TaskId, Flight>,
    /// 취소를 요청했고 종료를 기다리는 것. 종료를 확인한 뒤에야 점유를 놓는다.
    cancelling: HashMap<TaskId, Flight>,
}

impl PreprocessRuns {
    /// 실행 중인 전처리의 프로세스.
    pub(super) fn process(&self, task_id: &TaskId) -> Option<RunProc> {
        self.active.get(task_id).map(|flight| flight.proc)
    }

    /// task 를 놓는다. 전처리가 아직 끝나지 않았으면 끝내라고 하고 `true` 를 돌려준다. 그때는 종료를
    /// 확인할 때까지 점유를 놓지 않는다([`Self::terminated`]).
    pub(super) fn cancel(&mut self, task_id: &TaskId) -> bool {
        let Some(flight) = self.active.remove(task_id) else {
            return self.cancelling.contains_key(task_id);
        };
        if flight.ended() {
            return false;
        }
        flight
            .stop
            .store(process::STOP_CANCELLED, Ordering::Release);
        self.cancelling.insert(task_id.clone(), flight);
        true
    }

    /// 취소한 전처리 중 종료를 확인한 task.
    pub(super) fn terminated(&mut self) -> Vec<TaskId> {
        self.cancelling
            .extract_if(|_, flight| flight.ended())
            .map(|(task_id, _)| task_id)
            .collect()
    }

    pub(super) fn stop_all(&self) {
        for flight in self.active.values() {
            flight.stop.store(process::STOP_RUNNER, Ordering::Release);
        }
    }

    /// 아직 끝나지 않은 전처리의 수. 앞 호스트가 남긴 것도 센다.
    pub(super) fn left(&self) -> usize {
        self.active
            .values()
            .chain(self.cancelling.values())
            .filter(|flight| !flight.ended())
            .count()
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        // 끝난 실행에는 효과가 없다. executor 가 사라질 때 남은 프로세스를 끝낸다.
        let _unchanged = self.stop.compare_exchange(
            process::STOP_NONE,
            process::STOP_RUNNER,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        if let Some(started_at) = self.proc.started_at {
            run_group::unwatch(self.proc.pid, started_at);
        }
    }
}

/// 앞 호스트의 요청이나 전처리를 기다리던 회차가 결과 불명으로 끝나는 사유.
pub(crate) fn lost_by_restart(ipc_method: &str) -> String {
    format!(
        "{DISPATCH_OUTCOME_UNKNOWN}: '{ipc_method}' had started but had not answered \
         before the host restarted; check whether it took effect before retrying"
    )
}

/// 시간 초과나 취소로 멈춘 실행인가. 그때도 먼저 끝난 리더의 종료 코드가 보고에 남을 수 있다.
fn was_stopped(report: &PostprocessReport) -> bool {
    matches!(
        report.cause(),
        Some(PostprocessCause::Timeout | PostprocessCause::Cancelled)
    )
}

/// 실패한 실행의 사유. stderr 의 끝부분을 붙인다.
fn failure(report: &PostprocessReport) -> String {
    let what = match (&report.outcome, report.exit_code) {
        (PostprocessOutcome::Failed { message, .. }, Some(0) | None) => message.clone(),
        (_, Some(code)) => format!("exited with code {code}"),
        (PostprocessOutcome::Collected { .. }, None) => "ended without an exit code".to_string(),
    };
    let stderr = report.stderr.as_deref().unwrap_or("").trim();
    if stderr.is_empty() {
        return format!("{PREPROCESS_FAILED}: {what}");
    }
    let mut from = stderr.len().saturating_sub(STDERR_IN_MESSAGE);
    while !stderr.is_char_boundary(from) {
        from += 1;
    }
    format!("{PREPROCESS_FAILED}: {what}; stderr: {}", &stderr[from..])
}

#[cfg(all(test, unix))]
impl HostExecutor {
    /// 이 executor 의 전처리가 모두 리더를 회수하고 결과를 냈는가.
    pub(crate) fn preparations_reported(&self) -> bool {
        self.preprocesses
            .active
            .values()
            .chain(self.preprocesses.cancelling.values())
            .all(Flight::is_done)
    }
}

impl HostExecutor {
    /// 전처리를 시작하고 그것을 기다리는 handle 을 돌려준다. `task` 는 입력 해석을 마친 것이다.
    pub(super) fn start_preprocess(
        &mut self,
        task: &Task,
        spec: &PreprocessSpec,
    ) -> Result<DispatchHandle, String> {
        let stdin = serde_json::to_vec(&stdin_document(task))
            .map_err(|e| format!("{PREPROCESS_FAILED}: input could not be written as JSON: {e}"))?;
        let mut env = super::child_env::inherited();
        env.extend(super::report::input_env(task));
        let request = process::ProcessRequest {
            command: spec.command.clone(),
            cwd: spec.cwd.as_ref().map(PathBuf::from),
            stdin,
            stdout: StdoutSpec {
                format: StdoutFormat::Text,
                pointer: None,
            },
            timeout: Duration::from_millis(spec.timeout_ms),
            run: 1,
            env,
        };
        let started = process::spawn(request).map_err(|report| failure(&report))?;
        let pid = started.pid;
        // 프로세스를 회수하기 전이라 PID 가 다른 프로세스에 쓰이지 않는다.
        let proc = RunProc {
            pid,
            started_at: tasty_agent::platform::process_start::start_time(pid),
        };
        if let Some(started_at) = proc.started_at {
            run_group::watch(pid, started_at);
        }
        let result = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicU8::new(process::STOP_NONE));
        let done = Arc::new(AtomicBool::new(false));
        let (cell, flag, ended) = (result.clone(), stop.clone(), done.clone());
        // 스레드를 만들지 못하면 버려지면서 위의 등록을 지운다.
        let flight = Flight {
            result,
            stop,
            done,
            proc,
            task: Some(task.clone()),
        };
        let hub = self.ctx.task_waker_hub.clone();
        let ws = task.workspace_id;
        // 스레드를 만들지 못하면 프로세스는 Started 의 drop 에서 정리된다.
        let watcher = thread::Builder::new().name(format!("agent-preprocess-pid{pid}"));
        #[cfg(test)]
        let watcher = match WATCHER_STACK.get() {
            Some(size) => watcher.stack_size(size),
            None => watcher,
        };
        watcher
            .spawn(move || {
                let report = started.wait(&flag);
                // 출력은 쓰지 않으므로 출력의 문제는 실패로 보지 않는다.
                let outcome = match report.exit_code {
                    Some(0) if !was_stopped(&report) => Ok(()),
                    _ => Err(failure(&report)),
                };
                *tasty_utils::poison::recover_mutex(
                    cell.lock(),
                    "agent preprocess result cell",
                    &RESULT_POISON_REPORTED,
                ) = Some(outcome);
                ended.store(true, Ordering::Release);
                hub.wake_runner(ws);
            })
            .map_err(|e| format!("{PREPROCESS_FAILED}: watcher thread: {e}"))?;
        self.preprocesses.active.insert(task.id.clone(), flight);
        Ok(DispatchHandle::AwaitDispatchAnswer {
            workspace_id: task.workspace_id,
            task_id: task.id.clone(),
            ipc_method: HANDLE_METHOD.to_string(),
        })
    }

    /// 앞 호스트가 남긴 전처리의 종료를 이어서 확인한다. 끝나면 회차는 결과 불명으로 끝난다.
    pub(crate) fn restore_preparation(&mut self, task_id: &TaskId, proc: RunProc) {
        self.preprocesses.active.insert(
            task_id.clone(),
            Flight {
                result: Default::default(),
                stop: Arc::new(AtomicU8::new(process::STOP_NONE)),
                done: Arc::new(AtomicBool::new(true)),
                proc,
                task: None,
            },
        );
    }

    /// 저장소의 task 가 아직 `task` 의 회차로 도는가. 그 사이 취소되거나 재시도됐을 수 있다.
    fn still_runs(&self, task: &Task) -> tasty_agent::Result<bool> {
        let (seq, ws, id) = (
            self.ctx.agent_seq.clone(),
            task.workspace_id,
            task.id.clone(),
        );
        let stored = self
            .ctx
            .with_memory(move |mem| TaskStore::new(mem, HOST_OWNER, seq.as_ref()).get(ws, &id))?;
        Ok(stored.is_some_and(|now| {
            matches!(now.state, TaskState::Running)
                && now.attempt.map(|a| a.id) == dispatch_attempt(task)
        }))
    }

    /// 기다리는 전처리가 있으면 그 poll 결과. 끝났으면 본 작업을 시작해 그 handle 로 이어 간다.
    pub(super) fn poll_preprocess(
        &mut self,
        workspace_id: u32,
        task_id: &TaskId,
    ) -> Option<PollOutcome> {
        let flight = self.preprocesses.active.get(task_id)?;
        let Some(task) = flight.task.clone() else {
            if !flight.ended() {
                return Some(PollOutcome::Active);
            }
            return Some(PollOutcome::Lost(lost_by_restart(HANDLE_METHOD)));
        };
        if !flight.is_done() {
            return Some(PollOutcome::Active);
        }
        let finished = tasty_utils::poison::recover_mutex(
            flight.result.lock(),
            "agent preprocess result cell",
            &RESULT_POISON_REPORTED,
        )
        .clone();
        match finished {
            Some(Ok(())) => {}
            // 남겨 둔 기록으로 묶음이 빈 것을 확인한 뒤 점유를 놓는다([`PreprocessRuns::cancel`]).
            Some(Err(e)) => return Some(PollOutcome::Failed(e)),
            None => return Some(PollOutcome::Active),
        }
        // dispatch 처럼 표시한 뒤에 task 를 읽는다. 러너 밖의 정리는 저장된 전처리 handle 만 보므로, 본 작업의
        // handle 을 저장할 때까지 이 표시가 점유를 놓지 않게 한다.
        let _starting = self.ctx.task_waker_hub.begin_start(workspace_id, task_id);
        match self.still_runs(&task) {
            Ok(true) => {}
            // 다음 tick 이 종결이나 재시도를 보고 이 회차를 놓는다.
            Ok(false) => return Some(PollOutcome::Active),
            Err(error) => {
                tracing::warn!(%error, "agent task {task_id}: not read after its preprocess; its command waits");
                return Some(PollOutcome::Active);
            }
        }
        self.preprocesses.active.remove(task_id);
        Some(match self.dispatch_command(&task) {
            Err(DispatchFailure::Permanent(e) | DispatchFailure::NothingRan(e)) => {
                PollOutcome::Failed(e)
            }
            Ok(DispatchHandle::ReduceImmediate(r) | DispatchHandle::CustomImmediate(r)) => {
                PollOutcome::Done(r)
            }
            Ok(DispatchHandle::ImmediateFail(e)) => PollOutcome::Failed(e),
            Ok(handle) => {
                // 재시작 뒤에는 본 작업의 handle 로 복원하도록 저장된 handle 을 바꾼다.
                let attempt = dispatch_attempt(&task);
                self.persist_handle(workspace_id, task_id, &handle, attempt.as_deref());
                // 응답을 기다리는 handle(agent 새 세션)은 그 대기가 스스로 이어 간다.
                if !matches!(handle, DispatchHandle::AwaitDispatchAnswer { .. }) {
                    self.late.continued.insert(task_id.clone(), handle.clone());
                }
                self.poll_task_handle(task_id, &handle)
            }
        })
    }
}

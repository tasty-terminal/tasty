//! 전처리 — 본 작업을 시작하기 전에 task 가 선언한 CLI 하나를 실행한다.
//!
//! 전처리가 도는 동안 러너는 [`DispatchHandle::AwaitDispatchAnswer`] 를 든다. 전처리가 0 으로
//! 끝나면 여기서 본 작업을 시작하고 그 handle 로 이어 간다(늦은 응답을 잇는 것과 같은 길). 0 이
//! 아닌 종료·시간 초과·시작 실패면 본 작업을 시작하지 않고 회차가 실패한다.
//!
//! 프로세스 실행·시간 제한·묶음 종료는 후처리와 같은 실행기를 쓴다. 출력은 쓰지 않고 stderr 의
//! 끝부분만 실패 사유에 싣는다. 진행은 이 executor 에만 있어, 전처리 도중 호스트가 다시 뜨면
//! 회차는 결과 불명으로 끝난다(전처리를 다시 실행하지 않는다).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tasty_agent::runner::{DispatchHandle, PollOutcome};
use tasty_agent::task::postprocess::{
    PostprocessOutcome, PostprocessReport, StdoutFormat, StdoutSpec,
};
use tasty_agent::task::preprocess::{PREPROCESS_FAILED, PreprocessSpec, stdin_document};
use tasty_agent::{Task, TaskId};

use super::dispatch::DispatchFailure;
use super::postprocess::process;
use super::{HostExecutor, dispatch_attempt};

/// 러너가 드는 handle 의 `ipc_method` 자리에 적는 이름.
pub(super) const HANDLE_METHOD: &str = "preprocess";
/// 실패 사유에 싣는 stderr 끝부분의 길이(바이트).
const STDERR_IN_MESSAGE: usize = 2048;
static RESULT_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 실행 중인 전처리 하나. 버려지면 프로세스 묶음을 끝낸다.
pub(super) struct Flight {
    result: Arc<Mutex<Option<Result<(), String>>>>,
    stop: Arc<AtomicU8>,
    /// 전처리가 끝난 뒤 시작할 본 작업. 입력 해석을 마친 회차의 task 다.
    task: Task,
}

impl Flight {
    /// 그만둔다. 스레드가 프로세스 묶음을 끝낸다.
    pub(super) fn cancel(self) {
        self.stop.store(process::STOP_CANCELLED, Ordering::Release);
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
    }
}

/// 실패한 실행의 사유. stderr 의 끝부분을 붙인다.
fn failure(report: &PostprocessReport) -> String {
    let what = match (&report.outcome, report.exit_code) {
        (_, Some(code)) => format!("exited with code {code}"),
        (PostprocessOutcome::Failed { message, .. }, None) => message.clone(),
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
        let result = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicU8::new(process::STOP_NONE));
        let (cell, flag) = (result.clone(), stop.clone());
        let hub = self.ctx.task_waker_hub.clone();
        let ws = task.workspace_id;
        // 스레드를 만들지 못하면 프로세스는 Started 의 drop 에서 정리된다.
        thread::Builder::new()
            .name(format!("agent-preprocess-pid{pid}"))
            .spawn(move || {
                let report = started.wait(&flag);
                // 출력은 쓰지 않는다. 종료 코드만 본다.
                let outcome = match report.exit_code {
                    Some(0) => Ok(()),
                    _ => Err(failure(&report)),
                };
                *tasty_utils::poison::recover_mutex(
                    cell.lock(),
                    "agent preprocess result cell",
                    &RESULT_POISON_REPORTED,
                ) = Some(outcome);
                hub.wake_runner(ws);
            })
            .map_err(|e| format!("{PREPROCESS_FAILED}: watcher thread: {e}"))?;
        self.preprocesses.insert(
            task.id.clone(),
            Flight {
                result,
                stop,
                task: task.clone(),
            },
        );
        Ok(DispatchHandle::AwaitDispatchAnswer {
            workspace_id: task.workspace_id,
            task_id: task.id.clone(),
            ipc_method: HANDLE_METHOD.to_string(),
        })
    }

    /// 기다리는 전처리가 있으면 그 poll 결과. 끝났으면 본 작업을 시작해 그 handle 로 이어 간다.
    pub(super) fn poll_preprocess(
        &mut self,
        workspace_id: u32,
        task_id: &TaskId,
    ) -> Option<PollOutcome> {
        let flight = self.preprocesses.get(task_id)?;
        let finished = tasty_utils::poison::recover_mutex(
            flight.result.lock(),
            "agent preprocess result cell",
            &RESULT_POISON_REPORTED,
        )
        .take();
        let Some(finished) = finished else {
            return Some(PollOutcome::Active);
        };
        let task = self.preprocesses.remove(task_id)?.task.clone();
        if let Err(e) = finished {
            return Some(PollOutcome::Failed(e));
        }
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

//! 셸을 실행하는 reduce(custom 전략). 셸은 언제 끝날지 모르므로 러너 스레드가 아니라 따로 띄운 스레드에서
//! 기다린다. 그동안 러너는 [`DispatchHandle::AwaitDispatchAnswer`] 를 들고 같은 workspace 의 다른 task 를 진행한다.
//!
//! 결과는 이 executor 에만 온다. 호스트가 꺼지거나 러너가 멈추면 셸이 무엇을 했는지 알 수 없으므로, 남은 handle 을
//! 보는 정리가 그 회차를 다시 실행하지 않고 결과 불명으로 끝낸다.
//!
//! 셸의 PID 를 받지 못해 취소해도 셸은 끝내지 않는다. 취소 상태는 바로 반영되지만, 셸이 아직 자원을 쓰고 있을 수
//! 있어 점유와 저장된 handle 은 셸이 끝난 것을 확인한 tick 에 놓는다. 그 셸의 결과는 버린다.

use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::Value;
use tasty_agent::runner::{DispatchHandle, PollOutcome};
use tasty_agent::task::report::ReportSource;
use tasty_agent::{
    ReducerStrategy, Task, TaskId, TaskResult, TypedReducerInput, reduce_typed,
    run_custom_shell_with_env,
};

use super::{HostExecutor, report};

/// 이 대기의 handle 이 싣는 이름. 결과 불명 사유에 나온다.
const HANDLE_METHOD: &str = "reduce";

static RESULT_POISON_REPORTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

type ResultCell = Arc<Mutex<Option<Result<Value, String>>>>;

/// 셸을 기다리는 스레드와 그 결과 칸.
pub(super) struct ReduceShell {
    result: ResultCell,
    thread: thread::JoinHandle<()>,
    /// task 가 셸보다 먼저 종결됐다. 결과를 쓰지 않고 셸이 끝나기만 기다린다.
    abandoned: bool,
}

impl ReduceShell {
    /// 셸이 끝났는가. 결과를 둔 스레드는 러너를 깨운 뒤에 끝나므로, 깨어난 tick 이 놓치지 않게 결과도 본다.
    fn has_ended(&self) -> bool {
        self.thread.is_finished()
            || tasty_utils::poison::recover_mutex(
                self.result.lock(),
                "agent reduce result cell",
                &RESULT_POISON_REPORTED,
            )
            .is_some()
    }
}

impl HostExecutor {
    /// 셸을 기다릴 스레드를 띄우고, 그 결과를 기다리는 handle 을 돌려준다.
    pub(super) fn start_reduce_shell(
        &mut self,
        task: &Task,
        strategy: &ReducerStrategy,
        records: Vec<TypedReducerInput>,
    ) -> Result<DispatchHandle, String> {
        let result = ResultCell::default();
        let (cell, strategy) = (result.clone(), strategy.clone());
        let env = report::report_env(task, ReportSource::ReduceCustom);
        let conflict = task.contract.merge_conflict();
        let (hub, ws) = (self.ctx.task_waker_hub.clone(), task.workspace_id);
        let thread = thread::Builder::new()
            .name(format!("agent-reduce-{}", task.id))
            .spawn(move || {
                let merged = reduce_typed(&strategy, &records, conflict, |command, stdin| {
                    run_custom_shell_with_env(command, stdin, &env)
                });
                *tasty_utils::poison::recover_mutex(
                    cell.lock(),
                    "agent reduce result cell",
                    &RESULT_POISON_REPORTED,
                ) = Some(merged);
                hub.wake_runner(ws);
            })
            .map_err(|e| format!("Reduce: shell thread: {e}"))?;
        let shell = ReduceShell {
            result,
            thread,
            abandoned: false,
        };
        self.late.reduces.insert(task.id.clone(), shell);
        Ok(DispatchHandle::AwaitDispatchAnswer {
            workspace_id: task.workspace_id,
            task_id: task.id.clone(),
            ipc_method: HANDLE_METHOD.to_string(),
        })
    }

    /// 종결된 task 의 reduce 셸이 아직 돌고 있으면 종료 대기에 넣는다(`true`). 기다리는 동안 저장된 handle 이
    /// 남아 있어 다른 정리가 점유를 먼저 놓지 않고, 같은 task 의 다음 회차도 시작하지 않는다.
    pub(super) fn await_reduce_end(&mut self, task_id: &TaskId) -> bool {
        let Some(shell) = self.late.reduces.get_mut(task_id) else {
            return false;
        };
        if shell.has_ended() {
            return false;
        }
        if !shell.abandoned {
            tracing::info!(
                "agent task {task_id}: ended while its reduce shell runs; its holdings stay until the shell ends"
            );
            shell.abandoned = true;
        }
        true
    }

    /// 종료 대기 중 셸이 끝나 점유를 놓아도 되는 task.
    pub(super) fn ended_reduces(&self) -> Vec<TaskId> {
        let shells = self.late.reduces.iter();
        shells
            .filter(|(_, shell)| shell.abandoned && shell.has_ended())
            .map(|(task_id, _)| task_id.clone())
            .collect()
    }

    /// 기다리는 reduce 셸이 있으면 그 poll 결과. 종료 대기 중인 셸의 결과는 쓰지 않는다.
    pub(super) fn poll_reduce(&mut self, task_id: &TaskId) -> Option<PollOutcome> {
        let shell = self.late.reduces.get(task_id)?;
        if shell.abandoned {
            return Some(PollOutcome::Active);
        }
        // 끝났는지를 먼저 본다. 결과를 둔 뒤에 끝나므로, 끝났는데 결과가 없으면 결과 없이 끝난 것이다.
        let ended = shell.thread.is_finished();
        let merged = tasty_utils::poison::recover_mutex(
            shell.result.lock(),
            "agent reduce result cell",
            &RESULT_POISON_REPORTED,
        )
        .take();
        let outcome = match merged {
            Some(Ok(value)) => PollOutcome::Done(TaskResult {
                exit_code: None,
                output: Some(value),
                error: None,
            }),
            Some(Err(e)) => PollOutcome::Failed(e),
            None if ended => {
                PollOutcome::Failed("Reduce: the shell thread ended without a result".to_string())
            }
            None => return Some(PollOutcome::Active),
        };
        self.late.reduces.remove(task_id);
        Some(outcome)
    }
}

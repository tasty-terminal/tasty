//! 후처리 실행의 host 쪽 — 시작 기록, 프로세스 보관, 결과 영속, 취소, 재시작 복원.
//!
//! 프로세스 실행과 출력 수집은 작업 스레드에서 하며 저장소 잠금을 잡지 않는다. 잠금은 시작
//! 기록과 결과 영속에만 짧게 쓴다.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod host_watch;
pub(crate) mod process;

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread;
use std::time::Duration;

use tasty_agent::task::postprocess::{
    PostprocessCause, PostprocessPhase, PostprocessReport, stdin_document,
};

use super::*;

/// 후처리 실행 결과 키. 재시작 때 `Started` 실행의 결과를 찾는 데 쓴다.
pub(crate) const POSTPROCESS_RESULT_KEY_PREFIX: &str = "tasty.agent.postprocess_result.";

pub(crate) fn postprocess_result_key(task_id: &str) -> String {
    format!("{POSTPROCESS_RESULT_KEY_PREFIX}{task_id}")
}

/// 시간 초과나 취소로 멈춘 실행인가. 그때도 먼저 끝난 리더의 종료 코드가 보고에 남을 수 있다.
pub(super) fn was_stopped(report: &PostprocessReport) -> bool {
    matches!(
        report.cause(),
        Some(PostprocessCause::Timeout | PostprocessCause::Cancelled)
    )
}

/// 실행 중인 후처리 하나.
struct Entry {
    task_id: TaskId,
    stop: Arc<AtomicU8>,
    report: Arc<Mutex<Option<PostprocessReport>>>,
    /// 작업 스레드가 프로세스를 정리하고 보고를 만들었다.
    done: Arc<AtomicBool>,
    proc: RunProc,
    _watcher: thread::JoinHandle<()>,
}

impl Entry {
    /// 묶음이 비었는가. 리더를 회수했어도 구성원이 남았으면 전처리처럼 묶음에 신호를 보내고 기다린다.
    /// 시작 시각을 읽지 못했으면 묶음을 확인할 수 없어 리더의 회수로 판단한다.
    fn ended(&self) -> bool {
        if !self.done.load(Ordering::Acquire) {
            return false;
        }
        if self.proc.started_at.is_none() || self.proc.has_ended() {
            return true;
        }
        self.proc.terminate();
        false
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(started_at) = self.proc.started_at {
            run_group::unwatch(self.proc.pid, started_at);
        }
    }
}

/// executor 가 소유한 후처리 실행들.
#[derive(Default)]
pub(crate) struct PostprocessRuns {
    /// pid 별 실행 중인 후처리.
    active: HashMap<u32, Entry>,
    /// 취소를 요청했고 종료를 기다리는 실행. 종료를 확인한 뒤에야 점유 자원을 놓는다.
    cancelling: Vec<Entry>,
}

static POSTPROCESS_CELL_POISON_REPORTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

impl PostprocessRuns {
    /// 이 executor 가 띄운 실행이면 그 보고. 아니면 `None`. 시간 초과로 끝낸 실행은 묶음이 빌 때까지 보고를 내지
    /// 않는다. 그동안 점유를 쥐고 다음 실행도 시작하지 않는다. 스스로 끝난 실행은 기다리지 않는다.
    fn poll(&mut self, pid: u32) -> Option<PollOutcome> {
        let entry = self.active.get(&pid)?;
        let mut report = tasty_utils::poison::recover_mutex(
            entry.report.lock(),
            "agent postprocess result cell",
            &POSTPROCESS_CELL_POISON_REPORTED,
        );
        let stopping = report.as_ref().is_some_and(was_stopped) && !entry.ended();
        let taken = if stopping { None } else { report.take() };
        drop(report);
        Some(match taken {
            Some(report) => {
                self.active.remove(&pid);
                PollOutcome::Postprocessed(report)
            }
            None => PollOutcome::Active,
        })
    }

    /// task 가 종결됐다. 진행 중인 실행이 있으면 취소를 요청하고 `true` 를 돌려준다. 그때는
    /// 종료를 확인할 때까지 점유 자원을 놓지 않는다([`Self::terminated`]).
    pub(crate) fn cancel(&mut self, task_id: &TaskId) -> bool {
        let Some(pid) = self
            .active
            .iter()
            .find(|(_, e)| &e.task_id == task_id)
            .map(|(pid, _)| *pid)
        else {
            return self.cancelling.iter().any(|e| &e.task_id == task_id);
        };
        let Some(entry) = self.active.remove(&pid) else {
            return false;
        };
        if entry.ended() {
            return false;
        }
        entry.stop.store(process::STOP_CANCELLED, Ordering::Release);
        self.cancelling.push(entry);
        true
    }

    /// 취소한 실행 중 종료를 확인한 task.
    pub(crate) fn terminated(&mut self) -> Vec<TaskId> {
        let (done, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.cancelling)
            .into_iter()
            .partition(Entry::ended);
        self.cancelling = waiting;
        done.into_iter().map(|e| e.task_id.clone()).collect()
    }
}

/// runner 가 멈출 때 전처리·후처리 작업 스레드가 프로세스 그룹을 끝내고 보고를 저장하기를 기다리는
/// 상한. 그룹 종료 뒤 파이프 EOF 를 기다리는 2초에 저장 시간을 더한 값이다. 보통은 수십 ms 안에
/// 끝나며, 넘으면 기다리지 않고 경고한다.
const RUNNER_STOP_WAIT: Duration = Duration::from_secs(3);

impl PostprocessRuns {
    fn stop_all(&self) {
        for e in self.active.values() {
            e.stop.store(process::STOP_RUNNER, Ordering::Release);
        }
    }

    /// 아직 끝나지 않은 후처리 수.
    fn left(&self) -> usize {
        self.active
            .values()
            .chain(&self.cancelling)
            .filter(|e| !e.ended())
            .count()
    }
}

impl HostExecutor {
    /// runner 가 멈추면 이 executor 가 띄운 전처리와 후처리를 모두 중단하고, 그룹 종료와 보고 저장을
    /// [`RUNNER_STOP_WAIT`] 까지 기다린다. 앱 종료 때 프로세스가 끝나기 전에 그룹을 끝내고, 그
    /// 프로세스가 남은 동안 다음 runner 가 시작하지 않게 하기 위해서다. 중단한 실행은 자동으로 다시
    /// 실행하지 않으며, 후처리의 보고가 저장되기 전에 호스트가 끝나면 재시작 뒤 결과 불명으로 끝난다.
    /// 기다리는 기한을 돌려준다. 다시 불러도 기한은 늘지 않는다.
    pub(crate) fn stop_children(&mut self) -> std::time::Instant {
        self.preprocesses.stop_all();
        self.postprocess.stop_all();
        let deadline = *self
            .stop_deadline
            .get_or_insert_with(|| std::time::Instant::now() + RUNNER_STOP_WAIT);
        loop {
            let left = self.preprocesses.left() + self.postprocess.left();
            if left == 0 {
                return deadline;
            }
            if std::time::Instant::now() >= deadline {
                tracing::warn!(
                    left,
                    "preprocess and postprocess runs did not stop before the runner shutdown wait ran out"
                );
                return deadline;
            }
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for HostExecutor {
    fn drop(&mut self) {
        self.stop_children();
        self.keep_unsaved_marks();
    }
}

impl HostExecutor {
    /// 후처리 실행 하나를 확인한다. 이 executor 가 띄우지 않은 실행(재시작 뒤 넘겨받은 것)은
    /// 출력을 받을 수 없어, 같은 프로세스가 살아 있거나 읽히지 않는 동안 기다리고 끝나면 결과 불명이다. 저장된 보고가 있으면
    /// 복원할 때와 같은 판정([`restored_handle`])으로 그 보고를 쓰거나 묶음이 비기를 기다린다.
    pub(super) fn poll_postprocess(&mut self, pid: u32, run: u32) -> PollOutcome {
        if let Some(outcome) = self.postprocess.poll(pid) {
            return outcome;
        }
        let known = self.run_procs.iter().find(|(_, p)| p.pid == pid);
        let restored = known.map(|(_, proc)| *proc);
        if restored.is_some_and(|p| p.started_at.is_some() && p.liveness() != Liveness::Ended) {
            return PollOutcome::Active;
        }
        if let Some((task_id, _)) = known
            && let Some(&ws) = self.held_handles.get(task_id)
        {
            let id = task_id.clone();
            let task = self
                .ctx
                .with_memory(move |mem| TaskStore::new(mem, HOST_OWNER).get(ws, &id));
            let (task_id, handle) = (
                task_id.clone(),
                DispatchHandle::PostprocessProcess { pid, run },
            );
            let judged = task.and_then(|task| {
                task.map_or(Ok(None), |task| {
                    restored_handle(&self.ctx, ws, &task, &handle, restored)
                })
            });
            let judged = match judged {
                Ok(judged) => judged,
                Err(error) => return self.wait_unread(&task_id, "postprocess report", &error),
            };
            match judged {
                Some(DispatchHandle::PostprocessProcess { .. }) => return PollOutcome::Active,
                Some(DispatchHandle::PostprocessResolved(report))
                    if report.cause() != Some(PostprocessCause::OutcomeUnknown) =>
                {
                    return PollOutcome::Postprocessed(report);
                }
                _ => {}
            }
        }
        let message = if restored.is_some() {
            format!(
                "postprocess pid {pid} ended after a host restart and its result could not be collected; \
                 it is not run again automatically"
            )
        } else {
            format!("postprocess pid {pid} is not tracked by this host")
        };
        PollOutcome::Postprocessed(PostprocessReport::failed(
            run,
            PostprocessCause::OutcomeUnknown,
            message,
        ))
    }

    /// 예약된 후처리 실행을 시작한다. 시작을 기록한 뒤에만 프로세스를 띄운다.
    pub(super) fn start_postprocess_run(
        &mut self,
        task: &Task,
        attempt_id: &str,
        run: u32,
    ) -> DispatchHandle {
        let ws = task.workspace_id;
        let resolved = |report: PostprocessReport| DispatchHandle::PostprocessResolved(report);
        let (id, attempt) = (task.id.clone(), attempt_id.to_string());
        let started_at = now_ms();
        // 시작 기록이 확정되지 않으면(결과 불명 포함) 프로세스를 띄우지 않는다.
        let begun = self.ctx.with_memory(move |mem| {
            tasty_agent::TaskStore::new(mem, HOST_OWNER)
                .begin_postprocess_run(ws, &id, &attempt, run, started_at)
        });
        let (current, spec, execution) = match begun {
            Ok(v) => v,
            Err(e) => {
                return resolved(PostprocessReport::failed(
                    run,
                    PostprocessCause::Spawn,
                    format!("could not record the start: {e}"),
                ));
            }
        };
        let stdin = match stdin_document(&current, &spec, &execution) {
            Ok(doc) => doc.to_string().into_bytes(),
            Err((cause, message)) => {
                return self.resolved_after_start(ws, &task.id, attempt_id, run, cause, message);
            }
        };
        let cwd = spec
            .cwd
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| match &task.command {
                TaskCommand::Run { cwd, .. } => cwd.clone(),
                _ => None,
            });
        let request = process::ProcessRequest {
            command: spec.command.clone(),
            cwd,
            stdin,
            stdout: spec.stdout.clone(),
            timeout: Duration::from_millis(spec.timeout_ms),
            run,
            env: {
                let mut env = super::child_env::inherited();
                env.extend(super::report::report_env(
                    task,
                    tasty_agent::task::report::ReportSource::Postprocess,
                ));
                env
            },
        };
        let started = match process::spawn(request) {
            Ok(s) => s,
            Err(report) => {
                persist_report(&self.ctx.memory, ws, &task.id, attempt_id, &report);
                return resolved(report);
            }
        };
        let pid = started.pid;
        // 프로세스를 회수하기 전이라 PID 가 다른 프로세스에 쓰이지 않는다. 재시작 뒤 같은 프로세스인지
        // 확인하도록 handle 과 함께 저장한다.
        let started_at = tasty_agent::platform::process_start::start_time(pid);
        let proc = RunProc { pid, started_at };
        self.run_procs.insert(task.id.clone(), proc);
        let stop = Arc::new(AtomicU8::new(process::STOP_NONE));
        let cell: Arc<Mutex<Option<PostprocessReport>>> = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (stop, cell, done) = (stop.clone(), cell.clone(), done.clone());
            let memory = self.ctx.memory.clone();
            let hub = self.ctx.task_waker_hub.clone();
            let (task_id, attempt) = (task.id.clone(), attempt_id.to_string());
            thread::Builder::new()
                .name(format!("agent-postprocess-pid{pid}"))
                .spawn(move || {
                    let mut report = started.wait(&stop);
                    report.finished_at = Some(now_ms());
                    persist_report(&memory, ws, &task_id, &attempt, &report);
                    *tasty_utils::poison::recover_mutex(
                        cell.lock(),
                        "agent postprocess result cell",
                        &POSTPROCESS_CELL_POISON_REPORTED,
                    ) = Some(report);
                    done.store(true, Ordering::Release);
                    hub.wake_runner(ws);
                })
        };
        let watcher = match watcher {
            Ok(w) => w,
            // 작업 스레드를 만들지 못했으면 프로세스는 Started 의 drop 에서 정리된다.
            Err(e) => {
                let message = format!("postprocess watcher: {e}");
                return self.resolved_after_start(
                    ws,
                    &task.id,
                    attempt_id,
                    run,
                    PostprocessCause::Spawn,
                    message,
                );
            }
        };
        if let Some(started_at) = started_at {
            run_group::watch(pid, started_at);
        }
        self.postprocess.active.insert(
            pid,
            Entry {
                task_id: task.id.clone(),
                stop,
                report: cell,
                done,
                proc,
                _watcher: watcher,
            },
        );
        let handle = DispatchHandle::PostprocessProcess { pid, run };
        self.persist_handle(ws, &task.id, &handle, Some(attempt_id));
        // 본 작업의 결과는 이미 기록했고 handle 도 후처리의 것으로 바뀌었다.
        self.forget_supervised(&task.id);
        handle
    }

    fn resolved_after_start(
        &self,
        ws: u32,
        task_id: &TaskId,
        attempt_id: &str,
        run: u32,
        cause: PostprocessCause,
        message: String,
    ) -> DispatchHandle {
        let report = PostprocessReport::failed(run, cause, message);
        persist_report(&self.ctx.memory, ws, task_id, attempt_id, &report);
        DispatchHandle::PostprocessResolved(report)
    }
}

/// 실행 결과를 회차·실행 번호와 함께 저장한다. 실패하면 경고만 한다(재시작 뒤에는 결과 불명이 된다).
fn persist_report(
    memory: &tasty_memory::writer::MemoryAccess,
    _workspace_id: u32,
    task_id: &str,
    attempt_id: &str,
    report: &PostprocessReport,
) {
    let value = MemoryValue::Json(json!({
        "attempt_id": attempt_id,
        "report": report,
    }));
    let key = postprocess_result_key(task_id);
    let res = crate::store_call::blocking(memory, move |mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            &key,
            &value,
            &PutOpts::default(),
        )
    });
    if let Err(e) = res {
        tracing::warn!("persist postprocess result {task_id}: {e}");
    }
}

/// 그 실행의 저장된 보고. 없으면 `None` 이고 읽지 못하면 오류다.
fn load_report(
    ctx: &RunnerContext,
    _workspace_id: u32,
    task_id: &str,
    attempt_id: &str,
    run: u32,
) -> tasty_agent::Result<Option<PostprocessReport>> {
    let key = postprocess_result_key(task_id);
    let entry = ctx
        .with_memory(move |mem| -> tasty_agent::Result<_> { Ok(mem.get(&Scope::Global, &key)?) })?;
    let Some(MemoryValue::Json(mut v)) = entry.map(|entry| entry.value) else {
        return Ok(None);
    };
    if v.get("attempt_id").and_then(|a| a.as_str()) != Some(attempt_id) {
        return Ok(None);
    }
    let report = serde_json::from_value::<PostprocessReport>(v["report"].take()).ok();
    Ok(report.filter(|report| report.run == run))
}

pub(crate) fn evict_postprocess_result(ctx: &RunnerContext, _workspace_id: u32, task_id: &str) {
    let key = postprocess_result_key(task_id);
    let res = ctx.with_memory(move |mem| super::store_keys::delete_if_present(mem, &key));
    if let Err(e) = res {
        tracing::warn!("evict postprocess result {task_id}: {e}");
    }
}

/// 재시작 때 후처리 단계에 있는 Running task 의 handle. 저장된 handle 대신 회차의 진행으로 정한다.
///
/// 시작을 기록했는데 결과가 저장되지 않았으면 같은 실행을 다시 하지 않는다. 저장한 handle 의
/// PID·시작 시각이 가리키는 같은 프로세스가 살아 있으면 끝날 때까지 그 handle 로 기다려 점유를
/// 유지하고, 아니면 결과 불명으로 끝낸다. 시작 시각이 없는 handle 의 PID 는 같은 프로세스라는
/// 증거가 아니므로 쓰지 않는다. 어느 쪽이든 재시작한 호스트는 그 출력을 받을 수 없다.
///
/// 시간 초과나 취소로 멈춘 실행의 보고가 저장됐어도 그 handle 이 가리키는 묶음이 비지 않았으면 그 handle 로
/// 기다린다. 보고를 읽지 못하면 오류다. 그때는 끝났다고 판정하지 않는다.
pub(crate) fn restored_handle(
    ctx: &RunnerContext,
    workspace_id: u32,
    task: &Task,
    stored: &DispatchHandle,
    proc: Option<RunProc>,
) -> tasty_agent::Result<Option<DispatchHandle>> {
    let Some(attempt) = &task.attempt else {
        return Ok(None);
    };
    let Some(progress) = &attempt.postprocess else {
        return Ok(None);
    };
    Ok(match progress.phase {
        PostprocessPhase::Pending { run, not_before_ms } => {
            Some(DispatchHandle::PostprocessPending { run, not_before_ms })
        }
        PostprocessPhase::Started { run, .. } => {
            let proc = proc.filter(|p| {
                p.started_at.is_some()
                    && matches!(stored, DispatchHandle::PostprocessProcess { pid, run: of }
                        if *pid == p.pid && *of == run)
            });
            if let Some(report) = load_report(ctx, workspace_id, &task.id, &attempt.id, run)? {
                let waits = was_stopped(&report) && proc.is_some_and(|p| !p.has_ended());
                return Ok(Some(if waits {
                    stored.clone()
                } else {
                    DispatchHandle::PostprocessResolved(report)
                }));
            }
            if proc.is_some_and(|p| p.liveness() != Liveness::Ended) {
                return Ok(Some(stored.clone()));
            }
            Some(DispatchHandle::PostprocessResolved(
                PostprocessReport::failed(
                    run,
                    PostprocessCause::OutcomeUnknown,
                    "the host restarted before the postprocess result was recorded; \
                 it is not run again automatically",
                ),
            ))
        }
        PostprocessPhase::Finished { .. } => None,
    })
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
impl HostExecutor {
    /// 이 executor 의 후처리가 모두 직접 자식을 회수하고 작업 스레드를 마쳤는가.
    fn postprocesses_reported(&self) -> bool {
        self.postprocess
            .active
            .values()
            .chain(&self.postprocess.cancelling)
            .all(|e| e.done.load(Ordering::Acquire))
    }
}

#[cfg(test)]
#[path = "tests/postprocess_tests.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "postprocess/tests/windows_job_tests.rs"]
mod windows_job_tests;

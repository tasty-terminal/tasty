//! 러너 스레드에서 작업을 실행한다. Run은 자식 프로세스, Custom은 IPC와 완료 전략을 사용한다.
//! 작업 출력 치환, 실행 handle 보존, 폴링 결과 수집도 담당한다.

mod acquire;
mod agent;
mod agent_spawn;
mod attempt_record;
pub(crate) mod budget_gate;
mod child_env;
mod clock;
mod command_inputs;
mod dispatch;
mod elements;
mod holdings;
mod late_answer;
pub(crate) mod network;
mod poll;
mod pool_ops;
mod postprocess;
mod preprocess;
mod record_room;
mod report;
mod run_group;
mod run_result;
mod run_stop;
pub(crate) mod store_keys;
mod typed_inputs;
mod unsaved_handles;
#[cfg(test)]
use run_result::{
    CAPTURE_TAIL_CAP, POLL_FAILURE_SUMMARY_CAP, run_outcome_from_value, run_outcome_to_value,
};
pub(crate) use run_result::{
    RUN_RESULT_LOST, evict_run_result, evict_task_side_keys, evict_task_side_keys_in,
    load_run_result, persist_run_result, shell_outcome_from_status,
};
use run_result::{drain_capped, drain_capped_observed, summarize_poll_response};

pub(crate) use attempt_record::{HANDLE_ATTEMPT_FIELD, dispatch_attempt, handle_value};
pub(crate) use clock::HoldingClock;
pub(crate) use clock::now_ms;
use command_inputs::substitute_task_outputs;
use dispatch::DispatchFailure;
#[cfg(test)]
pub(crate) use holdings::budget_resumes_after_restart;
pub(crate) use holdings::{
    BudgetResume, budget_judgement, check_pool_requests, handle_resumes, release_own_holdings,
    wants_elements,
};
pub(crate) use late_answer::DISPATCH_OUTCOME_UNKNOWN;
pub(crate) use pool_ops::PoolOps;
#[cfg(all(test, unix))]
pub(crate) use postprocess::postprocess_result_key;
pub(crate) use postprocess::process as script_process;
pub(crate) use postprocess::restored_handle as restored_postprocess_handle;
pub(crate) use preprocess::lost_by_restart;
pub(crate) use report::{SharedReportLimits, append as report_append};
pub(crate) use run_group::Termination;
#[cfg(all(test, unix))]
pub(crate) use run_group::lookup_faults;
#[cfg(all(test, unix))]
pub(crate) use run_stop::stored_process;
pub(crate) use run_stop::{RunProc, is_preparing, proc_of, process_of_record};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::json;
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, PollOutcome, TaskExecutor};
use tasty_agent::{Task, TaskCommand, TaskId, TaskResult, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, PutOpts, Scope};

pub(crate) use store_keys::{
    HANDLE_KEY_PREFIX, handle_key, has_stored_handle, list_handles, load_dispatch_handle,
    load_dispatch_handle_in, read_handle, run_result_key,
};

use tasty_ipc::host_call::{HostIpcInjector, InjectError, LateAnswer, LateDispatch};

/// 최초 IPC 요청과 후속 poll 요청에 공통으로 사용하는 응답 대기 시간.
pub(crate) const HOST_DISPATCH_TIMEOUT: Duration = Duration::from_secs(5);

/// injector 미준비 오류의 문구. agent 회차의 오류도 같은 문구를 쓴다.
pub(crate) const INJECTOR_UNINIT_MSG: &str = "host IPC injector not initialized";

/// injector가 아직 준비되지 않은 poll 실패를 잠시 Active로 두는 유예 시간.
pub(crate) const INJECTOR_GRACE_MS: u64 = 30_000;

/// 호스트가 시작할 때 한 번 넣는, 네트워크의 머신에 workflow를 맡기는 길.
pub(crate) type NetworkCell = Arc<OnceLock<Arc<dyn tasty_network_nodes::WorkflowNodes>>>;

#[derive(Clone)]
pub(crate) struct RunnerContext {
    pub(crate) scope_stopping: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) memory: tasty_memory::writer::MemoryAccess,
    pub(crate) agent_seq: Arc<AtomicU64>,
    pub(crate) host_ipc: Arc<OnceLock<HostIpcInjector>>,
    /// 네트워크의 머신에 workflow를 맡기는 길. 네트워크 노드가 없는 구성이면 비어 있다.
    pub(crate) network: crate::runner_host::NetworkCell,
    /// Core를 거치지 않는 러너의 종료 처리도 대기자를 깨울 수 있도록 같은 hub를 공유한다.
    pub(crate) task_waker_hub: Arc<crate::task_waker::TaskWakerHub>,
    /// 러너가 push 대기를 등록하고 호스트가 훅 결과를 전달하는 공유 매핑.
    pub(crate) hook_task_waits: Arc<crate::hook_wait::HookTaskWaits>,
    pub(crate) agent_turns: Arc<crate::agent_turns::AgentTurns>,
    pub(crate) completion: Arc<dyn crate::completion::CompletionResolver>,
    /// 설정이 정하는 report 상한.
    pub(crate) report_limits: Arc<SharedReportLimits>,
    /// 설정이 정하는 장비 예산과 메모리 측정기.
    pub(crate) budget: Arc<crate::budget::BudgetRuntime>,
    /// 이 호스트의 자원 풀 배정 표. IPC 요청과 같은 것을 쓴다.
    pub(crate) pools: crate::pool::PoolManager,
    /// host IPC 요청 하나의 응답 대기 상한. 제품 경로는 [`HOST_DISPATCH_TIMEOUT`]이고 시험만 바꾼다.
    pub(crate) host_dispatch_timeout: Duration,
    /// 이 호스트의 workflow workspace id. 아직 없으면 0 이다. 쓰는 자리가 그때마다 읽는다.
    pub(crate) workflow_workspace: Arc<std::sync::atomic::AtomicU32>,
}

static RUN_RESULT_POISON_REPORTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

impl RunnerContext {
    /// The store transition may cancel downstream tasks as well as the requested task.
    /// Notify after releasing the memory lock, through this engine's hub only.
    pub(crate) fn fire_terminal_tasks(
        &self,
        workspace_id: u32,
        tasks: impl IntoIterator<Item = Task>,
    ) {
        crate::terminal_recovery::reconcile(self, workspace_id);
        if tasks.into_iter().next().is_some() {
            self.task_waker_hub.wake_runner(workspace_id);
        }
    }

    /// 본문을 memory writer 순서 안에서 실행하고 결과를 기다린다. 러너 스레드와 그 worker만 부른다.
    /// 확정하지 못하면 결과형의 저장소 오류다([`crate::store_call`]).
    pub(crate) fn with_memory<R: crate::store_call::FromBlocked + Send + 'static>(
        &self,
        f: impl Fn(&mut dyn MemoryStorage) -> R + Send + Sync + 'static,
    ) -> R {
        crate::store_call::blocking(&self.memory, f)
    }

    /// [`Self::with_memory`] 와 같되, 본문이 풀 요소의 정리를 `PoolOps` 에 적게 하고 본문이 끝난 뒤에 실행한다.
    /// 본문은 다시 실행될 수 있어 배정 표 파일을 쓰는 일을 그 안에서 하지 않는다. `tasks` 는 본문이 요소를
    /// 정리할 (workspace, task id)다.
    ///
    /// - writer 가 본문의 결과를 확정했을 때만 적힌 것을 실행한다. 확정하지 못했으면(저장 실패로 되돌려졌거나
    ///   결과를 모른다) 본문이 함께 한 일(handle 삭제, 예산 반환)도 확정되지 않았으므로 요소를 건드리지 않는다.
    ///   그 요소는 다음 정리나 주기 점검이 다시 본다.
    /// - 본문이 판정한 때와 적힌 것을 실행하는 때 사이에 그 task 가 다시 시작되지 않게, 그동안 그 task 에 표지를
    ///   세운다([`crate::pool::PoolManager::clearing_task`]). 러너는 표지가 선 task 를 다음 tick 으로 미룬다.
    /// - 요소를 받은 task 가 그 사이 끝났거나 지워졌으면 그 요소를 이어서 정리한다(`settle_receivers`).
    pub(crate) fn settling<R: crate::store_call::FromBlocked + Send + 'static>(
        &self,
        tasks: &[(u32, &str)],
        f: impl Fn(&mut dyn MemoryStorage, &PoolOps) -> R + Send + Sync + 'static,
    ) -> R {
        let _marks: Vec<crate::pool::ClearingTask> = tasks
            .iter()
            .map(|(ws, id)| self.pools.clearing_task(*ws, id))
            .collect();
        let ops = PoolOps::new(self.pools.clone());
        let inside = ops.clone();
        let done = self.memory.run_blocking(0, move |mem| {
            inside.begin();
            f(mem, &inside)
        });
        match done {
            Ok(result) => {
                self.settle_receivers(ops.apply());
                result
            }
            Err(blocked) => R::from_blocked(blocked),
        }
    }

    /// 방금 요소를 넘겨받은 task 를 다시 본다. 넘길 곳을 정한 본문이 끝난 뒤에 그 task 가 취소되거나 지워졌으면
    /// 그 task 의 정리는 요소가 오기 전에 이미 지나갔다. 여기서 그 요소를 정리한다. 넘긴 뒤에 끝나는 task 는 그
    /// task 의 정리가 요소를 본다.
    fn settle_receivers(&self, mut handed: Vec<(u32, String)>) {
        // 넘겨받은 task 가 다시 넘길 수 있어 이어서 본다. 정의의 연결은 유한하지만 상한을 둔다.
        for _ in 0..8 {
            let mut next = Vec::new();
            for (ws, id) in std::mem::take(&mut handed) {
                let _mark = self.pools.clearing_task(ws, &id);
                let ops = PoolOps::new(self.pools.clone());
                let (inside, task_id) = (ops.clone(), id.clone());
                let hub = self.task_waker_hub.clone();
                let done = self.memory.run_blocking(0, move |mem| {
                    inside.begin();
                    holdings::settle_ended_receiver(mem, &inside, &hub, ws, &task_id)
                });
                match done {
                    Ok(Ok(())) => next.extend(ops.apply()),
                    Ok(Err(error)) => {
                        tracing::debug!("agent task {id}: handed element not rechecked: {error}");
                    }
                    Err(blocked) => {
                        tracing::debug!("agent task {id}: handed element not rechecked: {blocked}");
                    }
                }
            }
            if next.is_empty() {
                return;
            }
            handed = next;
        }
    }

    /// 시험 전용. writer 없는 구성의 저장소를 바로 잠그고 값을 빌리는 본문을 실행한다.
    #[cfg(test)]
    pub(crate) fn with_store<R>(&self, f: impl FnOnce(&mut dyn MemoryStorage) -> R) -> R {
        let mut guard = self
            .memory
            .lock_inline_for_tests()
            .expect("test runner context uses an inline memory route");
        f(&mut *guard)
    }

    /// 결과형이 저장소 오류를 담지 못하는 본문. 확정하지 못하면 [`tasty_memory::writer::Blocked`]다.
    pub(crate) fn store<R: Send + 'static>(
        &self,
        f: impl Fn(&mut dyn MemoryStorage) -> R + Send + Sync + 'static,
    ) -> Result<R, tasty_memory::writer::Blocked> {
        self.memory.run_blocking(0, f)
    }

    /// 큐 입장 거절을 여기서 재시도하면 적체를 늘리므로 오류를 그대로 전달한다.
    pub(crate) fn dispatch_plugin(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, PluginCallError> {
        let inj = self.host_ipc.get().ok_or(PluginCallError::Uninitialized)?;
        inj.dispatch(method, params, self.host_dispatch_timeout)
            .map_err(PluginCallError::Inject)
    }

    /// 시작한 뒤 상한을 넘긴 요청의 응답 통로를 남긴다. 다시 보낼 수 없는 실행 요청에 쓴다.
    pub(crate) fn dispatch_plugin_keeping_late_answer(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, LateCall> {
        let inj = self
            .host_ipc
            .get()
            .ok_or(LateCall::Failed(PluginCallError::Uninitialized))?;
        inj.dispatch_keeping_late_answer(method, params, self.host_dispatch_timeout)
            .map_err(|e| match e {
                LateDispatch::Failed(e) => LateCall::Failed(PluginCallError::Inject(e)),
                LateDispatch::Pending(late) => LateCall::Pending(late),
            })
    }
}

/// 러너의 plugin IPC 호출 실패.
#[derive(Debug)]
pub(crate) enum PluginCallError {
    /// 호스트 IPC injector 가 아직 준비되지 않았다.
    Uninitialized,
    Inject(InjectError),
}

impl PluginCallError {
    /// 호스트가 응답 대기 상한 안에 답하지 못했다(큐 대기 중 만료 또는 실행 중 상한 경과).
    /// 조회처럼 다시 물어도 되는 요청은 다음 poll 에서 다시 묻는다.
    pub(crate) fn is_host_slow(&self) -> bool {
        matches!(
            self,
            PluginCallError::Inject(InjectError::Timeout(_) | InjectError::Expired(_))
        )
    }
}

impl std::fmt::Display for PluginCallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PluginCallError::Uninitialized => f.write_str(INJECTOR_UNINIT_MSG),
            PluginCallError::Inject(e) => e.fmt(f),
        }
    }
}

/// [`RunnerContext::dispatch_plugin_keeping_late_answer`] 의 실패.
pub(crate) enum LateCall {
    Failed(PluginCallError),
    /// 요청은 시작됐고 응답은 아직 올 수 있다.
    Pending(LateAnswer),
}

/// watcher가 자식 종료와 두 출력 파이프의 EOF를 기다린 뒤 결과를 채운다.
/// executor가 사라져도(러너 정지) watcher는 분리되어 계속 기다린다. 취소는 [`run_group`] 으로 끝낸다.
struct ShellChildEntry {
    result: Arc<Mutex<Option<PollOutcome>>>,
    _watcher: thread::JoinHandle<()>,
}

pub(crate) struct HostExecutor {
    ctx: RunnerContext,
    /// Child는 watcher가 소유하고 Clone 가능한 DispatchHandle에는 PID만 남긴다.
    shell_children: HashMap<u32, ShellChildEntry>,
    /// 머신 네트워크에 배치를 맡긴 task 의 진행.
    placements: HashMap<TaskId, network::Placement>,
    /// 끝난 배치 task 가운데 맡은 머신의 실행이 끝나기를 기다리는 것.
    withdrawals: HashMap<TaskId, network::Withdrawal>,
    /// task 가 끝나면 닫을 agent 세션.
    closing: agent_spawn::ClosingSessions,
    /// 실행 중인 전처리. 끝나면 본 작업을 시작한다.
    preprocesses: preprocess::PreprocessRuns,
    /// 스크립트를 실행하는 풀에서 요소를 받는 중인 요청.
    element_jobs: HashMap<TaskId, elements::ElementJob>,
    /// 빈 요소가 없다는 답을 받은 task 와 그때의 풀 상태.
    unavailable: HashMap<TaskId, elements::Unavailable>,
    /// 이번 dispatch 시도에 풀에서 새로 받은 요소. 회차를 시작하지 못하면 이것만 돌려준다.
    fresh_takes: HashMap<TaskId, Vec<elements::Taken>>,
    /// 자원(풀 요소·예산·이름 붙인 한도)을 받지 못해 기다리기 시작한 시각. task 의 대기 정책이 쓴다.
    gate_waits: HashMap<TaskId, std::time::Instant>,
    /// 끝난 task 에 남은 요소를 다음에 찾을 시각.
    next_sweep: Option<std::time::Instant>,
    /// tick 번호. 러너가 묻지 않게 된 풀 요청을 가려내는 데 쓴다.
    tick: u64,
    /// workspace가 없는 handle도 삭제할 수 있도록 저장 시 task별 workspace를 기억한다.
    held_handles: HashMap<TaskId, u32>,
    /// 저장하지 못해 다음 tick 에 다시 저장할 handle.
    unsaved_handles: HashMap<TaskId, unsaved_handles::Unsaved>,
    /// 이 executor가 턴 표에 묶은 agent 회차의 workspace. 턴 표는 workspace 사이에 공유된다.
    held_turns: HashMap<TaskId, u32>,
    /// 이 executor가 장비 예산에서 승인받은 회차의 workspace. 장부는 인스턴스 하나다.
    held_budget: HashMap<TaskId, u32>,
    /// 예산 예약의 반환을 저장하지 못해 다음 tick 에 다시 반환할 task. 반환할 때까지 새 회차를 시작하지
    /// 않는다.
    release_due: HashSet<TaskId>,
    /// workspace executor의 모든 PolledDispatch가 공유한다. 한 poll이라도 성공하면 유예를 초기화한다.
    injector_grace_deadline_ms: Option<u64>,
    postprocess: postprocess::PostprocessRuns,
    /// task 별로 마지막에 시작한(또는 재시작 뒤 넘겨받은) 프로세스. 끝낼 대상을 PID·시작 시각으로 확인한다.
    run_procs: HashMap<TaskId, RunProc>,
    /// 이 executor 가 시작한 Run 과, watcher 가 그 끝(리더 회수와 두 출력의 EOF)을 확인했는지.
    confirmed_ends: HashMap<TaskId, (RunProc, Arc<std::sync::atomic::AtomicBool>)>,
    /// 종결돼 프로세스 묶음의 종료를 기다리는 task 와, 묶음에 신호를 보냈는지. 끝난 것을 확인한 뒤에야 점유를
    /// 놓는다.
    stopping_runs: HashMap<TaskId, bool>,
    /// 예산 예약과 task 조회 간격·기한에 쓰는 시각.
    holding_clock: HoldingClock,
    /// 상한을 넘긴 Custom 요청의 늦은 응답 대기와, 응답 뒤 이어 간 handle.
    late: late_answer::LateAnswers,
    /// task별 마지막 조회가 끝난 뒤의 다음 조회 시각. 결과나 응답은 공유하지 않는다.
    next_poll_ms: HashMap<TaskId, u64>,
    calls: HashMap<TaskId, tasty_agent::task::workflow::call::Progress>,
    /// 저장된 결과나 기록을 읽지 못해 다음 조회를 기다리는 task.
    unread: HashSet<TaskId>,
    /// 이 executor를 돌리는 러너의 정지 요청. tick이 dispatch 사이마다 읽는다.
    stop_signal: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// 러너가 끝날 때 띄운 프로세스를 기다리는 기한. 한 번 정하면 바꾸지 않는다.
    stop_deadline: Option<std::time::Instant>,
}

impl HostExecutor {
    pub(crate) fn new(ctx: RunnerContext) -> Self {
        Self {
            ctx,
            shell_children: HashMap::new(),
            placements: HashMap::new(),
            withdrawals: HashMap::new(),
            preprocesses: Default::default(),
            closing: Default::default(),
            element_jobs: HashMap::new(),
            unavailable: HashMap::new(),
            fresh_takes: HashMap::new(),
            gate_waits: HashMap::new(),
            next_sweep: None,
            tick: 0,
            held_handles: HashMap::new(),
            unsaved_handles: HashMap::new(),
            held_turns: HashMap::new(),
            held_budget: HashMap::new(),
            release_due: HashSet::new(),
            injector_grace_deadline_ms: None,
            postprocess: Default::default(),
            run_procs: HashMap::new(),
            confirmed_ends: HashMap::new(),
            stopping_runs: HashMap::new(),
            holding_clock: HoldingClock::system(),
            late: Default::default(),
            next_poll_ms: HashMap::new(),
            calls: HashMap::new(),
            unread: HashSet::new(),
            stop_signal: None,
            stop_deadline: None,
        }
    }

    /// 러너의 정지 요청을 `signal` 로 받는다. 정지가 요청되면 같은 tick에서 남은 Ready 작업을 보내지 않는다.
    pub(crate) fn with_stop_signal(mut self, signal: Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.stop_signal = Some(signal);
        self
    }

    /// 예산 예약과 task 조회 간격·기한의 시각을 `clock` 으로 정한다.
    // 사용처인 task 조회 간격 시험이 unix 전용이다.
    #[cfg(all(test, unix))]
    pub(crate) fn with_holding_clock(mut self, clock: HoldingClock) -> Self {
        self.holding_clock = clock;
        self
    }

    /// Started를 반환하기 전에 실행 handle을 저장한다. workspace는 handle에 없을 수 있어 별도로 받는다.
    /// 즉시 종료 handle은 저장하지 않는다. 저장이 확정되지 않아도 실행은 시작됐으므로 이 task 를 지켜본다.
    /// 결과를 모르는 저장이 실제로 확정됐다면 남은 handle 정리가 실행 중인 회차를 끝내지 않아야 하고,
    /// 확정되지 않았다면 정리 때의 delete 는 없는 키라 효과가 없다. 저장하지 못한 값은 이 task 를 놓을
    /// 때까지 tick 마다 다시 저장한다([`Self::save_unsaved_handles`]).
    /// `attempt` 는 이 dispatch 가 만들 v2 회차다. 재시작 복구가 이 회차로 보고해 다른 회차를 끝내지 않는다.
    fn persist_handle(
        &mut self,
        ws: u32,
        task_id: &TaskId,
        handle: &DispatchHandle,
        attempt: Option<&str>,
    ) {
        if matches!(
            handle,
            DispatchHandle::ReduceImmediate(_)
                | DispatchHandle::CustomImmediate(_)
                | DispatchHandle::ImmediateFail(_)
        ) {
            return;
        }
        let value = match serde_json::to_value(handle) {
            Ok(v) => run_stop::with_started_at(
                handle_value(v, attempt),
                self.run_procs.get(task_id),
                handle,
            ),
            Err(e) => {
                tracing::warn!("persist handle {task_id} serialize: {e}");
                return;
            }
        };
        let value = run_stop::with_preprocess(value, self.preprocesses.process(task_id));
        self.save_handle(ws, task_id, value);
        self.held_handles.insert(task_id.clone(), ws);
    }

    /// 이 executor 가 handle 을 저장했거나 넘겨받아 아직 정리하지 않은 task 인가.
    pub(crate) fn watches(&self, task_id: &TaskId) -> bool {
        self.held_handles.contains_key(task_id)
    }

    fn evict_handle(&mut self, task_id: &TaskId) {
        self.unsaved_handles.remove(task_id);
        let Some(ws) = self.held_handles.remove(task_id) else {
            return;
        };
        let key = handle_key(task_id);
        let res = self
            .ctx
            .with_memory(move |mem| mem.delete(HOST_OWNER, &Scope::Global, &key, None));
        if let Err(e) = res {
            tracing::warn!("evict handle {task_id}: {e}");
        }
        evict_run_result(&self.ctx, ws, task_id);
    }
}

impl HostExecutor {
    /// 회차 시작 결과를 러너의 3갈래로 옮긴다. 시작하지 못했으면 얻은 점유를 돌려준다.
    fn settle_dispatch(
        &mut self,
        task: &Task,
        dispatch_result: Result<DispatchHandle, DispatchFailure>,
    ) -> DispatchOutcome {
        let result = match dispatch_result {
            Ok(h) => {
                let attempt = dispatch_attempt(task);
                self.persist_handle(task.workspace_id, &task.id, &h, attempt.as_deref());
                self.fresh_takes.remove(&task.id);
                DispatchOutcome::Started(h)
            }
            Err(DispatchFailure::Permanent(e)) => DispatchOutcome::PermanentFail(e),
            // 회차를 시작하지 않았으므로 이번 시도에 얻은 것(예약, 풀에서 새로 받은 요소)을 돌려주고 다음
            // tick 에 다시 얻는다. 넘겨받은 요소는 이 task 의 것이라 그대로 이어져 있다.
            Err(DispatchFailure::NothingRan(e)) => {
                tracing::warn!("agent task {}: {e}; retrying on a later tick", task.id);
                self.return_fresh_takes(&task.id);
                DispatchOutcome::Deferred
            }
        };
        if matches!(
            result,
            DispatchOutcome::PermanentFail(_) | DispatchOutcome::Deferred
        ) {
            self.release_permit(&task.id);
        }
        result
    }
}

impl TaskExecutor for HostExecutor {
    fn dispatch(&mut self, task: &Task) -> DispatchOutcome {
        // 이전 회차의 handle 이 남았으면 그 프로세스가 끝난 것을 아직 확인하지 못했다. 같은 holder id 로
        // 점유를 다시 얻으면 옛 프로세스와 새 회차가 자원을 함께 쓰므로, 정리될 때까지 Ready 로 둔다.
        // 저장하지 못한 handle 도 여기서 본다. 앞 회차의 점유를 아직 돌려주지 못했을 때도 같다. 시작하면 늦은
        // 반환이 새 회차의 점유를 놓는다.
        if self.watches(&task.id) || self.release_due.contains(&task.id) {
            return DispatchOutcome::Deferred;
        }
        let (ws, id) = (task.workspace_id, task.id.clone());
        // 표시한 뒤에 task 를 읽는다. 그 사이 종결된 task 는 시작하지 않으므로, 종결된 뒤에 표시도
        // handle 도 없으면 프로세스가 없다.
        let _starting = self.ctx.task_waker_hub.begin_start(ws, &id);
        // 요소를 입력으로 받는 제출이 이 workspace 의 계획을 저장하고 요소를 잇는 중이면 이 workspace 의 task 를
        // 시작하지 않는다. 저장된 task 는 요소가 이어지기 전에 보이고, 잇지 못하면 그 실행은 통째로 지워진다.
        // 표지를 먼저 보고 저장소를 읽는다: 표지가 없으면 접수는 끝났고, 지워진 task 는 아래 읽기에 없다.
        // 끝난 이 task 의 요소를 정리하는 중일 때도 같다. 정리가 끝난 뒤에 시작해야 뒤늦은 반납이 새 회차의
        // 요소를 놓지 않는다.
        if self.ctx.pools.admitting(ws) || self.ctx.pools.is_clearing(ws, &id) {
            // 풀 스크립트를 기다리는 요청은 이번 tick 에도 물은 것으로 친다. 묻지 않은 요청은 다음 tick 에
            // 버려져 스크립트가 중단된다.
            self.keep_element_job(&id);
            return DispatchOutcome::Deferred;
        }
        let seq = self.ctx.agent_seq.clone();
        // workflow 실행의 task 는 저장소에 없으면 시작하지 않는다. 접수가 요소를 잇지 못해 없던 것으로 한 실행의
        // task 이거나 그 사이 지워진 것이다.
        let of_run = task.run.is_some() || tasty_agent::task::workflow::run::run_of(task).is_some();
        let read = self.ctx.with_memory(move |mem| -> tasty_agent::Result<_> {
            let settling = mem.get(&Scope::Global, &handle_key(&id))?.is_some();
            let ended = match TaskStore::new(mem, HOST_OWNER, seq.as_ref()).get(ws, &id)? {
                Some(task) => task.state.is_terminal(),
                None => of_run,
            };
            Ok((settling, ended))
        });
        match read {
            Ok((false, false)) => {}
            Ok((true, _)) => {
                tracing::debug!(
                    "agent task {}: an earlier attempt's handle is still being settled; deferring",
                    task.id
                );
                return DispatchOutcome::Deferred;
            }
            Ok((false, true)) => return DispatchOutcome::Deferred,
            // 남은 handle 이 없다고 확인하지 못했다.
            Err(error) => {
                tracing::warn!(%error, "agent task {}: handle not read; deferring", task.id);
                return DispatchOutcome::Deferred;
            }
        }
        // 상한이 생기기 전에 저장된 큰 정의는 실행하지 않는다(완료를 기록할 몫이 없다).
        if let Err(e) = self.record_fits(task, "the definition") {
            return DispatchOutcome::PermanentFail(e);
        }
        // 실행할 수 없는 정의의 실행은 아무것도 차지하지 않고 그 까닭으로 끝낸다.
        if task.run.as_ref().is_some_and(|run| run.refused.is_some())
            && let Err(e) = self.resolve_typed_inputs(&mut task.clone())
        {
            return DispatchOutcome::PermanentFail(e);
        }
        if let Err(outcome) = self.claim_resources(task) {
            return outcome;
        }
        self.gate_waits.remove(&task.id);
        let mut substituted = task.clone();
        if substituted.is_typed() {
            self.issue_report_token(&mut substituted);
        }
        let outputs_substituted = match self.collect_task_outputs(task) {
            Ok(outputs) if outputs.is_empty() => Ok(false),
            Ok(outputs) => substitute_task_outputs(&mut substituted.command, &outputs),
            Err(e) => Err(e),
        }
        .and_then(|changed| self.substituted_fits(&substituted, changed));
        let dispatch_result = match outputs_substituted {
            Ok(changed) => {
                // 바뀐 command만 저장해 조회와 실제 실행 인자를 맞춘다.
                if changed {
                    self.persist_substituted_command(task.workspace_id, &substituted);
                }
                // v2 입력은 치환을 마친 뒤 해석해 값이 다시 해석되지 않게 한다.
                self.resolve_typed_inputs(&mut substituted)
                    .map_err(DispatchFailure::from)
                    .and_then(|()| {
                        // 전처리가 있으면 그것부터 실행하고, 끝난 뒤 본 작업을 시작한다.
                        let pre = substituted
                            .contract
                            .as_ref()
                            .and_then(|c| c.preprocess.clone());
                        match pre {
                            Some(spec) => self
                                .start_preprocess(&substituted, &spec)
                                .map_err(DispatchFailure::from),
                            None => self.dispatch_command(&substituted),
                        }
                    })
            }
            Err(e) => Err(format!("task output substitution: {e}").into()),
        };
        self.settle_dispatch(task, dispatch_result)
    }

    fn poll(&mut self, handle: &DispatchHandle) -> PollOutcome {
        self.poll_handle(handle)
    }

    fn poll_task(&mut self, task_id: &TaskId, handle: &DispatchHandle) -> PollOutcome {
        // 실행하지 못한 회차는 점유를 모두 돌려준 뒤에 끝낸다. 먼저 끝내면 그 전에 러너가 멈췄을 때 다음 시작이
        // 남은 점유를 찾지 못한다.
        if matches!(handle, DispatchHandle::ImmediateFail(_)) && self.release_due.contains(task_id)
        {
            return PollOutcome::Active;
        }
        self.poll_task_handle(task_id, handle)
    }

    fn release_permit(&mut self, task_id: &TaskId) {
        self.next_poll_ms.remove(task_id);
        self.calls.remove(task_id);
        self.unread.remove(task_id);
        if self.withdraw_placement(task_id) {
            return;
        }
        // 실행 중인 전처리·후처리·Run 은 끝내고, 종료를 확인한 뒤(maintain)에야 자원을 놓는다.
        if !self.preprocesses.cancel(task_id)
            && !self.postprocess.cancel(task_id)
            && !self.stop_run(task_id)
        {
            self.release_resources(task_id);
        }
    }

    fn start_postprocess(&mut self, task: &Task, attempt_id: &str, run: u32) -> DispatchHandle {
        self.start_postprocess_run(task, attempt_id, run)
    }

    fn maintain(&mut self) {
        self.drop_unasked_element_jobs();
        self.sweep_elements();
        // 아래에서 새로 놓는 예약보다 먼저 한다. 같은 tick 에 두 번 시도하지 않는다.
        self.retry_releases();
        for task_id in self.preprocesses.terminated() {
            self.release_resources(&task_id);
        }
        for task_id in self.postprocess.terminated() {
            self.release_resources(&task_id);
        }
        for task_id in self.stopped_runs() {
            self.release_resources(&task_id);
        }
        for task_id in self.withdrawn() {
            self.release_resources(&task_id);
        }
        self.save_unsaved_handles();
    }

    fn stop_requested(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.ctx.scope_stopping.load(Ordering::Acquire)
            || self
                .stop_signal
                .as_ref()
                .is_some_and(|signal| signal.load(Ordering::Acquire))
    }
}

#[cfg(all(test, unix))]
#[path = "runner_host/tests/poll_interval_tests.rs"]
mod poll_interval_tests;

#[cfg(test)]
#[path = "runner_host/tests/typed_tests.rs"]
mod typed_tests;

#[cfg(test)]
#[path = "runner_host/tests/binding_tests.rs"]
mod binding_tests;

#[cfg(test)]
#[path = "runner_host/tests/record_limit_tests.rs"]
mod record_limit_tests;

// The only test spawns a unix shell command; its helpers would be dead elsewhere.
#[cfg(all(test, unix))]
#[path = "runner_host/tests/acquire_unknown_tests.rs"]
mod acquire_unknown_tests;

#[cfg(test)]
#[path = "runner_host/tests/unsaved_handle_tests.rs"]
mod unsaved_handle_tests;

#[cfg(test)]
#[path = "runner_host/tests/same_batch_acquire_tests.rs"]
mod same_batch_acquire_tests;

#[cfg(test)]
#[path = "runner_host/tests/element_pass_tests.rs"]
mod element_pass_tests;
#[cfg(test)]
#[path = "runner_host/tests/element_settle_tests.rs"]
mod element_settle_tests;

#[cfg(test)]
#[path = "runner_host/tests/budget_gate_tests.rs"]
mod budget_gate_tests;

#[cfg(test)]
#[path = "runner_host/tests/budget_gate_writer_tests.rs"]
mod budget_gate_writer_tests;

#[cfg(test)]
#[path = "runner_host/tests/scripted_ipc_tests.rs"]
mod scripted_ipc;

#[cfg(test)]
// 이유: 시험의 반환값 무시는 허용하되 제품 코드의 검사는 유지한다.
#[allow(clippy::let_underscore_must_use)]
mod tests {
    use super::*;
    use tasty_memory::MemoryStore;
    use tasty_utils::local_path::LocalPathExt as _;

    pub(super) fn fresh_ctx() -> (tempfile::TempDir, RunnerContext) {
        let td = tempfile::tempdir().unwrap();
        let mem = MemoryStore::open(&td.path().join_local("mem.db")).unwrap();
        let ctx = RunnerContext {
            scope_stopping: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(mem))),
            agent_seq: Arc::new(AtomicU64::new(0)),
            host_ipc: Arc::new(OnceLock::new()),
            network: Arc::default(),
            task_waker_hub: Arc::new(crate::task_waker::TaskWakerHub::new()),
            hook_task_waits: Arc::new(crate::hook_wait::HookTaskWaits::new()),
            agent_turns: Default::default(),
            completion: Arc::new(crate::completion::fixture::Resolver::default()),
            report_limits: Default::default(),
            budget: Default::default(),
            pools: Default::default(),
            host_dispatch_timeout: crate::runner_host::HOST_DISPATCH_TIMEOUT,
            workflow_workspace: Default::default(),
        };
        (td, ctx)
    }

    #[test]
    fn persist_handle_round_trip_via_memory_store() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let handle = DispatchHandle::ShellProcess { pid: 4242 };
        exec.persist_handle(1, &"t-test".to_string(), &handle, None);

        let loaded: Option<DispatchHandle> = ctx.with_store(|mem| {
            let entry = mem.get(&Scope::Global, &handle_key("t-test")).ok()??;
            match entry.value {
                MemoryValue::Json(v) => serde_json::from_value(v).ok(),
                _ => None,
            }
        });
        let loaded = loaded.expect("handle loaded");
        match loaded {
            DispatchHandle::ShellProcess { pid } => assert_eq!(pid, 4242),
            other => panic!("expected ShellProcess, got {other:?}"),
        }
    }

    /// 회차 id 는 handle 옆에 저장되고, handle 을 읽는 쪽은 그 키를 무시한다.
    #[test]
    fn a_persisted_handle_keeps_its_attempt_and_still_reads_back() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let handle = DispatchHandle::ShellProcess { pid: 4242 };
        exec.persist_handle(1, &"t-test".to_string(), &handle, Some("t-test#3"));

        let raw = ctx.with_store(|mem| {
            mem.get(&Scope::Global, &handle_key("t-test"))
                .unwrap()
                .unwrap()
                .value
        });
        let MemoryValue::Json(raw) = raw else {
            panic!("handle is json");
        };
        assert_eq!(raw[HANDLE_ATTEMPT_FIELD], "t-test#3");
        assert!(matches!(
            load_dispatch_handle(&ctx, 1, "t-test"),
            Some(DispatchHandle::ShellProcess { pid: 4242 })
        ));
    }

    #[test]
    fn persist_handle_skips_immediate_variants() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let immediates = vec![
            DispatchHandle::ImmediateFail("e".into()),
            DispatchHandle::ReduceImmediate(TaskResult {
                exit_code: Some(0),
                output: None,
                error: None,
            }),
            DispatchHandle::CustomImmediate(TaskResult {
                exit_code: Some(0),
                output: None,
                error: None,
            }),
        ];
        for (i, h) in immediates.into_iter().enumerate() {
            let id = format!("t-im-{i}");
            exec.persist_handle(1, &id, &h, None);
            let present: bool = ctx.with_store(|mem| {
                mem.get(&Scope::Global, &handle_key(&id))
                    .map(|v| v.is_some())
                    .unwrap_or(false)
            });
            assert!(!present, "Immediate handle {h:?} should not persist");
        }
    }

    #[test]
    fn run_outcome_done_serde_round_trip() {
        let outcome = PollOutcome::Done(TaskResult {
            exit_code: Some(0),
            output: Some(json!({ "pid": 1234u32 })),
            error: None,
        });
        let v = run_outcome_to_value(&outcome);
        let back = run_outcome_from_value(&v).expect("round trip");
        match back {
            PollOutcome::Done(r) => {
                assert_eq!(r.exit_code, Some(0));
                assert_eq!(r.output, Some(json!({ "pid": 1234u32 })));
            }
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn run_outcome_failed_serde_round_trip() {
        let outcome = PollOutcome::Failed("Run exited with code 1".into());
        let v = run_outcome_to_value(&outcome);
        let back = run_outcome_from_value(&v).expect("round trip");
        match back {
            PollOutcome::Failed(err) => assert_eq!(err, "Run exited with code 1"),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn run_outcome_exited_serde_round_trip() {
        let outcome = PollOutcome::Exited(TaskResult {
            exit_code: Some(5),
            output: Some(json!({"pid": 1, "stdout": {"text": "tail"}})),
            error: Some("Run exited with code 5".into()),
        });
        let v = run_outcome_to_value(&outcome);
        assert_eq!(v["kind"], json!("failed"));
        match run_outcome_from_value(&v).expect("round trip") {
            PollOutcome::Exited(r) => {
                assert_eq!(r.exit_code, Some(5));
                assert_eq!(
                    r.output,
                    Some(json!({"pid": 1, "stdout": {"text": "tail"}}))
                );
                assert_eq!(r.error.as_deref(), Some("Run exited with code 5"));
            }
            other => panic!("expected Exited, got {other:?}"),
        }
    }

    /// 종료 코드·출력을 싣기 전에 저장한 실패 결과는 사유만 있는 실패로 읽는다.
    #[test]
    fn a_failed_run_result_stored_without_exit_code_reads_as_a_plain_failure() {
        let v = json!({"kind": "failed", "error": "Run exited with code 1"});
        assert!(matches!(
            run_outcome_from_value(&v),
            Some(PollOutcome::Failed(e)) if e == "Run exited with code 1"
        ));
        let v = json!({"kind": "failed", "error": "x", "exit_code": null, "output": null});
        assert!(matches!(
            run_outcome_from_value(&v),
            Some(PollOutcome::Failed(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn shell_dispatch_watcher_persists_exit_code_on_success() {
        use tasty_agent::OnFailure;
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let task = Task {
            id: "t-sh-ok".to_string(),
            workspace_id: 1,
            name: "shell-ok".into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                cwd: None,
            },
            state: tasty_agent::TaskState::Running,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };
        let outcome = exec.dispatch(&task);
        let handle = match outcome {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        let pid = match handle {
            DispatchHandle::ShellProcess { pid } => pid,
            other => panic!("expected ShellProcess, got {other:?}"),
        };
        let mut final_outcome: Option<PollOutcome> = None;
        for _ in 0..40 {
            match exec.poll(&handle) {
                PollOutcome::Active => tasty_utils::time::sleep(Duration::from_millis(50)),
                other => {
                    final_outcome = Some(other);
                    break;
                }
            }
        }
        // 마지막 sleep 뒤 한 번 더 거둔다. poll 은 끝난 watcher 의 결과를 거두기만 한다.
        if final_outcome.is_none() {
            final_outcome = Some(exec.poll(&handle)).filter(|o| !matches!(o, PollOutcome::Active));
        }
        let outcome = final_outcome.expect("watcher should have completed");
        match outcome {
            PollOutcome::Done(r) => assert_eq!(r.exit_code, Some(0)),
            other => panic!("expected Done, got {other:?}"),
        }
        let loaded = load_run_result(&ctx, 1, &task.id, exec.run_procs[&task.id]);
        let loaded = loaded.expect("read").expect("persisted");
        match loaded {
            PollOutcome::Done(r) => assert_eq!(r.exit_code, Some(0)),
            other => panic!("expected persisted Done, got {other:?}"),
        }
        assert!(!exec.shell_children.contains_key(&pid));
    }

    /// poison 뒤 결과 조회를 검사한다. watcher 쓰기의 실행 타이밍을 재현하는 시험은 아니다.
    #[test]
    fn a_poisoned_run_result_cell_still_delivers_the_outcome() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);

        let cell = Arc::new(Mutex::new(Some(PollOutcome::Done(TaskResult {
            exit_code: Some(0),
            output: None,
            error: None,
        }))));
        let poisoner = cell.clone();
        let _ = thread::spawn(move || {
            let _guard = poisoner.lock().expect("fresh lock");
            panic!("poison the run result cell on purpose");
        })
        .join();
        assert!(
            cell.is_poisoned(),
            "락이 실제로 poison 됐어야 전제가 성립한다"
        );

        let pid = 424242;
        exec.shell_children.insert(
            pid,
            ShellChildEntry {
                result: cell,
                _watcher: thread::spawn(|| {}),
            },
        );

        let handle = DispatchHandle::ShellProcess { pid };
        match exec.poll(&handle) {
            PollOutcome::Done(r) => assert_eq!(r.exit_code, Some(0)),
            other => panic!("poison 된 cell 에서도 결과를 꺼내야 한다, got {other:?}"),
        }
        assert!(!exec.shell_children.contains_key(&pid));
    }

    /// 재시작 뒤 복원한 Run handle(이 executor 의 watcher 가 없음)의 프로세스가 사라지면 종료
    /// 결과를 받을 수 없어 실패가 아니라 결과 불명이다.
    #[test]
    fn a_restored_run_whose_process_is_gone_reports_a_lost_result() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let pid = 0xFFFF_FFFE;
        match exec.poll(&DispatchHandle::ShellProcess { pid }) {
            PollOutcome::Lost(reason) => {
                assert!(reason.starts_with(RUN_RESULT_LOST), "{reason}");
                assert!(reason.contains(&pid.to_string()), "{reason}");
            }
            other => panic!("expected a lost result, got {other:?}"),
        }
    }

    /// 값만 만드는 공용 task 빌더. 실제 프로세스 실행 시험에는 별도 Unix 조건을 둔다.
    fn mk_run_task(id: &str, command: Vec<&str>) -> Task {
        use tasty_agent::OnFailure;
        Task {
            id: id.to_string(),
            workspace_id: 1,
            name: id.to_string(),
            command: TaskCommand::Run {
                command: command.into_iter().map(str::to_string).collect(),
                cwd: None,
            },
            state: tasty_agent::TaskState::Running,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        }
    }

    /// 지정한 횟수만 폴링한다. sleep 합 외에 poll 자체도 기다릴 수 있어 실제 시간 상한은 아니다.
    #[cfg(unix)]
    fn poll_until_terminal(
        exec: &mut HostExecutor,
        handle: &DispatchHandle,
        max_ticks: u32,
    ) -> PollOutcome {
        for _ in 0..max_ticks {
            match exec.poll(handle) {
                PollOutcome::Active => tasty_utils::time::sleep(Duration::from_millis(50)),
                other => return other,
            }
        }
        // 마지막 sleep 뒤 한 번 더 거둔다. poll 은 끝난 task 의 결과를 거두기만 한다.
        let last = exec.poll(handle);
        if !matches!(last, PollOutcome::Active) {
            return last;
        }
        panic!(
            "task did not reach a terminal state; nominal polling sleep budget: {}ms",
            max_ticks * 50
        );
    }

    #[cfg(unix)]
    #[test]
    fn shell_dispatch_captures_stdout_in_output() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let task = mk_run_task("t-sh-capture", vec!["sh", "-c", "echo hello; exit 0"]);
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        match poll_until_terminal(&mut exec, &handle, 40) {
            PollOutcome::Done(r) => {
                assert_eq!(r.exit_code, Some(0));
                let stdout_text = r
                    .output
                    .as_ref()
                    .and_then(|o| o.get("stdout"))
                    .and_then(|s| s.get("text"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("");
                assert!(
                    stdout_text.contains("hello"),
                    "expected stdout text to contain 'hello', got {stdout_text:?}"
                );
            }
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn shell_dispatch_nonzero_exit_fails_with_exit_code_in_error() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let task = mk_run_task("t-sh-fail", vec!["sh", "-c", "echo out; exit 3"]);
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        match poll_until_terminal(&mut exec, &handle, 40) {
            PollOutcome::Exited(r) => {
                let err = r.error.expect("error");
                assert!(
                    err.starts_with("Run exited with code 3\n"),
                    "expected error to mention exit code 3, got {err}"
                );
                assert_eq!(r.exit_code, Some(3));
                let output = r.output.expect("output");
                assert_eq!(output["stdout"]["text"], json!("out\n"));
            }
            other => panic!("expected Exited, got {other:?}"),
        }
    }

    /// 파이프 용량을 넘는 stdout을 계속 읽어 자식과 wait가 서로 막히지 않는지 확인한다.
    #[cfg(unix)]
    #[test]
    fn shell_dispatch_large_stdout_does_not_deadlock() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let task = mk_run_task("t-sh-bigout", vec!["sh", "-c", "yes | head -c 2000000"]);
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        match poll_until_terminal(&mut exec, &handle, 200) {
            PollOutcome::Done(r) => {
                assert_eq!(r.exit_code, Some(0));
                let stdout = r.output.as_ref().and_then(|o| o.get("stdout")).cloned();
                let truncated = stdout
                    .as_ref()
                    .and_then(|s| s.get("truncated"))
                    .and_then(|t| t.as_bool())
                    .unwrap_or(false);
                assert!(truncated, "2MB stdout should exceed the 64KiB tail cap");
            }
            other => panic!("expected Done, got {other:?}"),
        }
    }

    /// stderr만 차도 자식이 멈출 수 있어 별도로 검사한다.
    #[cfg(unix)]
    #[test]
    fn shell_dispatch_large_stderr_does_not_deadlock() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let task = mk_run_task(
            "t-sh-bigerr",
            vec!["sh", "-c", "yes | head -c 2000000 1>&2"],
        );
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        match poll_until_terminal(&mut exec, &handle, 200) {
            PollOutcome::Done(r) => {
                assert_eq!(r.exit_code, Some(0));
                let stderr = r.output.as_ref().and_then(|o| o.get("stderr")).cloned();
                let truncated = stderr
                    .as_ref()
                    .and_then(|s| s.get("truncated"))
                    .and_then(|t| t.as_bool())
                    .unwrap_or(false);
                assert!(truncated, "2MB stderr should exceed the 64KiB tail cap");
            }
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn drain_capped_truncates_to_tail_and_tracks_dropped_bytes() {
        let total = CAPTURE_TAIL_CAP + 100;
        let mut input = vec![b'a'; total];
        // 끝부분에 다른 바이트를 넣어 앞부분이 아닌 tail이 남았는지 확인한다.
        for b in input.iter_mut().rev().take(100) {
            *b = b'b';
        }
        let result = drain_capped(std::io::Cursor::new(input));
        assert_eq!(result.data.len(), CAPTURE_TAIL_CAP);
        assert!(result.truncated);
        assert_eq!(result.dropped_bytes, 100);
        assert!(result.data.iter().all(|&b| b == b'b' || b == b'a'));
        assert!(result.data.ends_with(&[b'b'; 100]));
    }

    fn mk_polled(method: &str) -> DispatchHandle {
        DispatchHandle::PolledDispatch {
            workspace_id: 1,
            poll_method: method.to_string(),
            poll_params: json!({}),
            state_field: "state".to_string(),
            terminal_states: vec!["done".to_string()],
            failure_states: vec![],
            interval_ms: 1,
            deadline_ms: None,
        }
    }

    /// 지정한 응답을 요청 순서대로 보내는 모의 IPC. 호출자는 끝에서 단계 소진을 확인한다.
    fn script_replies(
        ctx: &RunnerContext,
        responses: Vec<serde_json::Value>,
    ) -> scripted_ipc::Scripted {
        let steps = responses
            .into_iter()
            .map(scripted_ipc::Step::answer)
            .collect();
        scripted_ipc::install(ctx, steps, false)
    }

    fn mk_polled_with_states(method: &str, terminal: &[&str], failure: &[&str]) -> DispatchHandle {
        DispatchHandle::PolledDispatch {
            workspace_id: 1,
            poll_method: method.to_string(),
            poll_params: json!({}),
            state_field: "state".to_string(),
            terminal_states: terminal.iter().map(|s| s.to_string()).collect(),
            failure_states: failure.iter().map(|s| s.to_string()).collect(),
            interval_ms: 1,
            deadline_ms: None,
        }
    }

    #[test]
    fn polled_dispatch_failure_state_yields_failed_not_done() {
        let (_td, ctx) = fresh_ctx();
        let ipc = script_replies(&ctx, vec![json!({ "state": "exited", "why": "killed" })]);
        let mut exec = HostExecutor::new(ctx);
        let handle = mk_polled_with_states("fake.poll", &["idle"], &["exited"]);
        match exec.poll(&handle) {
            PollOutcome::Failed(msg) => {
                assert!(msg.contains("exited"), "{msg}");
                assert!(msg.contains("killed"), "response summary missing: {msg}");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
        ipc.assert_all_steps_used();
    }

    /// 성공·실패 목록이 겹치면 실패를 우선한다.
    #[test]
    fn polled_dispatch_failure_states_take_precedence_over_terminal() {
        let (_td, ctx) = fresh_ctx();
        let ipc = script_replies(&ctx, vec![json!({ "state": "exited" })]);
        let mut exec = HostExecutor::new(ctx);
        let handle = mk_polled_with_states("fake.poll", &["idle", "exited"], &["exited"]);
        assert!(matches!(exec.poll(&handle), PollOutcome::Failed(_)));
        ipc.assert_all_steps_used();
    }

    #[test]
    fn polled_dispatch_without_failure_states_still_succeeds_on_terminal() {
        let (_td, ctx) = fresh_ctx();
        let ipc = script_replies(&ctx, vec![json!({ "state": "exited" })]);
        let mut exec = HostExecutor::new(ctx);
        let handle = mk_polled_with_states("fake.poll", &["idle", "exited"], &[]);
        assert!(matches!(exec.poll(&handle), PollOutcome::Done(_)));
        ipc.assert_all_steps_used();
    }

    #[test]
    fn poll_spec_without_failure_states_deserializes() {
        let spec: tasty_agent::PollSpec = serde_json::from_str(
            r#"{"poll_method":"x","state_field":"state","terminal_states":["idle"]}"#,
        )
        .expect("legacy inline PollSpec should still deserialize");
        assert!(spec.failure_states.is_empty());
        assert_eq!(spec.interval_ms, 500);
    }

    /// 긴 응답을 줄일 때 UTF-8 문자 경계를 지켜야 한다.
    #[test]
    fn poll_failure_summary_truncates_on_char_boundary() {
        let big = "가".repeat(POLL_FAILURE_SUMMARY_CAP);
        let summary = summarize_poll_response(&json!({ "state": "exited", "log": big }));
        assert!(summary.ends_with("...(truncated)"), "{}", &summary[..80]);
        assert!(summary.len() <= POLL_FAILURE_SUMMARY_CAP + "...(truncated)".len());
    }

    #[test]
    fn polled_dispatch_poll_injector_uninit_returns_active_within_grace() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let handle = mk_polled("fake.poll");
        let outcome = exec.poll(&handle);
        assert!(
            matches!(outcome, PollOutcome::Active),
            "expected Active, got {outcome:?}"
        );
        assert!(
            exec.injector_grace_deadline_ms.is_some(),
            "deadline should be set on first uninit"
        );
    }

    #[test]
    fn polled_dispatch_poll_after_grace_expired_returns_failed() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let handle = mk_polled("fake.poll");
        let _first = exec.poll(&handle);
        debug_assert!(matches!(_first, PollOutcome::Active));
        exec.injector_grace_deadline_ms = Some(0);
        let outcome = exec.poll(&handle);
        match outcome {
            PollOutcome::Failed(err) => {
                assert!(err.contains("injector grace expired"), "got {err}");
                assert!(err.contains("fake.poll"));
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn polled_dispatch_recovers_after_injector_ready() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let handle = mk_polled("fake.poll");
        let outcome1 = exec.poll(&handle);
        assert!(matches!(outcome1, PollOutcome::Active));
        assert!(exec.injector_grace_deadline_ms.is_some());

        let ipc = scripted_ipc::install(
            &ctx,
            vec![scripted_ipc::Step::Reply(Box::new(|cmd| {
                assert_eq!(cmd.request.method, "fake.poll");
                json!({ "state": "done" })
            }))],
            false,
        );
        let outcome2 = exec.poll(&handle);
        ipc.assert_all_steps_used();
        match outcome2 {
            PollOutcome::Done(_) => {}
            other => panic!("expected Done, got {other:?}"),
        }
        assert!(
            exec.injector_grace_deadline_ms.is_none(),
            "deadline should reset after successful dispatch"
        );
    }

    #[test]
    fn polled_dispatch_non_injector_error_fails_immediately() {
        use std::sync::mpsc;
        use tasty_ipc::host_call::HostIpcInjector;
        use tasty_ipc::server::IpcCommand;

        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let handle = mk_polled("fake.poll");
        // timeout을 실제로 기다리지 않고 수신자를 닫아 다른 종류의 IPC 실패를 만든다.
        let (tx, rx) = mpsc::channel::<IpcCommand>();
        drop(rx);
        let waker = std::sync::Arc::new(|| {});
        let injector = HostIpcInjector::new(tx, waker);
        ctx.host_ipc.set(injector).ok().expect("set once");
        let outcome = exec.poll(&handle);
        match outcome {
            PollOutcome::Failed(err) => {
                assert!(err.contains("fake.poll"), "got {err}");
                assert!(
                    !err.contains("grace expired"),
                    "non-injector error must not use grace path: {err}"
                );
                assert!(
                    !err.contains("injector not initialized"),
                    "should not be uninit path: {err}"
                );
            }
            other => panic!("expected Failed, got {other:?}"),
        }
        assert!(exec.injector_grace_deadline_ms.is_none());
    }

    #[test]
    fn custom_with_poll_maps_params_and_polls_to_done() {
        use std::collections::HashMap;
        use tasty_agent::{OnFailure, PollSpec, PollSpecRef};

        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());

        let ipc = scripted_ipc::install(
            &ctx,
            vec![
                scripted_ipc::Step::Reply(Box::new(|start| {
                    assert_eq!(start.request.method, "fake.start");
                    json!({ "job": "J1" })
                })),
                scripted_ipc::Step::Reply(Box::new(|poll1| {
                    assert_eq!(poll1.request.method, "fake.poll");
                    assert_eq!(poll1.request.params.get("surface_id"), Some(&json!(7)));
                    assert_eq!(poll1.request.params.get("job"), Some(&json!("J1")));
                    json!({ "state": "running" })
                })),
                scripted_ipc::Step::answer(json!({ "state": "done" })),
            ],
            false,
        );

        let mut map_from_request = HashMap::new();
        map_from_request.insert("surface_id".to_string(), "surface_id".to_string());
        let mut map_from_response = HashMap::new();
        map_from_response.insert("job".to_string(), "job".to_string());
        let task = Task {
            id: "t-poll".to_string(),
            workspace_id: 1,
            name: "poll".into(),
            command: TaskCommand::Custom {
                ipc_method: "fake.start".into(),
                params: json!({ "surface_id": 7 }),
                poll: Some(Box::new(PollSpecRef::Inline(PollSpec {
                    poll_method: "fake.poll".into(),
                    map_from_response,
                    map_from_request,
                    state_field: "state".into(),
                    terminal_states: vec!["done".into()],
                    failure_states: vec![],
                    interval_ms: 1,
                    timeout_ms: None,
                }))),
            },
            state: tasty_agent::TaskState::Ready,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };

        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        match &handle {
            DispatchHandle::PolledDispatch {
                poll_method,
                poll_params,
                ..
            } => {
                assert_eq!(poll_method, "fake.poll");
                assert_eq!(poll_params.get("surface_id"), Some(&json!(7)));
                assert_eq!(poll_params.get("job"), Some(&json!("J1")));
            }
            other => panic!("expected PolledDispatch, got {other:?}"),
        }
        assert!(matches!(exec.poll(&handle), PollOutcome::Active));
        match exec.poll(&handle) {
            PollOutcome::Done(r) => {
                assert_eq!(r.output, Some(json!({ "state": "done" })));
            }
            other => panic!("expected Done, got {other:?}"),
        }
        ipc.assert_all_steps_used();
    }

    #[test]
    fn custom_without_poll_is_immediate() {
        use tasty_agent::OnFailure;

        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let ipc = scripted_ipc::install(
            &ctx,
            vec![scripted_ipc::Step::answer(json!({ "ok": true }))],
            false,
        );
        let task = Task {
            id: "t-imm".to_string(),
            workspace_id: 1,
            name: "imm".into(),
            command: TaskCommand::Custom {
                ipc_method: "fake.do".into(),
                params: json!({}),
                poll: None,
            },
            state: tasty_agent::TaskState::Ready,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        ipc.assert_all_steps_used();
        match handle {
            DispatchHandle::CustomImmediate(r) => {
                assert_eq!(r.output, Some(json!({ "ok": true })));
            }
            other => panic!("expected CustomImmediate, got {other:?}"),
        }
    }

    #[test]
    fn custom_with_named_poll_strategy_resolves_and_polls() {
        use tasty_agent::{OnFailure, PollSpecRef};

        let (_td, mut ctx) = fresh_ctx();
        ctx.completion = Arc::new(crate::completion::fixture::Resolver {
            strategy: Some(crate::completion::CompletionStrategy {
                id: "rhtest1/wait-done".into(),
                kind: crate::completion::CompletionKind::Poll(
                    serde_json::from_value(json!({
                        "poll_method": "rhtest1.poll",
                        "state_field": "state",
                        "terminal_states": ["done"],
                        "interval_ms": 1,
                    }))
                    .unwrap(),
                ),
            }),
            default_method: None,
        });
        let mut exec = HostExecutor::new(ctx.clone());
        let ipc = scripted_ipc::install(
            &ctx,
            vec![
                scripted_ipc::Step::answer(json!({})),
                scripted_ipc::Step::answer(json!({ "state": "done" })),
            ],
            false,
        );
        let task = Task {
            id: "t-named".to_string(),
            workspace_id: 1,
            name: "named".into(),
            command: TaskCommand::Custom {
                ipc_method: "rhtest1.start".into(),
                params: json!({}),
                poll: Some(Box::new(PollSpecRef::Named {
                    strategy: "rhtest1/wait-done".into(),
                })),
            },
            state: tasty_agent::TaskState::Ready,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        match exec.poll(&handle) {
            PollOutcome::Done(r) => assert_eq!(r.output, Some(json!({ "state": "done" }))),
            other => panic!("expected Done, got {other:?}"),
        }
        ipc.assert_all_steps_used();
    }

    #[test]
    fn custom_with_named_push_strategy_registers_hook_and_awaits_external() {
        use tasty_agent::{OnFailure, PollSpecRef};

        let (_td, mut ctx) = fresh_ctx();
        ctx.completion = Arc::new(crate::completion::fixture::Resolver {
            strategy: Some(crate::completion::CompletionStrategy {
                id: "rhtest-push/wait-done".into(),
                kind: crate::completion::CompletionKind::Push {
                    notify_via: "rhtest-push/notify".into(),
                    timeout_ms: 60_000,
                },
            }),
            default_method: None,
        });
        let mut exec = HostExecutor::new(ctx.clone());
        let ipc = scripted_ipc::install(
            &ctx,
            vec![
                scripted_ipc::Step::answer(json!({})),
                scripted_ipc::Step::Reply(Box::new(|hook_set| {
                    assert_eq!(hook_set.request.method, "hook.set");
                    assert_eq!(hook_set.request.params.get("surface_id"), Some(&json!(7)));
                    assert_eq!(
                        hook_set.request.params.get("event"),
                        Some(&json!("command-completed"))
                    );
                    assert_eq!(
                        hook_set.request.params.get("handler"),
                        Some(&json!("rhtest-push/notify"))
                    );
                    assert_eq!(hook_set.request.params.get("once"), Some(&json!(true)));
                    json!({ "hook_id": 999 })
                })),
            ],
            false,
        );
        let task = Task {
            id: "t-push".to_string(),
            workspace_id: 1,
            name: "push".into(),
            command: TaskCommand::Custom {
                ipc_method: "rhtest-push.start".into(),
                params: json!({ "surface_id": 7 }),
                poll: Some(Box::new(PollSpecRef::Named {
                    strategy: "rhtest-push/wait-done".into(),
                })),
            },
            state: tasty_agent::TaskState::Ready,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        ipc.assert_all_steps_used();
        match &handle {
            DispatchHandle::AwaitExternal {
                wait_key,
                deadline_ms,
            } => {
                assert_eq!(wait_key, "999");
                assert!(
                    *deadline_ms > 0,
                    "deadline must be populated from timeout_ms"
                );
            }
            other => panic!("expected AwaitExternal, got {other:?}"),
        }
        assert!(matches!(exec.poll(&handle), PollOutcome::Active));
        assert_eq!(
            ctx.hook_task_waits.resolve(999),
            Some((1, "t-push".to_string()))
        );
    }

    #[test]
    fn custom_with_push_strategy_missing_surface_id_fails_dispatch() {
        use tasty_agent::{OnFailure, PollSpecRef};

        let (_td, mut ctx) = fresh_ctx();
        ctx.completion = Arc::new(crate::completion::fixture::Resolver {
            strategy: Some(crate::completion::CompletionStrategy {
                id: "rhtest-push2/wait-done".into(),
                kind: crate::completion::CompletionKind::Push {
                    notify_via: "rhtest-push2/notify".into(),
                    timeout_ms: 60_000,
                },
            }),
            default_method: None,
        });
        let mut exec = HostExecutor::new(ctx.clone());
        let ipc = scripted_ipc::install(&ctx, vec![scripted_ipc::Step::answer(json!({}))], false);
        let task = Task {
            id: "t-push-no-surface".to_string(),
            workspace_id: 1,
            name: "push-no-surface".into(),
            command: TaskCommand::Custom {
                ipc_method: "rhtest-push2.start".into(),
                params: json!({}),
                poll: Some(Box::new(PollSpecRef::Named {
                    strategy: "rhtest-push2/wait-done".into(),
                })),
            },
            state: tasty_agent::TaskState::Ready,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };
        match exec.dispatch(&task) {
            DispatchOutcome::PermanentFail(e) => assert!(e.contains("surface_id")),
            other => panic!("expected PermanentFail, got {other:?}"),
        }
        ipc.assert_all_steps_used();
    }

    /// 미등록 전략 오류 전에 원래 IPC는 이미 실행된다. 응답 뒤 전략 해석에서 실패하는 순서를 확인한다.
    #[test]
    fn custom_with_unknown_named_poll_strategy_fails_dispatch() {
        use tasty_agent::{OnFailure, PollSpecRef};

        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let ipc = scripted_ipc::install(&ctx, vec![scripted_ipc::Step::answer(json!({}))], false);
        let task = Task {
            id: "t-named-missing".to_string(),
            workspace_id: 1,
            name: "named-missing".into(),
            command: TaskCommand::Custom {
                ipc_method: "rhtest2.start".into(),
                params: json!({}),
                poll: Some(Box::new(PollSpecRef::Named {
                    strategy: "rhtest2/does-not-exist".into(),
                })),
            },
            state: tasty_agent::TaskState::Ready,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };
        match exec.dispatch(&task) {
            DispatchOutcome::PermanentFail(e) => assert!(e.contains("rhtest2/does-not-exist")),
            other => panic!("expected PermanentFail, got {other:?}"),
        }
        ipc.assert_all_steps_used();
    }

    #[test]
    fn custom_without_poll_uses_default_for_method_strategy() {
        use tasty_agent::OnFailure;

        let (_td, mut ctx) = fresh_ctx();
        ctx.completion = Arc::new(crate::completion::fixture::Resolver {
            strategy: Some(crate::completion::CompletionStrategy {
                id: "rhtest3/auto-wait".into(),
                kind: crate::completion::CompletionKind::Poll(
                    serde_json::from_value(json!({
                        "poll_method": "rhtest3.poll",
                        "state_field": "state",
                        "terminal_states": ["done"],
                        "interval_ms": 1,
                    }))
                    .unwrap(),
                ),
            }),
            default_method: Some("rhtest3.start".into()),
        });
        let mut exec = HostExecutor::new(ctx.clone());
        let ipc = scripted_ipc::install(
            &ctx,
            vec![
                scripted_ipc::Step::answer(json!({})),
                scripted_ipc::Step::answer(json!({ "state": "done" })),
            ],
            false,
        );
        let task = Task {
            id: "t-default".to_string(),
            workspace_id: 1,
            name: "default".into(),
            command: TaskCommand::Custom {
                ipc_method: "rhtest3.start".into(),
                params: json!({}),
                poll: None,
            },
            state: tasty_agent::TaskState::Ready,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
            result: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
            run: None,
        };
        let handle = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => h,
            other => panic!("expected Started, got {other:?}"),
        };
        assert!(matches!(handle, DispatchHandle::PolledDispatch { .. }));
        match exec.poll(&handle) {
            PollOutcome::Done(r) => assert_eq!(r.output, Some(json!({ "state": "done" }))),
            other => panic!("expected Done, got {other:?}"),
        }
        ipc.assert_all_steps_used();
    }

    #[test]
    fn evict_handle_removes_from_store() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx.clone());
        let task_id = "t-evict".to_string();
        let handle = mk_polled("fake.poll");
        exec.persist_handle(1, &task_id, &handle, None);
        let present_before: bool = ctx.with_store(|mem| {
            mem.get(&Scope::Global, &handle_key(&task_id))
                .map(|v| v.is_some())
                .unwrap_or(false)
        });
        assert!(present_before, "persist should write entry");

        exec.evict_handle(&task_id);
        let present_after: bool = ctx.with_store(|mem| {
            mem.get(&Scope::Global, &handle_key(&task_id))
                .map(|v| v.is_some())
                .unwrap_or(false)
        });
        assert!(!present_after, "evict should remove entry");
        assert!(!exec.held_handles.contains_key(&task_id));
    }

    /// 풀 `pool` 의 요소 하나를 입력 `wt` 로 받는 task.
    fn mk_pool_task(id: &str, pool: &str) -> Task {
        let mut task = mk_run_task(id, vec!["true"]);
        crate::pool::fixture::wants(&mut task.contract, "wt", pool);
        task
    }

    /// task 에 이어진 요소의 id.
    fn held_element_ids(ctx: &RunnerContext, task: &Task) -> Vec<String> {
        let held = ctx.pools.held_by_tasks(Some((task.workspace_id, &task.id)));
        held.into_iter().map(|h| h.element.id).collect()
    }

    #[test]
    fn claim_gives_each_task_a_distinct_element_and_reports_the_empty_pool() {
        use crate::pool::fixture;
        use elements::{Claim, Short};

        let (td, ctx) = fresh_ctx();
        fixture::define_slots(&ctx.pools, td.path(), "slots", 3);
        let mut exec = HostExecutor::new(ctx.clone());

        let mut got = Vec::new();
        for i in 0..3 {
            let task = mk_pool_task(&format!("t-pool-{i}"), "slots");
            assert_eq!(
                exec.claim(&task),
                Ok(Claim::Ready),
                "task {i} should receive an element"
            );
            // 이미 이어진 task 는 다시 물어도 새로 받지 않는다.
            assert_eq!(exec.claim(&task), Ok(Claim::Ready));
            let ids = held_element_ids(&ctx, &task);
            assert_eq!(ids.len(), 1, "one element per input field: {ids:?}");
            got.extend(ids);
        }
        got.sort();
        assert_eq!(got, ["e1", "e2", "e3"], "each task holds a different one");

        // 남은 요소가 없으면 받지 못하고, 이어진 것도 없다.
        let task4 = mk_pool_task("t-pool-3", "slots");
        assert_eq!(
            exec.claim(&task4),
            Ok(Claim::Unavailable(Short::Pool("slots".into())))
        );
        assert!(held_element_ids(&ctx, &task4).is_empty());

        let mut holders = fixture::holders(&ctx.pools, "slots");
        holders.sort();
        assert_eq!(holders, ["t-pool-0", "t-pool-1", "t-pool-2"]);
    }

    #[test]
    fn an_undefined_pool_fails_the_task_instead_of_waiting() {
        let (td, ctx) = fresh_ctx();
        ctx.pools.set_dir(td.path().to_path_buf());
        let mut exec = HostExecutor::new(ctx);
        let task = mk_pool_task("t-nopool", "absent");
        let reason = exec.claim(&task).expect_err("no such pool");
        assert!(reason.contains("absent"), "{reason}");
    }

    fn outputs_of(pairs: &[(&str, serde_json::Value)]) -> HashMap<TaskId, serde_json::Value> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect()
    }

    fn custom_params(params: serde_json::Value) -> TaskCommand {
        TaskCommand::Custom {
            ipc_method: "claude.tell".to_string(),
            params,
            poll: None,
        }
    }

    #[test]
    fn task_output_substitution_preserves_number_type() {
        let outputs = outputs_of(&[("t-a", json!({ "child_surface_id": 731 }))]);
        let mut cmd = custom_params(json!({
            "surface_id": "${task.t-a.output/child_surface_id}",
            "message": "hi",
        }));
        assert!(substitute_task_outputs(&mut cmd, &outputs).unwrap());

        let TaskCommand::Custom { params, .. } = &cmd else {
            panic!("expected Custom");
        };
        assert_eq!(params["surface_id"], json!(731));
        assert_ne!(
            params["surface_id"],
            json!("731"),
            "숫자 결과가 문자열로 바뀌었다"
        );
        assert!(
            params["surface_id"].as_u64().is_some(),
            "치환한 surface_id는 u64로 읽을 수 있어야 한다"
        );
        assert_eq!(
            params["message"],
            json!("hi"),
            "참조가 없는 값은 바뀌면 안 된다"
        );
    }

    #[test]
    fn task_output_substitution_preserves_composite_types() {
        let outputs = outputs_of(&[(
            "t-a",
            json!({ "obj": {"k": 1}, "arr": [1, 2], "flag": true }),
        )]);
        let mut cmd = custom_params(json!({
            "o": "${task.t-a.output/obj}",
            "a": "${task.t-a.output/arr}",
            "b": "${task.t-a.output/flag}",
            "whole": "${task.t-a.output}",
        }));
        substitute_task_outputs(&mut cmd, &outputs).unwrap();

        let TaskCommand::Custom { params, .. } = &cmd else {
            panic!("expected Custom");
        };
        assert_eq!(params["o"], json!({"k": 1}));
        assert_eq!(params["a"], json!([1, 2]));
        assert_eq!(params["b"], json!(true));
        assert_eq!(
            params["whole"],
            json!({ "obj": {"k": 1}, "arr": [1, 2], "flag": true })
        );
    }

    #[test]
    fn task_output_substitution_interpolates_within_string() {
        let outputs = outputs_of(&[("t-a", json!({ "pr_number": 42, "who": "user" }))]);
        let mut cmd = custom_params(json!({
            "prompt": "review PR ${task.t-a.output/pr_number}",
            "two": "${task.t-a.output/who} opened #${task.t-a.output/pr_number}",
        }));
        substitute_task_outputs(&mut cmd, &outputs).unwrap();

        let TaskCommand::Custom { params, .. } = &cmd else {
            panic!("expected Custom");
        };
        assert_eq!(params["prompt"], json!("review PR 42"));
        assert_eq!(params["two"], json!("user opened #42"));
    }

    #[test]
    fn task_output_substitution_reaches_nested_json_and_run_args() {
        let outputs = outputs_of(&[("t-a", json!({ "id": 7, "dir": "build" }))]);
        let mut custom = custom_params(json!({ "nested": [{ "deep": "${task.t-a.output/id}" }] }));
        substitute_task_outputs(&mut custom, &outputs).unwrap();
        let TaskCommand::Custom { params, .. } = &custom else {
            panic!("expected Custom");
        };
        assert_eq!(params["nested"][0]["deep"], json!(7));

        let mut run = TaskCommand::Run {
            command: vec!["echo".into(), "id=${task.t-a.output/id}".into()],
            cwd: Some("/tmp/${task.t-a.output/dir}".into()),
        };
        substitute_task_outputs(&mut run, &outputs).unwrap();
        let TaskCommand::Run { command, cwd, .. } = &run else {
            panic!("expected Run");
        };
        assert_eq!(command[1], "id=7");
        assert_eq!(cwd.as_deref(), Some(std::path::Path::new("/tmp/build")));
    }

    #[test]
    fn task_output_substitution_rejects_pointer_miss() {
        let outputs = outputs_of(&[("t-a", json!({ "child_surface_id": 731 }))]);
        let mut cmd = custom_params(json!({ "x": "${task.t-a.output/nope}" }));
        let err = substitute_task_outputs(&mut cmd, &outputs).unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    /// 결과에 포함된 다른 표식을 재치환하지 않는다.
    #[test]
    fn task_output_substitution_does_not_rescan_injected_values() {
        let outputs = outputs_of(&[("t-a", json!({ "text": "${task.t-b.output/x}" }))]);
        let mut cmd = custom_params(json!({ "p": "${task.t-a.output/text}" }));
        substitute_task_outputs(&mut cmd, &outputs).unwrap();
        let TaskCommand::Custom { params, .. } = &cmd else {
            panic!("expected Custom");
        };
        assert_eq!(params["p"], json!("${task.t-b.output/x}"));
    }

    #[test]
    fn task_output_substitution_missing_result_is_permanent_fail() {
        use tasty_agent::TaskStore;
        let (_td, ctx) = fresh_ctx();
        let seq = ctx.agent_seq.clone();
        let mut upstream = mk_run_task("t-up", vec!["true"]);
        upstream.result = None;
        ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
            store.put(&upstream).unwrap();
        });

        let mut exec = HostExecutor::new(ctx);
        let mut task = mk_run_task("t-down", vec!["true"]);
        task.command =
            custom_params(json!({ "surface_id": "${task.t-up.output/child_surface_id}" }));
        task.depends_on = vec!["t-up".to_string()];

        match exec.dispatch(&task) {
            DispatchOutcome::PermanentFail(e) => {
                assert!(e.contains("task output substitution"), "{e}");
                assert!(e.contains("no result output"), "{e}");
            }
            other => panic!("expected PermanentFail, got {other:?}"),
        }
    }

    #[test]
    fn task_output_substitution_unknown_task_is_permanent_fail() {
        let (_td, ctx) = fresh_ctx();
        let mut exec = HostExecutor::new(ctx);
        let mut task = mk_run_task("t-down", vec!["true"]);
        task.command = custom_params(json!({ "x": "${task.t-ghost.output/y}" }));

        match exec.dispatch(&task) {
            DispatchOutcome::PermanentFail(e) => assert!(e.contains("task not found"), "{e}"),
            other => panic!("expected PermanentFail, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn dispatch_persists_task_output_substituted_command() {
        use tasty_agent::TaskStore;
        let (_td, ctx) = fresh_ctx();
        let seq = ctx.agent_seq.clone();
        let mut upstream = mk_run_task("t-up", vec!["true"]);
        upstream.result = Some(TaskResult {
            exit_code: Some(0),
            output: Some(json!({ "child_surface_id": 731 })),
            error: None,
        });
        let mut downstream = mk_run_task(
            "t-down",
            vec!["echo", "${task.t-up.output/child_surface_id}"],
        );
        downstream.depends_on = vec!["t-up".to_string()];
        ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
            store.put(&upstream).unwrap();
            store.put(&downstream).unwrap();
        });

        let mut exec = HostExecutor::new(ctx.clone());
        match exec.dispatch(&downstream) {
            DispatchOutcome::Started(_) => {}
            other => panic!("expected Started, got {other:?}"),
        }

        let stored = ctx.with_store(|mem| {
            let store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
            store.get(1, &"t-down".to_string()).unwrap().unwrap()
        });
        match stored.command {
            TaskCommand::Run { command, .. } => assert_eq!(command[1], "731"),
            other => panic!("expected Run, got {other:?}"),
        }
    }

    #[test]
    fn release_permit_returns_the_pool_element_for_the_next_task() {
        use crate::pool::fixture;
        use elements::{Claim, Short};

        let (td, ctx) = fresh_ctx();
        fixture::define_slots(&ctx.pools, td.path(), "slots", 1);
        let mut exec = HostExecutor::new(ctx.clone());

        let task_a = mk_pool_task("t-rel-a", "slots");
        assert_eq!(exec.claim(&task_a), Ok(Claim::Ready));
        assert_eq!(fixture::holders(&ctx.pools, "slots"), ["t-rel-a"]);

        let task_b = mk_pool_task("t-rel-b", "slots");
        assert_eq!(
            exec.claim(&task_b),
            Ok(Claim::Unavailable(Short::Pool("slots".into())))
        );

        // 저장되지 않은 task 는 지워진 task 와 같아 요소를 풀로 돌려준다.
        exec.release_permit(&task_a.id);
        assert!(fixture::holders(&ctx.pools, "slots").is_empty());

        assert_eq!(exec.claim(&task_b), Ok(Claim::Ready));
        assert_eq!(held_element_ids(&ctx, &task_b), ["e1"]);
        assert_eq!(fixture::holders(&ctx.pools, "slots"), ["t-rel-b"]);
    }
}

#[cfg(test)]
#[path = "runner_host/tests/failed_release_tests.rs"]
mod failed_release_tests;

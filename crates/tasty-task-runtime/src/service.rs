//! 작업 실행 자원을 소유하고 IPC·App이 부르는 작업 API를 제공한다.
//! 작업 정의·상태·결과의 원본은 memory의 TaskStore이며 이 서비스는 두 번째 사본을 만들지 않는다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use tasty_ipc::host_call::HostIpcInjector;
use tasty_memory::MemoryStorage;
use tasty_utils::local_path::LocalPathExt as _;

use crate::event_feed::AgentEventQueue;
use crate::hook_wait::HookTaskWaits;
use crate::runner_host::RunnerContext;
use crate::runner_thread::{RunnerRegistry, RunnerStatus, RunnerStopReceipt};
use crate::task_waker::{AwaitOutcome, TaskWakerHub, TerminalSnapshot};

/// engine 하나의 작업 실행 범위. 완료 대기 허브와 사건 큐는 engine마다 따로 두며,
/// 호스트에 하나이고 engine 은 그 복제본을 든다. 복제본은 같은 허브·큐를 가리킨다.
#[derive(Clone)]
pub struct TaskScope {
    stopping: Arc<std::sync::atomic::AtomicBool>,
    /// task 종결을 대기자에게 알리고 같은 사건 큐에도 기록한다.
    waker_hub: Arc<TaskWakerHub>,
    /// runner 스레드에서 생성한 사건을 메인 루프로 넘기는 큐.
    event_queue: Arc<AgentEventQueue>,
    /// 서비스를 받지 않는 렌더 경로가 runner 상태를 조회한다. 모든 engine이 TaskService와 같은 Arc를 든다.
    runner_registry: Arc<RunnerRegistry>,
}

/// 호스트에 하나뿐인 작업 범위의 실체. 러너 등록부가 든다. 같은 등록부로 만든 [`TaskScope`] 는 모두
/// 이것을 가리킨다.
pub(crate) struct HostScope {
    stopping: Arc<std::sync::atomic::AtomicBool>,
    waker_hub: Arc<TaskWakerHub>,
    event_queue: Arc<AgentEventQueue>,
    /// 호스트 러너가 켜져 있는가. 켜져 있는 동안 task 를 지정받은 workspace 마다 러너 스레드가 돈다.
    pub(crate) on: std::sync::atomic::AtomicBool,
    /// 켜져 있는 동안 러너 스레드가 있어야 하는 workspace. 정지 중인 스레드가 끝난 뒤 다시 시작한다.
    pub(crate) wanted: std::sync::Mutex<std::collections::BTreeSet<u32>>,
    /// 러너 스레드를 아직 띄우지 않는다. 켜 달라는 요청은 `wanted` 에 남는다.
    held: std::sync::atomic::AtomicBool,
    /// 호스트 종료 때 요청한 정지. 한 번만 요청하고 끝날 때까지 같은 것을 본다.
    pub(crate) shutdown: std::sync::Mutex<Option<RunnerStopReceipt>>,
}

impl HostScope {
    pub(crate) fn new() -> Self {
        // 허브가 기록하는 큐와 메인 루프가 비우는 큐가 같아야 한다.
        let event_queue = Arc::new(AgentEventQueue::new());
        Self {
            stopping: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            waker_hub: Arc::new(TaskWakerHub::with_feed(Arc::clone(&event_queue))),
            event_queue,
            on: std::sync::atomic::AtomicBool::new(false),
            wanted: Default::default(),
            held: Default::default(),
            shutdown: Default::default(),
        }
    }
}

impl TaskScope {
    /// 그 등록부의 호스트 범위. runner 등록부는 TaskService의 것을 넘긴다. 같은 등록부로 만든 범위는
    /// 허브·큐가 같다. 창이 여럿이어도 task 실행은 호스트에 속하고 어느 창의 것도 아니다.
    pub fn new(runner_registry: Arc<RunnerRegistry>) -> Self {
        let host = runner_registry.host();
        Self {
            stopping: Arc::clone(&host.stopping),
            waker_hub: Arc::clone(&host.waker_hub),
            event_queue: Arc::clone(&host.event_queue),
            runner_registry,
        }
    }

    pub fn waker_hub(&self) -> &Arc<TaskWakerHub> {
        &self.waker_hub
    }

    pub fn event_queue(&self) -> &Arc<AgentEventQueue> {
        &self.event_queue
    }

    pub fn runner_registry(&self) -> &Arc<RunnerRegistry> {
        &self.runner_registry
    }

    /// 화면은 표시 중인 task만 세므로 러너 실행·crash 여부만 반환한다.
    pub fn runner_liveness(&self, workspace_id: u32) -> (bool, bool) {
        self.runner_registry
            .scoped_liveness(&self.waker_hub, workspace_id)
    }

    /// 호스트의 러너가 도는가, 비정상 종료한 러너 스레드가 있는가. [`TaskService::host_runner_status`] 의
    /// `running`·`crashed` 와 같은 값이고, 저장소를 읽지 않아 화면 스레드에서 부를 수 있다. workflow
    /// workspace 가 아직 없어도 답한다.
    pub fn host_runner_liveness(&self) -> (bool, bool) {
        self.runner_registry.host_liveness()
    }
}

/// 러너 등록부와 훅-작업 연결은 프로세스에 하나다. engine별 자원은 engine이 가진 범위로 받는다.
/// 복제본은 같은 저장소와 등록부를 가리킨다. memory writer의 호환 구간에 넘길 때 쓴다.
#[derive(Clone)]
pub struct TaskService {
    memory: tasty_memory::writer::MemoryAccess,
    /// App과 같은 Arc다. IPC 서버 시작 뒤 주입된 값을 러너 스레드가 읽는다.
    host_ipc: Arc<OnceLock<HostIpcInjector>>,
    network: crate::runner_host::NetworkCell,
    runner_registry: Arc<RunnerRegistry>,
    hook_task_waits: Arc<HookTaskWaits>,
    agent_turns: Arc<crate::agent_turns::AgentTurns>,
    completion: Arc<dyn crate::completion::CompletionResolver>,
    /// 설정이 정하는 report 상한. 러너 스레드와 IPC 처리가 공유한다.
    report_limits: Arc<crate::runner_host::SharedReportLimits>,
    /// 설정이 정하는 장비 예산과 메모리 측정기. 러너 스레드와 IPC 처리가 공유한다.
    pub(crate) budget_runtime: Arc<crate::budget::BudgetRuntime>,
    /// 자원 풀의 배정 표. 러너 스레드와 IPC 처리가 공유한다.
    pools: crate::pool::PoolManager,
    /// 저장소가 memory 대체 모드면 그 원인. 재시작 뒤에도 남아야 하는 요청을 거절하는 데 쓴다.
    store_fallback: Option<String>,
    /// 러너의 host IPC 응답 대기 상한(밀리초). 다음에 시작하는 러너부터 쓴다. 시험만 바꾼다.
    host_dispatch_timeout_ms: Arc<std::sync::atomic::AtomicU64>,
    /// 이 호스트의 workflow workspace id. 모든 task 실행이 쓰는 workspace 다. 아직 없으면 0 이다.
    workflow_workspace: Arc<std::sync::atomic::AtomicU32>,
    /// `run` 의 실행 폴더를 두는 곳.
    run_root: Arc<PathBuf>,
}

/// 데이터 홈에서 `run` 의 실행 폴더를 두는 폴더의 이름.
const RUNS_DIR: &str = "task-runs";

/// 홈을 모르는 구성에는 memory 의 파일도 없다. 실행은 되고, 재시작 뒤 이어 갈 기록이 없다.
#[cfg(not(test))]
fn default_run_root() -> Arc<PathBuf> {
    let home = tasty_utils::path::tasty_home().unwrap_or_else(std::env::temp_dir);
    Arc::new(home.join_local(RUNS_DIR))
}

#[cfg(test)]
fn default_run_root() -> Arc<PathBuf> {
    crate::test_runs::run_root()
}

impl TaskService {
    pub fn new(
        memory: tasty_memory::writer::MemoryAccess,
        host_ipc: Arc<OnceLock<HostIpcInjector>>,
        completion: Arc<dyn crate::completion::CompletionResolver>,
    ) -> Self {
        let runner_registry = Arc::new(RunnerRegistry::new());
        Self {
            memory,
            host_ipc,
            network: Arc::default(),
            completion,
            workflow_workspace: runner_registry.workflow_workspace_cell(),
            runner_registry,
            hook_task_waits: Arc::new(HookTaskWaits::new()),
            agent_turns: Arc::new(crate::agent_turns::AgentTurns::new()),
            report_limits: Default::default(),
            budget_runtime: Default::default(),
            pools: Default::default(),
            store_fallback: None,
            run_root: default_run_root(),
            host_dispatch_timeout_ms: Arc::new(std::sync::atomic::AtomicU64::new(
                crate::runner_host::HOST_DISPATCH_TIMEOUT.as_millis() as u64,
            )),
        }
    }

    /// 저장소가 memory 대체 모드임을 알린다. `cause` 는 대체 모드의 원인 이름이다.
    pub fn with_store_fallback(mut self, cause: Option<String>) -> Self {
        self.store_fallback = cause;
        self
    }

    /// `run` 의 실행 폴더를 `home` 아래에 둔다. 정하지 않으면 데이터 홈이다.
    pub fn with_data_home(mut self, home: &Path) -> Self {
        self.run_root = Arc::new(home.join_local(RUNS_DIR));
        self
    }

    /// 네트워크의 머신에 workflow를 맡기는 길과 그 결과를 받는 길을 넣는다. 이 Tasty가 마스터일 때 `local`이 아닌 workflow의
    /// `run`·`agent` task가 이 길로 간다.
    pub fn with_network(
        self,
        nodes: Arc<dyn tasty_network_nodes::WorkflowNodes>,
        results: Arc<dyn tasty_network_nodes::WorkflowResults>,
    ) -> Self {
        // 방금 만든 서비스라 아직 비어 있다.
        self.network
            .get_or_init(|| crate::runner_host::Network { nodes, results });
        self
    }

    pub(crate) fn network(&self) -> Option<&crate::runner_host::Network> {
        self.network.get()
    }

    /// 저장소가 재시작 뒤에도 남는가.
    pub fn store_durable(&self) -> bool {
        self.store_fallback.is_none()
    }

    /// 자원 풀 관리자. 이 서비스의 러너와 같은 배정 표를 쓴다.
    pub fn pools(&self) -> &crate::pool::PoolManager {
        &self.pools
    }

    pub(crate) fn report_limits(&self) -> &crate::runner_host::SharedReportLimits {
        &self.report_limits
    }

    /// 저장소가 memory 대체 모드면 그 원인.
    pub fn store_fallback(&self) -> Option<&str> {
        self.store_fallback.as_deref()
    }

    /// 본문을 memory writer 순서 안에서 실행하고 결과를 기다린다. 메인 루프는 부르지 않는다
    /// (writer 요청과 continuation을 쓴다). 확정하지 못하면 결과형의 저장소 오류다.
    pub(crate) fn with_memory<R: crate::store_call::FromBlocked + Send + 'static>(
        &self,
        f: impl Fn(&mut dyn MemoryStorage) -> R + Send + Sync + 'static,
    ) -> R {
        crate::store_call::blocking(&self.memory, f)
    }

    /// 이 서비스가 쓰는 memory writer 핸들.
    pub fn memory_access(&self) -> &tasty_memory::writer::MemoryAccess {
        &self.memory
    }

    pub(crate) fn runner_context(&self, scope: &TaskScope) -> RunnerContext {
        RunnerContext {
            scope_stopping: scope.stopping.clone(),
            memory: self.memory.clone(),
            host_ipc: self.host_ipc.clone(),
            network: self.network.clone(),
            task_waker_hub: scope.waker_hub().clone(),
            hook_task_waits: self.hook_task_waits.clone(),
            agent_turns: self.agent_turns.clone(),
            completion: self.completion.clone(),
            report_limits: self.report_limits.clone(),
            budget: self.budget_runtime.clone(),
            pools: self.pools.clone(),
            host_dispatch_timeout: std::time::Duration::from_millis(
                self.host_dispatch_timeout_ms
                    .load(std::sync::atomic::Ordering::Acquire),
            ),
            workflow_workspace: self.workflow_workspace.clone(),
            run_root: self.run_root.clone(),
        }
    }

    /// 이 호스트의 workflow workspace 를 알린다. 그 workspace 가 바뀌면(다시 만들어졌으면) 다시 부른다.
    pub fn set_workflow_workspace(&self, workspace_id: u32) {
        self.workflow_workspace
            .store(workspace_id, std::sync::atomic::Ordering::Release);
    }

    /// 이 호스트의 workflow workspace id. 아직 준비되지 않았으면 없다.
    pub fn workflow_workspace(&self) -> Option<u32> {
        self.runner_registry.workflow_workspace()
    }

    /// workflow workspace 가 없어졌다. 다시 정해질 때까지 제출은 닫힌 id 를 쓰지 않고 거절된다.
    pub fn clear_workflow_workspace(&self) {
        self.set_workflow_workspace(0);
    }

    /// 제출할 workflow workspace. 없으면 그 사실을 남겨, 만들기에 실패했던 호스트가 한 번 더 만들게 한다.
    pub fn workflow_workspace_for_submission(&self) -> Option<u32> {
        let workspace = self.workflow_workspace();
        if workspace.is_none() {
            self.runner_registry.want_workflow_workspace();
        }
        workspace
    }

    /// workflow workspace 가 없어 거절된 제출이 있었는가. 읽으면 지워진다.
    pub fn take_workflow_workspace_wanted(&self) -> bool {
        self.runner_registry.take_workflow_workspace_wanted()
    }

    /// 시험 전용. 다음에 시작하는 러너의 host IPC 응답 대기 상한을 바꾼다. 시험이 쥔 요청보다 상한이
    /// 먼저 끝나 러너가 그 dispatch 를 벗어나지 않게 길게 둘 때 쓴다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_host_dispatch_timeout(&self, timeout: std::time::Duration) {
        self.host_dispatch_timeout_ms.store(
            u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Release,
        );
    }

    /// 이전 실행이 남긴 runner 상태를 정리한다. runner 스레드를 자동 시작하지는 않는다. 정리 대상은
    /// task 와 handle 이 지정한 workspace 전체이고(지금 없는 workspace 포함), 받은 것은 지금 살아 있는
    /// workspace 다.
    /// 부팅 단계가 첫 창을 띄우기 전에 부른다. 정리는 저장소를 여러 번 읽고 쓰므로 별도 스레드에서
    /// writer 요청을 하나씩 기다리며 하고, 부팅 단계는 그 스레드가 끝나기를 기다린다. 이전 실행의
    /// 점유·handle 정리가 부팅 뒤 처리하는 IPC 요청보다 먼저 확정되게 하려는 것이다.
    pub fn purge_stale_agent_state_on_boot(&self, scope: &TaskScope, workspace_ids: &[u32]) {
        // 저장된 풀 배정을 여기서 읽는다. 되살린 터미널 배정의 수명(프로세스 종료·사용 시간)을 살피는 일이
        // 러너나 다음 풀 요청을 기다리지 않고 시작된다.
        self.pools.watch_restored();
        let ctx = self.runner_context(scope);
        std::thread::scope(|s| {
            let spawned = std::thread::Builder::new()
                .name("agent-boot-purge".into())
                .spawn_scoped(s, || {
                    crate::runner_thread::rebuild_run_summaries(&ctx);
                    let designated =
                        crate::runner_thread::designated_workspaces(&ctx, workspace_ids);
                    crate::runner_thread::purge_stale_agent_state_on_boot(&ctx, &designated)
                });
            match spawned {
                Ok(handle) => {
                    if handle.join().is_err() {
                        tracing::error!("agent boot purge panicked");
                    }
                }
                Err(error) => tracing::error!(%error, "agent boot purge thread not started"),
            }
        });
    }

    /// 화면과 조회가 쓰는 실행의 보기를 읽는 도구.
    pub fn cards(&self) -> crate::run_card::CardReader {
        crate::run_card::CardReader {
            tasks: self.clone(),
        }
    }

    /// 끝난 실행을 알릴 곳. 부팅 정리([`Self::purge_stale_agent_state_on_boot`])와 러너보다 먼저 한 번
    /// 정한다. 정하지 않은 구성은 알림을 바로 지운다.
    pub fn set_run_watcher(&self, watcher: Arc<dyn crate::RunWatcher>) {
        let hub = &self.runner_registry.host().waker_hub;
        if hub.run_watcher.set(watcher).is_err() {
            tracing::error!("the task run watcher is already set; the new one is ignored");
        }
    }

    pub(crate) fn question_place(&self, mem: &dyn MemoryStorage, id: &str) -> Option<crate::Place> {
        self.runner_registry
            .host()
            .waker_hub
            .question_place
            .get()?
            .place(mem, id)
    }

    /// 열린 질문에 실을 workflow 자리를 읽는 쪽. 러너보다 먼저 한 번 정한다.
    pub fn set_question_place(&self, place: Arc<dyn crate::QuestionPlace>) {
        let hub = &self.runner_registry.host().waker_hub;
        if hub.question_place.set(place).is_err() {
            tracing::error!("the question place is already set; the new one is ignored");
        }
    }

    /// 오래된 실행 기록과 쓰지 않는 실행 폴더를 지워도 된다. 부르기 전에는 부팅 정리도 러너도 실행 기록을 지우지 않는다. 결과를
    /// 옮겨 적는 쪽이 꺼진 동안 끝난 실행을 다 읽은 뒤에 부른다. 기다리지 않는다.
    pub fn allow_run_cleanup(&self) {
        let ctx = self.runner_context(&self.host_scope());
        let spawned = std::thread::Builder::new()
            .name("agent-run-cleanup".into())
            .spawn(move || {
                let workspaces = ctx.with_memory(|mem| crate::runner_thread::run_workspaces(&*mem));
                match workspaces {
                    Ok(workspaces) => {
                        for workspace in workspaces {
                            crate::runner_thread::delete_old_runs(&ctx, workspace);
                        }
                    }
                    Err(error) => tracing::warn!(%error, "old task runs not deleted"),
                }
                crate::runner_thread::run_dirs::sweep(&ctx, tasty_utils::time::now_system());
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "old task runs not deleted; the thread was not started");
        }
    }

    pub fn agent_turns(&self) -> &crate::agent_turns::AgentTurns {
        &self.agent_turns
    }

    pub fn hook_task_waits(&self) -> &HookTaskWaits {
        &self.hook_task_waits
    }

    /// engine의 TaskScope를 만들 때 넘길 등록부. 모든 engine이 이 Arc 하나를 공유한다.
    pub fn runner_registry(&self) -> &Arc<RunnerRegistry> {
        &self.runner_registry
    }

    /// 앞 프로세스가 맡았던 실행을 어떻게 할지 정할 때까지 러너 스레드를 띄우지 않는다. 그동안 켜 달라는 요청은
    /// 받아 두고 [`Self::let_runners_start`] 에서 이룬다.
    pub fn hold_runners(&self) {
        let host = self.runner_registry.host();
        host.held.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// 러너 스레드를 띄워도 된다. 그동안 받아 둔 요청대로 켠다.
    pub fn let_runners_start(&self) {
        let host = self.runner_registry.host();
        host.held.store(false, std::sync::atomic::Ordering::SeqCst);
        self.start_wanted_runners();
    }

    /// 러너가 꺼져 있는 동안, 끝난 실행에 남은 프로세스와 점유를 한 번 정리한다. 켜져 있으면 러너가 한다.
    /// 저장소를 기다린다.
    pub fn settle_left_runs(&self) {
        if self.host_runner_on() {
            return;
        }
        let ctx = self.runner_context(&self.host_scope());
        match ctx.with_memory(|mem| crate::runner_thread::run_workspaces(&*mem)) {
            Ok(workspaces) => {
                for workspace in workspaces {
                    let mut told = crate::runner_thread::settle::Unsettled::default();
                    crate::runner_thread::settle::settle_unwatched_handles(
                        &ctx,
                        workspace,
                        &mut told,
                        |_| false,
                    );
                }
            }
            Err(error) => tracing::warn!(%error, "left task runs not settled"),
        }
    }

    /// 네트워크의 머신에서 멈춘 것을 확인하지 못한 채 새로 시작한 실행에, 멈추라고 한 번씩 다시 알린다. 다른 머신의
    /// 답을 기다린다.
    pub fn resend_network_stops(&self) {
        if let Some(network) = self.runner_context(&self.host_scope()).network.get() {
            crate::runner_host::network::withdraw::resend_stops(network);
        }
    }

    /// 네트워크로 맡긴 실행의 요청 키를 이 호스트의 task 실행이 아직 기다리는가. 저장소를 기다린다.
    pub fn placed_key(&self, key: &str) -> tasty_agent::Result<crate::PlacedKey> {
        let key = key.to_string();
        self.with_memory(move |mem| crate::runner_host::network::placed_key(&*mem, &key))
    }

    /// 이미 실행 중이면 false다. 작업 취소나 OS 자식 종료와는 별개의 계약이다.
    pub fn runner_start(&self, scope: &TaskScope, workspace_id: u32) -> bool {
        let host = self.runner_registry.host();
        if host.held.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        self.runner_registry
            .start(self.runner_context(scope), workspace_id)
    }

    /// runner 스레드에 정지만 요청하고 바로 돌아온다. 작업 상태를 바꾸거나 실행 중인 자식 프로세스를
    /// 종료하지 않는다. 끝난 worker 는 메인 루프의 [`Self::poll_runner_stops`] 가 회수한다. 러너 스레드가
    /// 끝날 때까지는 [`Self::runner_status`] 가 `stopping` 으로 보고한다. 끝나는 시간의 상한은 없다.
    pub fn request_stop_workspace(&self, scope: &TaskScope, workspace: u32) -> RunnerStopReceipt {
        self.runner_registry
            .request_stop(scope.waker_hub(), Some(workspace))
    }
    pub fn request_stop_scope(&self, scope: &TaskScope) -> RunnerStopReceipt {
        scope
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
        self.runner_registry.request_stop(scope.waker_hub(), None)
    }

    /// 호스트가 끝날 때 러너 전체의 정지를 요청하고 그 끝을 본다. 처음 부를 때 요청하고 그 뒤로는 같은
    /// 요청의 진행을 돌려준다. 이 뒤로는 러너를 다시 켤 수 없다. 창 하나를 닫는 것은 호스트의 끝이 아니다.
    pub fn poll_host_shutdown(&self) -> crate::RunnerStopObservation {
        let scope = self.host_scope();
        let host = self.runner_registry.host();
        host.on.store(false, std::sync::atomic::Ordering::Release);
        let mut slot = host
            .shutdown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.get_or_insert_with(|| self.request_stop_scope(&scope))
            .poll()
    }

    /// 이 호스트의 작업 범위.
    pub fn host_scope(&self) -> TaskScope {
        TaskScope::new(Arc::clone(&self.runner_registry))
    }

    /// 호스트 러너를 켠다. 지금의 workflow workspace 는 저장소에 task 기록이 있든 없든 늘 러너 스레드를
    /// 갖는다. 켜는 요청과 겹친 첫 제출이 러너 없이 남지 않게 하기 위해서다. 실행이 지정한 다른 workspace 는
    /// 저장소를 읽은 뒤 더한다. 그 읽기를 기다리지 않으므로 메인 스레드에서 부를 수 있다. 이미 켜져 있었으면
    /// false 다.
    pub fn host_runner_start(&self, scope: &TaskScope) -> bool {
        let host = self.runner_registry.host();
        let was_on = host.on.swap(true, std::sync::atomic::Ordering::AcqRel);
        if let Some(workspace) = self.workflow_workspace() {
            self.ensure_runner(scope, workspace);
        }
        let (tasks, scope) = (self.clone(), scope.clone());
        self.memory.submit_detached(
            tasty_memory::writer::MemoryRequest::read(0, |mem| {
                Ok(crate::runner_thread::run_workspaces(mem).map_err(|e| e.to_string()))
            }),
            "workspaces of stored task runs",
            Some(Box::new(move |out| {
                match out.into_value::<Result<Vec<u32>, String>>() {
                    Some(Ok(workspaces)) => {
                        for workspace in workspaces {
                            tasks.ensure_runner(&scope, workspace);
                        }
                    }
                    Some(Err(error)) => {
                        tracing::warn!(%error, "workspaces of stored task runs not read")
                    }
                    None => tracing::error!("unexpected output for the task run workspaces"),
                }
            })),
        );
        !was_on
    }

    /// 저장소에서 센 호스트 전체의 Ready·Running 수([`crate::TaskTx::host_task_counts`])로 만든 호스트
    /// 러너의 상태.
    pub fn host_runner_status_with(&self, counts: Result<(u32, u32), String>) -> RunnerStatus {
        self.runner_registry.host_status_with(counts)
    }

    /// 호스트 러너가 켜져 있으면 그 workspace 의 러너 스레드가 돌게 한다. 꺼져 있으면 아무것도 하지 않는다.
    pub fn ensure_runner(&self, scope: &TaskScope, workspace_id: u32) {
        let host = self.runner_registry.host();
        if !host.on.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        host.wanted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(workspace_id);
        self.runner_start(scope, workspace_id);
    }

    /// 호스트 러너를 끈다. 러너 스레드 전체에 정지만 요청하고 바로 돌아온다. 작업 상태를 바꾸거나 실행
    /// 중인 자식 프로세스를 종료하지 않는다.
    pub fn host_runner_stop(&self, scope: &TaskScope) -> RunnerStopReceipt {
        let host = self.runner_registry.host();
        host.on.store(false, std::sync::atomic::Ordering::Release);
        host.wanted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.runner_registry.request_stop(scope.waker_hub(), None)
    }

    /// 호스트 러너가 켜져 있는가.
    pub fn host_runner_on(&self) -> bool {
        let host = self.runner_registry.host();
        host.on.load(std::sync::atomic::Ordering::Acquire)
    }

    /// 호스트 러너의 상태. 작업 수는 호스트 전체에서 센다.
    pub fn host_runner_status(&self, scope: &TaskScope) -> RunnerStatus {
        self.runner_registry
            .host_status(&self.runner_context(scope))
    }

    /// 끝난 러너 스레드를 회수한다. 호스트 러너가 켜져 있으면, 정지 중이라 다시 시작하지 못한 workspace 의
    /// 러너를 그 스레드가 끝난 뒤 시작한다. 아직 끝나지 않은 스레드 수를 돌려준다.
    pub fn poll_runner_stops(&self) -> usize {
        let remaining = self.runner_registry.poll_stops();
        self.start_wanted_runners();
        remaining
    }

    /// 호스트 러너가 켜져 있으면, 러너 스레드가 있어야 하는데 없는 workspace 의 러너를 시작한다.
    fn start_wanted_runners(&self) {
        let host = self.runner_registry.host();
        if host.on.load(std::sync::atomic::Ordering::Acquire) {
            let wanted: Vec<u32> = host
                .wanted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .copied()
                .collect();
            let scope = self.host_scope();
            for workspace in wanted {
                if self.runner_registry.is_vacant(workspace) {
                    self.runner_start(&scope, workspace);
                }
            }
        }
    }

    /// 시험 전용. workspace 러너 스레드가 실제로 끝났는가. 회수하지 않는다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn runner_worker_finished(&self, workspace_id: u32) -> Option<bool> {
        self.runner_registry.worker_finished(workspace_id)
    }

    /// 러너가 꺼져 있어도 저장소를 조회해 실제 작업 수를 채운다.
    pub fn runner_status(&self, scope: &TaskScope, workspace_id: u32) -> RunnerStatus {
        self.runner_registry
            .status(&self.runner_context(scope), workspace_id)
    }

    /// 외부 완료 신호를 기다리는 작업의 저장된 dispatch handle을 읽는다.
    pub fn dispatch_handle(
        &self,
        scope: &TaskScope,
        task_id: &str,
    ) -> Option<tasty_agent::DispatchHandle> {
        crate::runner_host::load_dispatch_handle(&self.runner_context(scope), task_id)
    }

    /// 메인 루프 밖의 워커로 옮겨 기다릴 수 있도록 이 engine 범위의 대기 계약을 떼어 준다.
    pub fn awaiter(&self, scope: &TaskScope) -> TaskAwaiter {
        TaskAwaiter {
            memory: self.memory.clone(),
            waker_hub: scope.waker_hub().clone(),
        }
    }
}

/// 한 engine 범위의 task 종결 대기. 허브에 대기자를 먼저 등록한 뒤 저장소를 읽어
/// 조회와 등록 사이에 지나간 완료를 놓치지 않는다.
pub struct TaskAwaiter {
    memory: tasty_memory::writer::MemoryAccess,
    waker_hub: Arc<TaskWakerHub>,
}

impl TaskAwaiter {
    /// None·Some(0)은 무기한 대기다. 저장소 조회가 실패하면 작업이 없는 것으로 본다.
    pub fn await_terminal(
        &self,
        task_id: &tasty_agent::TaskId,
        timeout_ms: Option<u64>,
    ) -> AwaitOutcome {
        // 대기 worker 스레드에서 부른다. 조회는 writer 순서 안에서 앞서 접수된 쓰기를 본다.
        let load_current = || -> Option<TerminalSnapshot> {
            let id = task_id.clone();
            let found = crate::store_call::blocking(&self.memory, move |mem| {
                tasty_agent::TaskStore::locate(&*mem, &id)
            });
            match found {
                Ok(found) => found.map(|(t, revision)| TerminalSnapshot::of(&t, Some(revision))),
                Err(error) => {
                    tracing::warn!(%error, %task_id, "task await lookup failed");
                    None
                }
            }
        };
        self.waker_hub
            .await_terminal(task_id, timeout_ms, load_current)
    }
}

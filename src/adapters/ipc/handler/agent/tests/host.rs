//! 실제 workflow 엔진과 저장소를 둔 호스트. 러너는 켜지 않으므로 요청된 task 실행은 `ready` 로 남고, 러너가
//! 할 전이는 [`Host::store`] 로 만든다.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::{TaskState, TaskStore};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryStore};
use tasty_network_nodes::submit::Submissions;
use tasty_utils::test_wait::holds_by_every;
use tasty_workflow_runtime::read;
use tasty_workflow_runtime::view::{SlotView, WorkflowRun};

use super::super::cli_entry_tests::test_core_builder;
use crate::adapters::test::submissions::FakeSubmissions;
use crate::app::services::AppServices;

/// 시험 호스트의 workflow workspace.
pub(super) const WS: u32 = 1;

pub(super) struct Host {
    pub core: AppServices,
    pub memory: Arc<Mutex<dyn MemoryStorage>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.core.workflows.engine.request_stop();
    }
}

impl Host {
    pub(super) fn new() -> Self {
        let store = MemoryStore::open_in_memory().expect("store");
        Self::with(Arc::new(Mutex::new(store)))
    }

    pub(super) fn with(memory: Arc<Mutex<dyn MemoryStorage>>) -> Self {
        Self::handing_to(memory, Arc::new(FakeSubmissions::default()))
    }

    /// 넘기는 제출이 `submissions` 로 가는 머신.
    pub(super) fn handing_to(
        memory: Arc<Mutex<dyn MemoryStorage>>,
        submissions: Arc<dyn Submissions>,
    ) -> Self {
        let core = test_core_builder()
            .with_memory(memory.clone())
            .with_submissions(submissions)
            .build()
            .expect("core");
        core.workflows.start(&core.tasks);
        Self { core, memory }
    }

    pub(super) fn send(
        &mut self,
        caller: &CallerContext,
        method: &str,
        params: Value,
        key: Option<&str>,
    ) -> JsonRpcResponse {
        let (mut state, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let request = JsonRpcRequest {
            caller_agent_id: None,
            response_timeout_ms: None,
            idempotency_key: key.map(str::to_string),
            session_token: None,
            jsonrpc: "2.0".into(),
            id: Some(json!(1)),
            method: method.into(),
            params,
        };
        super::super::handle_with_caller(&mut self.core, &mut state, &mut engine, &request, caller)
    }

    pub(super) fn call(&mut self, method: &str, params: Value) -> JsonRpcResponse {
        self.send(&CallerContext::local(), method, params, None)
    }

    pub(super) fn ok(&mut self, method: &str, params: Value) -> Value {
        ok(self.call(method, params))
    }

    /// 거절의 코드와 `data`.
    pub(super) fn refused(&mut self, method: &str, params: Value) -> (i32, Value) {
        refused(self.call(method, params))
    }

    /// `task` 하나를 이 머신에서 실행하게 하고 그 task 실행 id 를 돌려준다. 러너가 꺼져 있어 `ready` 다.
    pub(super) fn task_run(&mut self, mut task: Value) -> String {
        task["local"] = json!(true);
        let created = self.ok("agent.task_create", json!({ "task": task }));
        self.requested(created["run_id"].as_str().expect("run id"), "task")
    }

    pub(super) fn run(&self, run_id: &str) -> WorkflowRun {
        let id = run_id.to_string();
        let memory = self.core.memory_access();
        let read = memory.run_blocking(0, move |mem| read::run(&*mem, &id));
        read.expect("memory").expect("a run").expect("the run")
    }

    /// 저장된 실행. 없으면 없다.
    #[cfg(unix)]
    pub(super) fn stored(&self, run_id: &str) -> Option<WorkflowRun> {
        let id = run_id.to_string();
        let memory = self.core.memory_access();
        let read = memory.run_blocking(0, move |mem| read::run(&*mem, &id));
        read.expect("memory").expect("a readable run")
    }

    pub(super) fn slot(&self, run_id: &str, slot: &str) -> SlotView {
        let slots = self.run(run_id).jobs.into_iter().flat_map(|j| j.slots);
        slots
            .into_iter()
            .find(|s| s.id == slot)
            .unwrap_or_else(|| panic!("no slot {slot} in {run_id}"))
    }

    /// 자리의 task 실행이 요청될 때까지 기다린다.
    pub(super) fn requested(&self, run_id: &str, slot: &str) -> String {
        self.until(|host| host.slot(run_id, slot).task_run)
    }

    /// 실행이 끝날 때까지 기다린다.
    pub(super) fn finished(&self, run_id: &str) -> WorkflowRun {
        let ended = |run: &WorkflowRun| run.state == tasty_workflow::RunState::Finished;
        self.until(|host| Some(host.run(run_id)).filter(ended))
    }

    pub(super) fn until<T>(&self, mut what: impl FnMut(&Self) -> Option<T>) -> T {
        let mut found = None;
        let deadline = Instant::now() + Duration::from_secs(30);
        holds_by_every(deadline, Duration::from_millis(5), |_| {
            found = what(self);
            found.is_some()
        });
        found.expect("the state the test waits for")
    }

    pub(super) fn store<T>(&self, body: impl FnOnce(&mut TaskStore<'_>) -> T) -> T {
        let mut memory = self.memory.lock().expect("memory");
        body(&mut TaskStore::new(&mut *memory, HOST_OWNER))
    }

    /// 러너가 회차를 시작한 것처럼 만든다.
    pub(super) fn start(&self, task_run: &str) {
        let id = task_run.to_string();
        self.store(|s| s.set_state(WS, &id, TaskState::Running, 1))
            .expect("running");
    }
}

pub(super) fn ok(response: JsonRpcResponse) -> Value {
    let error = response.error;
    response
        .result
        .unwrap_or_else(|| panic!("expected success: {error:?}"))
}

pub(super) fn refused(response: JsonRpcResponse) -> (i32, Value) {
    let error = response.error.expect("expected an error");
    (error.code, error.data.unwrap_or(Value::Null))
}

/// 이 머신에서 `true` 를 실행하는 task.
pub(super) fn plain() -> Value {
    json!({"local": true, "command": {"kind": "run", "command": ["true"]}})
}

/// 이 머신에서만 도는 job 둘짜리 workflow. 뒤 job 은 앞 job 이 성공해야 열린다.
pub(super) fn two_jobs() -> Value {
    json!({"contract_version": 2, "local": true, "name": "batch", "jobs": [
        {"id": "issue", "graph": {"tasks": [{"id": "review", "task": plain()}]}},
        {"id": "merge", "needs": ["issue"], "graph": {"tasks": [{"id": "decide", "task": plain()}]}}
    ]})
}

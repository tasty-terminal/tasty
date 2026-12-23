//! 재시작 뒤의 입력 대기. human_input 의 대기는 task 레코드에 있어 그대로 남고, agent task 가
//! 선언한 대기는 턴을 더 귀속할 수 없어 `host_restart` 로 닫힌다.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock};
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::json;
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::input_wait::WaitClosed;
use tasty_agent::task::{DeclareOutcome, DeclareRequest, FailureCode, TaskGraphSpec};
use tasty_agent::{Task, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStore, PutOpts, Scope};

use super::purge_and_reload_on_restart;
use crate::runner_host::{RunnerContext, handle_key, handle_value};
use crate::task_waker::TaskWakerHub;

fn ctx() -> (tempfile::TempDir, RunnerContext) {
    let td = tempfile::tempdir().unwrap();
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).unwrap();
    let ctx = RunnerContext {
        scope_stopping: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(mem))),
        agent_seq: Arc::new(AtomicU64::new(0)),
        host_ipc: Arc::new(OnceLock::new()),
        network: Arc::default(),
        task_waker_hub: Arc::new(TaskWakerHub::new()),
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

fn task(ctx: &RunnerContext, id: &str) -> Task {
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .get(1, &id.to_string())
            .unwrap()
            .unwrap()
    })
}

/// v2 task 하나를 제출해 Running 으로 만들고 재시작 전에 저장된 handle 을 둔다.
fn running_with_handle(
    ctx: &RunnerContext,
    id: &str,
    command: serde_json::Value,
    handle: &DispatchHandle,
) {
    tasty_test_support::namespace_owners::publish_fixture();
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref());
        let spec: TaskGraphSpec = serde_json::from_value(
            json!({"contract_version": 2, "tasks": [{"id": id, "command": command}]}),
        )
        .expect("spec");
        store.submit_graph(1, spec, 0).expect("submit");
        store
            .set_state(1, &id.to_string(), TaskState::Running, 10)
            .expect("running");
    });
    let attempt = task(ctx, id).attempt.map(|a| a.id);
    let value = handle_value(serde_json::to_value(handle).unwrap(), attempt.as_deref());
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            &handle_key(id),
            &crate::runner_host::store_keys::with_workspace(&value, 1),
            &PutOpts::default(),
        )
        .unwrap();
    });
}

#[test]
fn a_human_input_wait_is_still_open_after_a_restart_and_its_handle_is_watched_again() {
    let (_td, ctx) = ctx();
    let handle = DispatchHandle::AwaitAnswer {
        wait_id: "1.1".into(),
        deadline_ms: None,
    };
    running_with_handle(
        &ctx,
        "ask",
        json!({"kind": "human_input", "prompt": "Go?"}),
        &handle,
    );

    // 부팅 정리와 수동 러너 시작이 모두 reload 한다.
    for _ in 0..2 {
        let reloaded = purge_and_reload_on_restart(&ctx, 1);
        assert_eq!(reloaded.len(), 1);
        assert!(matches!(reloaded[0].1, DispatchHandle::AwaitAnswer { .. }));
    }
    let stored = task(&ctx, "ask");
    assert_eq!(stored.state, TaskState::Running);
    let wait = stored
        .attempt
        .unwrap()
        .input_wait
        .expect("the wait is still open");
    assert_eq!(wait.wait_id, "1.1");
}

#[test]
fn a_wait_declared_by_an_agent_task_is_closed_as_host_restart_and_the_attempt_fails() {
    let (_td, ctx) = ctx();
    let handle = DispatchHandle::AgentTurn {
        workspace_id: 1,
        task_id: "review".into(),
        attempt_id: "review#1".into(),
        provider: "claude".into(),
        surface_id: 7,
        needs_submission: false,
        deadline_ms: None,
        pending_instruction: None,
        attempt_token: "tok".into(),
    };
    running_with_handle(
        &ctx,
        "review",
        json!({"kind": "agent", "provider": "claude",
               "session": {"kind": "existing", "surface_id": 7}, "instruction": "review"}),
        &handle,
    );
    let declared = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .declare_input(
                1,
                &"review".to_string(),
                DeclareRequest {
                    attempt: 1,
                    token: None,
                    prompt: "Which branch?".into(),
                    choices: None,
                    timeout_ms: None,
                },
                20,
            )
            .expect("declare")
    });
    assert!(matches!(declared, DeclareOutcome::Open { .. }));

    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    let stored = task(&ctx, "review");
    assert!(matches!(stored.state, TaskState::Failed { .. }));
    let failure = stored.typed_result.and_then(|t| t.error).expect("failure");
    assert_eq!(failure.code, Some(FailureCode::AgentUnavailable));
    let attempt = stored.attempt.expect("attempt");
    assert!(attempt.input_wait.is_none());
    assert_eq!(
        attempt.input_waits_closed[0].closed,
        WaitClosed::HostRestart
    );
}

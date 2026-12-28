//! 재시작 복구 — 기록하지 못할 만큼 큰 보고는 러너와 같이 한 번 줄여 기록한다.

use std::sync::OnceLock;
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::task::attempt::SHRUNK_ERROR_LIMIT;
use tasty_memory::MemoryStore;

use super::reload_report::{ReloadReport, record_reload_completion};
use super::*;
use crate::test_runs::{read_in, run_of, sh, started_in};

fn fresh_ctx() -> (tempfile::TempDir, RunnerContext) {
    let td = tempfile::tempdir().unwrap();
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).unwrap();
    let ctx = RunnerContext {
        scope_stopping: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(mem))),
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
        run_root: crate::test_runs::run_root(),
    };
    (td, ctx)
}

/// 줄바꿈 없는 긴 사유의 재시작 복구 보고는 레코드 상한을 넘는다. 줄인 보고는 사유가 상한
/// 안이라 한 번에 기록되고 handle 을 지워도 된다고 답한다.
#[test]
fn a_reload_failure_with_a_long_single_line_reason_is_stored_after_one_shrink() {
    let (_td, ctx) = fresh_ctx();
    let id = started_in(&ctx, run_of("tr-long", sh("true"))).id;
    let report = Completion::failed(None, "e".repeat(1100 * 1024));

    assert!(matches!(
        record_reload_completion(&ctx, 1, &id, report, 1002),
        ReloadReport::Recorded(_)
    ));

    let t = read_in(&ctx, &id);
    let TaskState::Failed { error } = &t.state else {
        panic!("{:?}", t.state);
    };
    assert!(error.len() <= SHRUNK_ERROR_LIMIT, "{}", error.len());
    assert!(
        error.starts_with("eee")
            && error.contains(
                "...(truncated) (the full result could not be stored: memory: value too large"
            ),
        "{error}"
    );
}

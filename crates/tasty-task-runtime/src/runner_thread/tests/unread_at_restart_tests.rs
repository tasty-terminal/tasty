//! 재시작 때 저장소를 읽지 못한 회차. 없는 것으로 보지 않고 다음 tick 이나 다음 시작에 다시 본다.
//! 읽기 실패는 실제 저장소에서 주입한다.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::postprocess::{PostprocessOutcome, PostprocessPhase, PostprocessReport};
use tasty_agent::task::{Completion, TaskGraphSpec};
use tasty_agent::{Task, TaskResult, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use super::{
    PostprocessCause, RunnerRegistry, purge_and_reload_on_restart, purge_stale_agent_state_on_boot,
};
use crate::pool::fixture::{define_slots, holders, task_takes};
use crate::process_gone_tests_support::OwnedChild;
use crate::runner_host::{
    HANDLE_KEY_PREFIX, RunnerContext, handle_key, handle_value, postprocess_result_key,
    run_result_key,
};

const JOB: &str = "job";
const DEAD_PID: u32 = 0xFFFF_FFFE;
const WAIT: Duration = Duration::from_secs(20);

/// 고장을 넣을 수 있는 저장소 위의 문맥. 요소 하나짜리 풀 `gpu` 가 있다.
fn ctx(faults: &Arc<Faults>) -> (tempfile::TempDir, RunnerContext) {
    let store = FaultyStore::new(faults.clone());
    let dir = tempfile::tempdir().unwrap();
    let ctx = RunnerContext {
        scope_stopping: Default::default(),
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(store))),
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
    define_slots(&ctx.pools, dir.path(), "gpu", 1);
    (dir, ctx)
}

fn tasks<R>(ctx: &RunnerContext, f: impl FnOnce(&mut TaskStore) -> R) -> R {
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| f(&mut TaskStore::new(mem, HOST_OWNER, seq.as_ref())))
}

/// 목록으로 읽는다. 주입한 키 읽기 실패를 시험의 조회가 쓰지 않게 한다.
fn job(ctx: &RunnerContext) -> Task {
    let all = tasks(ctx, |store| store.list(1)).expect("the task list");
    all.into_iter().find(|t| t.id == JOB).expect("the job")
}

fn running(ctx: &RunnerContext) -> bool {
    job(ctx).state == TaskState::Running
}

fn put(ctx: &RunnerContext, key: &str, mut value: Value) {
    // handle 은 그 task 가 지정한 workspace 를 값에 싣는다.
    if key.starts_with(crate::runner_host::HANDLE_KEY_PREFIX)
        && let Some(handle) = value.as_object_mut()
    {
        handle.insert("workspace_id".into(), 1.into());
    }
    let (scope, value) = (Scope::Global, MemoryValue::Json(value));
    ctx.with_store(|mem| mem.put(HOST_OWNER, &scope, key, &value, &PutOpts::default()))
        .unwrap();
}

/// 요소 하나인 풀 gpu 의 요소를 쥔 Running 회차. `extra` 를 task 정의에 더한다. 회차 id 를 돌려준다.
fn holding_job(ctx: &RunnerContext, extra: Value) -> String {
    let mut task = json!({"id": JOB,
        "input_schema": {"type": "object", "fields": {"gpu": {"type": "pool_element"}}},
        "bindings": {"gpu": {"take": "gpu"}},
        "command": {"kind": "run", "command": ["true"]}});
    let fields = extra.as_object().expect("fields").clone();
    task.as_object_mut().unwrap().extend(fields);
    let spec: TaskGraphSpec =
        serde_json::from_value(json!({"contract_version": 2, "tasks": [task]})).expect("graph");
    let id = JOB.to_string();
    let attempt = tasks(ctx, |store| {
        store.submit_graph(1, spec, super::now_ms()).unwrap();
        store.set_state(1, &id, TaskState::Running, 1).unwrap();
        store.get(1, &id).unwrap().unwrap().attempt.unwrap().id
    });
    task_takes(&ctx.pools, "gpu", 1, JOB);
    attempt
}

fn put_handle(ctx: &RunnerContext, attempt: &str, handle: &DispatchHandle, started_at: Value) {
    let value = serde_json::to_value(handle).unwrap();
    let MemoryValue::Json(mut value) = handle_value(value, Some(attempt)) else {
        panic!("handle value is JSON");
    };
    value["started_at"] = started_at;
    put(ctx, &handle_key(JOB), value);
}

fn gpu_is_held(ctx: &RunnerContext) -> bool {
    !holders(&ctx.pools, "gpu").is_empty()
}

fn holds(what: impl FnMut() -> bool) -> bool {
    let mut what = what;
    tasty_utils::test_wait::holds_by_every(Instant::now() + WAIT, Duration::from_millis(5), |_| {
        what()
    })
}

/// 러너 하나가 회차를 끝낼 때까지 기다린다. 그 뒤 요소도 돌려줘야 한다.
fn finish(ctx: &RunnerContext, registry: &RunnerRegistry) -> Task {
    assert!(registry.start(ctx.clone(), 1));
    assert!(
        holds(|| !running(ctx)),
        "the runner never came back to the run"
    );
    assert!(
        holds(|| !gpu_is_held(ctx)),
        "the pool member is left behind"
    );
    job(ctx)
}

fn saved_run_result(ctx: &RunnerContext) {
    let attempt = holding_job(ctx, json!({}));
    let handle = DispatchHandle::ShellProcess { pid: DEAD_PID };
    put_handle(ctx, &attempt, &handle, Value::Null);
    let result = json!({"kind": "done", "exit_code": 0, "pid": DEAD_PID});
    put(ctx, &run_result_key(JOB), result);
}

/// 저장된 본 작업의 결과를 읽지 못했으면 결과 불명으로 끝내지 않고 다시 읽는다.
#[test]
fn a_saved_run_result_that_was_not_read_is_read_again() {
    let faults = Arc::new(Faults::default().reading("tasty.agent.run_result."));
    let (_dir, ctx) = ctx(&faults);
    saved_run_result(&ctx);
    Faults::arm(&faults.key_reads, 1);
    let job = finish(&ctx, &RunnerRegistry::new());
    assert_eq!(faults.key_reads.load(Ordering::SeqCst), 0);
    assert_eq!(job.state, TaskState::Succeeded, "{:?}", job.result);
}

/// 부팅 정리는 다시 읽을 tick 이 없으므로 회차와 요소를 남기고 러너 시작에 맡긴다.
#[test]
fn the_boot_cleanup_leaves_a_run_it_could_not_read_to_the_runner() {
    let faults = Arc::new(Faults::default().reading("tasty.agent.run_result."));
    let (_dir, ctx) = ctx(&faults);
    saved_run_result(&ctx);
    Faults::arm(&faults.key_reads, u32::MAX);
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(job(&ctx).state, TaskState::Running);
    assert!(gpu_is_held(&ctx));
    assert_eq!(
        finish(&ctx, &RunnerRegistry::new()).state,
        TaskState::Succeeded
    );
}

/// handle 목록을 읽지 못한 시작도 그 회차를 잊지 않는다.
#[test]
fn a_run_is_found_again_after_the_handles_were_not_listed() {
    let faults = Arc::new(Faults::default().listing(HANDLE_KEY_PREFIX));
    let (_dir, ctx) = ctx(&faults);
    saved_run_result(&ctx);
    Faults::arm(&faults.prefix_lists, 1);
    let job = finish(&ctx, &RunnerRegistry::new());
    assert_eq!(job.state, TaskState::Succeeded, "{:?}", job.result);
}

/// task 목록을 읽지 못한 시작도 이어 갈 실행이 없는 회차의 요소를 돌려준다.
#[test]
fn a_holder_is_found_again_after_the_tasks_were_not_listed() {
    // 시작은 목록을 여러 번 읽는다. 어느 것이 실패해도 같다.
    for failures in 1..=4 {
        let faults = Arc::new(Faults::default().listing("tasty.agent.typed_task."));
        let (_dir, ctx) = ctx(&faults);
        holding_job(&ctx, json!({}));
        let registry = RunnerRegistry::new();
        Faults::arm(&faults.prefix_lists, failures);
        assert!(registry.start(ctx.clone(), 1));
        assert!(holds(|| faults.prefix_lists.load(Ordering::SeqCst) == 0));
        assert!(
            holds(|| !running(&ctx)),
            "{failures}: the runner never came back to the holder"
        );
        // 요소는 실패 상태를 저장한 뒤에 돌려준다(`RunnerContext::settling`). 그 사이에는 아직 쥐고 있다.
        assert!(
            holds(|| !gpu_is_held(&ctx)),
            "{failures}: the pool member is left behind"
        );
        let state = job(&ctx).state;
        assert!(
            matches!(&state, TaskState::Failed { error } if error == "host restart"),
            "{failures}: {state:?}"
        );
    }
}

fn sleeper(group: i32) -> std::process::Child {
    use std::os::unix::process::CommandExt as _;
    let mut command = std::process::Command::new("sleep");
    command.arg("60").process_group(group).spawn().unwrap()
}

fn start_time(pid: u32) -> Value {
    json!(tasty_agent::platform::process_start::start_time(pid).expect("the start time"))
}

/// handle 을 읽지 못했으면 살아 있는 Run 을 실패로 끝내거나 그 요소를 돌려주지 않는다.
#[test]
fn a_live_run_whose_handle_was_not_read_keeps_its_pool_member() {
    let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
    let (_dir, ctx) = ctx(&faults);
    let attempt = holding_job(&ctx, json!({}));
    let child = OwnedChild::leading_group(sleeper(0));
    let handle = DispatchHandle::ShellProcess { pid: child.id() };
    put_handle(&ctx, &attempt, &handle, start_time(child.id()));

    Faults::arm(&faults.key_reads, u32::MAX);
    purge_and_reload_on_restart(&ctx, 1);
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(job(&ctx).state, TaskState::Running);
    assert!(
        gpu_is_held(&ctx),
        "the pool member of a live run was returned"
    );

    let registry = RunnerRegistry::new();
    assert!(registry.start(ctx.clone(), 1));
    drop(child);
    assert!(holds(|| !running(&ctx)));
    let state = job(&ctx).state;
    assert!(matches!(state, TaskState::Unknown { .. }), "{state:?}");
    assert!(holds(|| !gpu_is_held(&ctx)));
}

/// 본 작업을 마치고 첫 후처리를 시작한 회차. 재시도가 남아 있다.
fn in_postprocess(ctx: &RunnerContext) -> String {
    let postprocess = json!({"output_schema": {"type": "boolean"}, "postprocess": {
        "command": ["sh", "-c", "printf true"], "timeout_ms": 10000,
        "retry": {"max_retries": 3}}});
    let attempt = holding_job(ctx, postprocess);
    let main = TaskResult {
        exit_code: Some(0),
        output: None,
        error: None,
    };
    let id = JOB.to_string();
    tasks(ctx, |store| {
        let done = Completion::succeeded(Some(attempt.clone()), main);
        store.complete(1, &id, done, 2).unwrap();
        store.begin_postprocess_run(1, &id, &attempt, 1, 3).unwrap();
    });
    attempt
}

/// 저장된 후처리 보고를 읽지 못했으면 결과 불명으로 끝내지 않고 다시 읽는다.
#[test]
fn a_postprocess_report_that_was_not_read_is_read_again() {
    let faults = Arc::new(Faults::default().reading(&postprocess_result_key("")));
    let (_dir, ctx) = ctx(&faults);
    let attempt = in_postprocess(&ctx);
    let handle = DispatchHandle::PostprocessProcess {
        pid: DEAD_PID,
        run: 1,
    };
    put_handle(&ctx, &attempt, &handle, json!(1));
    let report = PostprocessReport {
        finished_at: None,
        run: 1,
        exit_code: Some(0),
        stderr: None,
        stderr_truncated: false,
        outcome: PostprocessOutcome::Collected {
            stdout: json!(false),
        },
    };
    let report = json!({"attempt_id": attempt, "report": report});
    put(&ctx, &postprocess_result_key(JOB), report);
    Faults::arm(&faults.key_reads, 1);
    let job = finish(&ctx, &RunnerRegistry::new());
    assert_eq!(job.state, TaskState::Succeeded, "{:?}", job.result);
    let output = serde_json::to_value(&job.typed_result.unwrap().output).unwrap();
    assert_eq!(output, json!(false), "the saved report was not used");
}

/// 시간 초과로 끝낸 후처리의 묶음에 구성원이 남았으면, 보고를 읽지 못한 때가 있어도 묶음이 빌 때까지 풀 요소를
/// 쥐고 보고를 반영하지 않는다. 실패하는 읽기가 복원의 것인지 그 뒤 tick 의 것인지를 바꿔 본다.
#[test]
fn an_unread_report_does_not_end_the_wait_for_the_process_group() {
    for passed in 0..3 {
        let faults = Arc::new(Faults::default().reading(&postprocess_result_key("")));
        let (_dir, ctx) = ctx(&faults);
        let attempt = in_postprocess(&ctx);
        let mut leader = sleeper(0);
        let pid = leader.id();
        let started_at = start_time(pid);
        let member = OwnedChild::new(sleeper(pid as i32));
        let handle = DispatchHandle::PostprocessProcess { pid, run: 1 };
        put_handle(&ctx, &attempt, &handle, started_at);
        let report = PostprocessReport::failed(1, PostprocessCause::Timeout, "timed out");
        let report = json!({"attempt_id": attempt, "report": report});
        put(&ctx, &postprocess_result_key(JOB), report);
        leader.kill().unwrap();
        leader.wait().unwrap();

        let reads = Arc::new(AtomicU32::new(0));
        let seen = reads.clone();
        *faults.on_read.lock().unwrap() = Some(Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }));
        Faults::arm(&faults.key_reads_passed, passed);
        Faults::arm(&faults.key_reads, 1);
        let registry = RunnerRegistry::new();
        assert!(registry.start(ctx.clone(), 1));
        let started = |job: &Task| {
            let phase = job.attempt.clone().unwrap().postprocess.unwrap().phase;
            matches!(phase, PostprocessPhase::Started { run: 1, .. })
        };
        // 실패한 읽기 뒤에도 같은 보고를 다시 읽는다.
        let again = passed + 3;
        assert!(
            holds(|| reads.load(Ordering::SeqCst) >= again || !started(&job(&ctx))),
            "passed={passed}: the report is not read again"
        );
        let waiting = job(&ctx);
        let held = gpu_is_held(&ctx);
        drop(member);
        assert!(
            started(&waiting) && !waiting.state.is_terminal(),
            "passed={passed}: judged before the group ended: {:?}",
            waiting.state
        );
        assert!(held, "passed={passed}");
        // 묶음이 비면 저장된 시간 초과를 반영하고 남은 재시도를 실행한다.
        assert!(holds(|| !running(&ctx)), "passed={passed}");
        assert_eq!(job(&ctx).state, TaskState::Succeeded, "passed={passed}");
    }
}

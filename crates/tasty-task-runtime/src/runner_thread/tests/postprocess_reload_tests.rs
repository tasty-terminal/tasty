//! 재시작 복구 — 시작을 기록한 후처리는 다시 실행하지 않고, 예약만 된 실행은 이어서 실행한다.

use serde_json::{Value, json};
use tasty_agent::runner::RunnerLoop;
use tasty_agent::task::postprocess::{PostprocessOutcome, PostprocessReport};
use tasty_agent::task::{Completion, TaskGraphSpec};
use tasty_memory::{MemoryValue, PutOpts};
use tasty_utils::local_path::LocalPathExt as _;

use super::super::runner_host::{handle_value, postprocess_result_key};
use super::*;
use crate::runner_host::HostExecutor;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::{Task, TaskResult};
use tasty_memory::MemoryStore;
use tasty_memory::testing::faults::{Faults, FaultyStore};

fn fresh_ctx() -> (tempfile::TempDir, RunnerContext) {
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
    // 풀을 요구하는 시험이 쓰는 요소 1개짜리 풀.
    crate::pool::fixture::define_slots(&ctx.pools, td.path(), "gpu", 1);
    (td, ctx)
}

const JUDGE: &str = "judge";

fn store_op<R>(ctx: &RunnerContext, f: impl FnOnce(&mut TaskStore) -> R) -> R {
    ctx.with_store(|mem| {
        let seq = ctx.agent_seq.clone();
        let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
        f(&mut store)
    })
}

fn judge(ctx: &RunnerContext) -> Task {
    store_op(ctx, |s| {
        s.get(1, &JUDGE.to_string()).unwrap().expect("task")
    })
}

/// 본 작업까지 끝낸 judge 를 만든다. 후처리는 실행되면 `log` 에 한 줄을 남긴다.
fn after_main(ctx: &RunnerContext, log: &std::path::Path, retry: Value) -> String {
    let script = format!("echo pp >> '{}'; printf true", log.display());
    let mut postprocess = json!({"command": ["sh", "-c", script], "timeout_ms": 10000});
    if !retry.is_null() {
        postprocess["retry"] = retry;
    }
    let spec: TaskGraphSpec = serde_json::from_value(json!({
        "contract_version": 2,
        "tasks": [{"id": JUDGE, "output_schema": {"type": "boolean"}, "postprocess": postprocess,
                   "command": {"kind": "run", "command": ["true"]}}]
    }))
    .expect("graph");
    let id = JUDGE.to_string();
    let attempt = store_op(ctx, |s| {
        s.submit_graph(1, spec, 0).unwrap();
        s.set_state(1, &id, TaskState::Running, 1).unwrap();
        s.get(1, &id).unwrap().unwrap().attempt.unwrap().id
    });
    let main = TaskResult {
        exit_code: Some(0),
        output: None,
        error: None,
    };
    store_op(ctx, |s| {
        s.complete(
            1,
            &id,
            Completion::succeeded(Some(attempt.clone()), main),
            2,
        )
        .unwrap()
    });
    // 이전 호스트가 저장한 본 작업 handle. 복원은 이 handle 이 아니라 회차의 진행을 따른다.
    let handle = handle_value(
        serde_json::to_value(DispatchHandle::ShellProcess { pid: 0xFFFF_FFFE }).unwrap(),
        Some(&attempt),
    );
    let MemoryValue::Json(handle) = handle else {
        panic!("handle value is JSON");
    };
    put(ctx, &handle_key(&id), handle);
    attempt
}

fn put(ctx: &RunnerContext, key: &str, mut value: Value) {
    // handle 은 그 task 가 지정한 workspace 를 값에 싣는다.
    if key.starts_with(crate::runner_host::HANDLE_KEY_PREFIX)
        && let Some(handle) = value.as_object_mut()
    {
        handle.insert("workspace_id".into(), 1.into());
    }
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            key,
            &MemoryValue::Json(value),
            &PutOpts::default(),
        )
        .unwrap()
    });
}

fn begin(ctx: &RunnerContext, attempt: &str, run: u32) {
    store_op(ctx, |s| {
        s.begin_postprocess_run(1, &JUDGE.to_string(), attempt, run, 3)
            .unwrap()
    });
}

/// 재시작한 runner 로 judge 가 끝날 때까지 돌린다.
fn restart_and_finish(ctx: &RunnerContext) -> Task {
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    for (task_id, handle) in reload_persistent_handles(ctx, 1) {
        runner.running.insert(task_id, handle);
    }
    for _ in 0..500 {
        let snapshot = store_op(ctx, |s| s.list(1).unwrap());
        let (a, b) = (ctx.clone(), ctx.clone());
        runner.tick(
            1,
            now_ms(),
            &snapshot,
            move |ws, id, st, n| store_op(&a, |s| s.set_state(ws, id, st, n).map(|_| ())),
            move |ws, id, c, n| store_op(&b, |s| s.complete(ws, id, c, n).map(|_| ())),
        );
        let t = judge(ctx);
        if t.state.is_terminal() {
            return t;
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(10));
    }
    // 마지막 sleep 뒤 러너를 더 돌리지 않고 저장된 상태를 한 번 더 읽는다.
    let t = judge(ctx);
    assert!(t.state.is_terminal(), "judge did not finish: {:?}", t.state);
    t
}

fn runs(log: &std::path::Path) -> usize {
    std::fs::read_to_string(log)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

#[test]
fn a_started_run_without_a_recorded_result_is_not_run_again() {
    let (td, ctx) = fresh_ctx();
    let log = td.path().join_local("pp.log");
    // 재시도가 남아 있어도 결과 불명은 다시 실행하지 않는다.
    let attempt = after_main(&ctx, &log, json!({"max_retries": 3}));
    begin(&ctx, &attempt, 1);
    let t = restart_and_finish(&ctx);
    assert!(
        matches!(&t.state, TaskState::Failed { error } if error.contains("outcome_unknown")),
        "{:?}",
        t.state
    );
    assert_eq!(runs(&log), 0);
}

#[test]
fn a_started_run_with_a_recorded_result_finishes_with_that_result() {
    let (td, ctx) = fresh_ctx();
    let log = td.path().join_local("pp.log");
    let attempt = after_main(&ctx, &log, Value::Null);
    begin(&ctx, &attempt, 1);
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
    put(
        &ctx,
        &postprocess_result_key(JUDGE),
        json!({"attempt_id": attempt, "report": report}),
    );
    let t = restart_and_finish(&ctx);
    assert_eq!(t.state, TaskState::Succeeded, "{:?}", t.result);
    let typed = t.typed_result.unwrap();
    assert_eq!(serde_json::to_value(&typed.output).unwrap(), json!(false));
    assert_eq!(runs(&log), 0);
}

#[test]
fn a_result_from_another_attempt_is_not_used() {
    let (td, ctx) = fresh_ctx();
    let log = td.path().join_local("pp.log");
    let attempt = after_main(&ctx, &log, Value::Null);
    begin(&ctx, &attempt, 1);
    let report = PostprocessReport {
        finished_at: None,
        run: 1,
        exit_code: Some(0),
        stderr: None,
        stderr_truncated: false,
        outcome: PostprocessOutcome::Collected {
            stdout: json!(true),
        },
    };
    put(
        &ctx,
        &postprocess_result_key(JUDGE),
        json!({"attempt_id": format!("{JUDGE}#99"), "report": report}),
    );
    let t = restart_and_finish(&ctx);
    assert!(matches!(&t.state, TaskState::Failed { error } if error.contains("outcome_unknown")));
}

#[test]
fn a_scheduled_run_that_never_started_runs_once_after_the_restart() {
    let (td, ctx) = fresh_ctx();
    let log = td.path().join_local("pp.log");
    after_main(&ctx, &log, Value::Null);
    let t = restart_and_finish(&ctx);
    assert_eq!(t.state, TaskState::Succeeded, "{:?}", t.result);
    assert_eq!(runs(&log), 1);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn gone(pid: i32) -> bool {
    crate::process_gone_tests_support::gone(pid as u32)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn dropping_the_registry_waits_until_the_postprocess_is_stopped_and_recorded() {
    let (td, ctx) = fresh_ctx();
    let pidfile = td.path().join_local("child.pid");
    let pid_s = pidfile.display().to_string();
    let script = format!("sleep 30 & echo $! > '{pid_s}'.tmp; mv '{pid_s}'.tmp '{pid_s}'; wait");
    let spec: TaskGraphSpec = serde_json::from_value(json!({
        "contract_version": 2,
        "tasks": [{"id": JUDGE,
                   "postprocess": {"command": ["sh", "-c", script], "timeout_ms": 60000,
                                   "retry": {"max_retries": 3}},
                   "command": {"kind": "run", "command": ["true"]}}]
    }))
    .expect("graph");
    store_op(&ctx, |s| s.submit_graph(1, spec, 0).unwrap());
    let registry = RunnerRegistry::new();
    assert!(registry.start(ctx.clone(), 1));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            deadline,
            std::time::Duration::from_millis(10),
            |_| pidfile.exists()
        ),
        "postprocess did not start: {:?}",
        judge(&ctx).state
    );
    let child: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // 레지스트리가 손자를 빠뜨려도 시험이 남기지 않는다.
    let mut leftovers = crate::process_gone_tests_support::Leftovers::default();
    leftovers.push(child as u32);
    // 앱 종료 때 서비스 소유자가 사라지는 경로. 돌아온 뒤에는 프로세스 종료가 이어져도 된다.
    drop(registry);
    // SIGKILL 은 보낸 뒤 대상이 다시 스케줄돼야 끝나므로 곧바로 읽지 않고 기다린다. 기한(20초)은
    // 손자의 sleep 30 보다 짧아 그룹을 종료하지 않았으면 여전히 드러난다.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            deadline,
            std::time::Duration::from_millis(10),
            |_| gone(child)
        ),
        "postprocess grandchild {child} survived the shutdown"
    );
    let stored = ctx.with_store(|mem| {
        mem.get(&Scope::Global, &postprocess_result_key(JUDGE))
            .unwrap()
            .map(|e| e.value)
    });
    let Some(MemoryValue::Json(stored)) = stored else {
        panic!("no postprocess report was recorded: {stored:?}");
    };
    assert_eq!(
        stored["report"]["outcome"]["cause"],
        json!("cancelled"),
        "{stored}"
    );
}

/// judge 에 풀 `gpu` 의 요소를 이어 둔다. 이전 호스트의 러너가 실행 전에 받은 것이고, 배정은 호스트가
/// 다시 떠도 그 task 에 남는다.
fn holds_gpu(ctx: &RunnerContext) {
    crate::pool::fixture::task_takes(&ctx.pools, "gpu", 1, JUDGE);
}

/// 풀 gpu(요소 1개)의 요소를 받고 후처리 실행 1 을 시작한 judge. 이전 호스트가 저장한 후처리
/// handle 은 `pid`·`started_at` 를 가리킨다.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn holding_judge_in_postprocess(ctx: &RunnerContext, pid: u32, started_at: u64) {
    let spec: TaskGraphSpec = serde_json::from_value(json!({
        "contract_version": 2,
        "tasks": [{"id": JUDGE, "output_schema": {"type": "boolean"},
                   "input_schema": {"type": "object",
                                    "fields": {"gpu": {"type": "pool_element"}}},
                   "bindings": {"gpu": {"take": "gpu"}},
                   "postprocess": {"command": ["true"], "timeout_ms": 10000,
                                   "retry": {"max_retries": 3}},
                   "command": {"kind": "run", "command": ["true"]}}]
    }))
    .expect("graph");
    let id = JUDGE.to_string();
    let attempt = store_op(ctx, |s| {
        s.submit_graph(1, spec, 0).unwrap();
        s.set_state(1, &id, TaskState::Running, 1).unwrap();
        s.get(1, &id).unwrap().unwrap().attempt.unwrap().id
    });
    let main = TaskResult {
        exit_code: Some(0),
        output: None,
        error: None,
    };
    store_op(ctx, |s| {
        s.complete(
            1,
            &id,
            Completion::succeeded(Some(attempt.clone()), main),
            2,
        )
        .unwrap()
    });
    begin(ctx, &attempt, 1);
    let handle = handle_value(
        serde_json::to_value(DispatchHandle::PostprocessProcess { pid, run: 1 }).unwrap(),
        Some(&attempt),
    );
    let MemoryValue::Json(mut handle) = handle else {
        panic!("handle value is JSON");
    };
    handle["started_at"] = json!(started_at);
    put(ctx, &handle_key(&id), handle);
    holds_gpu(ctx);
}

/// 풀 `gpu` 의 요소를 쥔 task.
fn gpu_holders(ctx: &RunnerContext) -> Vec<String> {
    crate::pool::fixture::holders(&ctx.pools, "gpu")
}

/// 이전 호스트가 띄운 후처리처럼 새 프로세스 그룹에서 오래 도는 프로세스. 회수는 별도 스레드가
/// 하고, 그 스레드를 돌려준다. 끝낸 뒤 join 하면 회수까지 끝난 것이 확정된다.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn spawn_postprocess_like() -> (
    u32,
    u64,
    std::thread::JoinHandle<std::io::Result<std::process::ExitStatus>>,
) {
    use std::os::unix::process::CommandExt;
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = child.id();
    let started_at = tasty_agent::platform::process_start::start_time(pid).unwrap();
    let reaper = std::thread::spawn(move || child.wait());
    (pid, started_at, reaper)
}

/// 러너 시작처럼 정리·복원한 뒤 복원한 회차를 넘겨받은 runner.
fn restarted_runner(ctx: &RunnerContext) -> RunnerLoop<HostExecutor> {
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    for (task_id, handle) in purge_and_reload_on_restart(ctx, 1) {
        restart_holders::adopt_reloaded(ctx, 1, &mut runner.executor, &task_id).unwrap();
        runner.running.insert(task_id, handle);
    }
    runner
}

/// 실제 러너 시작 경로로 만든 runner.
fn started_runner(ctx: &RunnerContext) -> RunnerLoop<HostExecutor> {
    restored_runner(ctx, 1, Arc::new(AtomicBool::new(false))).0
}

fn use_faulty_store(ctx: &mut RunnerContext, faults: &Arc<Faults>) {
    let store = FaultyStore::new(faults.clone());
    ctx.memory = tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(store)));
}

fn tick(ctx: &RunnerContext, runner: &mut RunnerLoop<HostExecutor>) {
    let snapshot = store_op(ctx, |s| s.list(1).unwrap());
    let (a, b) = (ctx.clone(), ctx.clone());
    runner.tick(
        1,
        now_ms(),
        &snapshot,
        move |ws, id, st, n| store_op(&a, |s| s.set_state(ws, id, st, n).map(|_| ())),
        move |ws, id, c, n| store_op(&b, |s| s.complete(ws, id, c, n).map(|_| ())),
    );
}

fn tick_until(
    ctx: &RunnerContext,
    runner: &mut RunnerLoop<HostExecutor>,
    what: &str,
    done: impl Fn() -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut started = false;
    let held =
        tasty_utils::test_wait::holds_by_every(deadline, std::time::Duration::ZERO, |last| {
            if !last && std::mem::replace(&mut started, true) {
                tick(ctx, runner);
                tasty_utils::time::sleep(std::time::Duration::from_millis(10));
            }
            done()
        });
    assert!(held, "{what}: {:?}", judge(ctx).state);
}

/// 재시작 뒤에도 살아 있는 후처리의 task 에는 풀 요소가 이어진 채 남고 끝날 때까지 쥔다. 끝나면 결과를
/// 받을 수 없어 결과 불명으로 끝나고 그때 반환한다. 다시 실행하지 않는다.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_live_postprocess_keeps_its_pool_member_across_a_restart_until_it_ends() {
    let (_td, ctx) = fresh_ctx();
    let (pid, started_at, reaper) = spawn_postprocess_like();
    holding_judge_in_postprocess(&ctx, pid, started_at);

    let mut runner = restarted_runner(&ctx);
    for _ in 0..5 {
        tick(&ctx, &mut runner);
    }
    assert_eq!(judge(&ctx).state, TaskState::Running);
    assert_eq!(
        gpu_holders(&ctx),
        vec![JUDGE.to_string()],
        "살아 있는 후처리의 풀 요소를 쥐고 있지 않다"
    );
    assert!(
        crate::pool::fixture::outsider_takes(&ctx.pools, "gpu", 7).is_none(),
        "살아 있는 후처리의 풀 요소를 다른 요청이 받았다"
    );

    // SAFETY: 이 시험이 띄운 프로세스 그룹이다.
    assert_eq!(unsafe { libc::kill(-(pid as i32), libc::SIGKILL) }, 0);
    // 회수 전 종료 상태(좀비)는 러너가 살아 있다고 본다. 회수가 끝난 뒤부터 tick 을 센다.
    reaper.join().unwrap().unwrap();
    tick_until(&ctx, &mut runner, "unknown after the end", || {
        judge(&ctx).state.is_terminal()
    });
    let state = judge(&ctx).state;
    assert!(
        matches!(&state, TaskState::Failed { error } if error.contains("outcome_unknown") && error.contains("ended after a host restart")),
        "{state:?}"
    );
    tick_until(&ctx, &mut runner, "pool member returned", || {
        gpu_holders(&ctx).is_empty()
    });
}

/// 재시작 동안 끝난 후처리(저장된 보고 없음)는 부팅 정리가 결과 불명으로 끝내고 풀 요소를 돌려준다.
/// 점유를 쥐었다는 이유로 `host restart` 실패가 되지 않는다.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_postprocess_that_ended_during_the_restart_ends_unknown_at_the_cleanup() {
    let (_td, ctx) = fresh_ctx();
    let (pid, started_at, reaper) = spawn_postprocess_like();
    // SAFETY: 이 시험이 띄운 프로세스 그룹이다.
    assert_eq!(unsafe { libc::kill(-(pid as i32), libc::SIGKILL) }, 0);
    // 부팅 정리는 회수 전 종료 상태(좀비)도 살아 있다고 본다(`run_group::is_running`). 좀비가 된 것만
    // 보고 정리를 부르면 회수가 늦을 때 task 가 Running 에 남으므로 회수 스레드를 join 한다.
    reaper.join().unwrap().unwrap();
    holding_judge_in_postprocess(&ctx, pid, started_at);

    purge_stale_agent_state_on_boot(&ctx, &[1]);
    let state = judge(&ctx).state;
    assert!(
        matches!(&state, TaskState::Failed { error } if error.contains("outcome_unknown")),
        "{state:?}"
    );
    assert!(gpu_holders(&ctx).is_empty());
}

/// 리더는 끝났는데 그룹 구성원이 남은 채 재시작한 경우(`/bin/sh` 가 없어 리더만 호스트 수명에
/// 묶었거나, 구성원이 감시자의 유예 안에 아직 끝나지 않은 경우). 재시작 판정은 리더만 보므로 task 는 결과 불명으로 끝나고 풀 요소를 돌려준다. 리더가
/// 끝난 그룹에는 신호를 보내지 않는다(그 id 가 다시 쓰였을 수 있다).
#[cfg(target_os = "linux")]
#[test]
fn a_dead_leader_ends_unknown_even_while_its_group_member_lives() {
    use std::os::unix::process::CommandExt;
    let (td, ctx) = fresh_ctx();
    let pidfile = td.path().join_local("member.pid");
    let pid_s = pidfile.display().to_string();
    let mut leader = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "sleep 60 & echo $! > '{pid_s}'.tmp; mv '{pid_s}'.tmp '{pid_s}'; wait"
        ))
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = leader.id();
    let started_at = tasty_agent::platform::process_start::start_time(pid).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut member = None;
    assert!(
        tasty_utils::test_wait::holds_by_every(
            deadline,
            std::time::Duration::from_millis(10),
            |_| {
                member = std::fs::read_to_string(&pidfile)
                    .ok()
                    .and_then(|s| s.trim().parse::<i32>().ok());
                member.is_some()
            }
        ),
        "member never started"
    );
    let member: i32 = member.expect("member pid");
    // 리더에게만 간 종료 신호를 흉내 낸다.
    // SAFETY: 이 시험이 띄운 리더에게만 보낸다.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    leader.wait().unwrap();
    holding_judge_in_postprocess(&ctx, pid, started_at);

    purge_stale_agent_state_on_boot(&ctx, &[1]);
    let state = judge(&ctx).state;
    assert!(
        matches!(&state, TaskState::Failed { error } if error.contains("outcome_unknown")),
        "{state:?}"
    );
    assert!(gpu_holders(&ctx).is_empty());
    // 신호는 비동기로 처리되므로 정리가 보낸 신호가 있었다면 드러날 시간을 둔다.
    let watch_until = std::time::Instant::now() + std::time::Duration::from_millis(500);
    let mut member_left = !gone(member);
    while member_left && std::time::Instant::now() < watch_until {
        tasty_utils::time::sleep(std::time::Duration::from_millis(10));
        member_left = !gone(member);
    }
    // SAFETY: 이 시험의 리더가 띄운 프로세스다.
    unsafe { libc::kill(member, libc::SIGKILL) };
    assert!(member_left, "재시작 판정이 남은 그룹 구성원을 끝냈다");
}

/// 재시작 뒤 넘겨받은 살아 있는 후처리를 취소하면 그 그룹을 끝내고, 끝난 것을 확인한 뒤 반환한다.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn cancelling_a_restored_postprocess_kills_it_before_its_pool_member_returns() {
    let (_td, ctx) = fresh_ctx();
    // 종료 확인은 러너가 tick 마다 한다. 회수 스레드는 기다리지 않는다.
    let (pid, started_at, _reaper) = spawn_postprocess_like();
    holding_judge_in_postprocess(&ctx, pid, started_at);
    let mut runner = restarted_runner(&ctx);
    tick(&ctx, &mut runner);
    assert_eq!(gpu_holders(&ctx), vec![JUDGE.to_string()]);
    store_op(&ctx, |s| s.cancel(1, &JUDGE.to_string(), 5).unwrap());
    tick_until(&ctx, &mut runner, "pool member returned", || {
        gpu_holders(&ctx).is_empty()
    });
    assert!(gone(pid as i32), "취소한 후처리가 남았다");
}

/// 풀 gpu(요소 1개)의 요소를 받고 후처리를 기다리는 judge. `retry_wait` 이면 실행 1 이 실패해 실행 2 를
/// 기다리고(저장된 handle 은 끝난 실행 1 의 후처리 handle), 아니면 본 작업만 끝났다(저장된 handle 은
/// 본 작업의 Run handle). 후처리는 실행되면 `log` 에 한 줄을 남기고 true 를 낸다.
fn holding_judge_pending(ctx: &RunnerContext, log: &std::path::Path, retry_wait: bool) {
    let script = format!("echo pp >> '{}'; printf true", log.display());
    let spec: TaskGraphSpec = serde_json::from_value(json!({
        "contract_version": 2,
        "tasks": [{"id": JUDGE, "output_schema": {"type": "boolean"},
                   "input_schema": {"type": "object",
                                    "fields": {"gpu": {"type": "pool_element"}}},
                   "bindings": {"gpu": {"take": "gpu"}},
                   "postprocess": {"command": ["sh", "-c", script], "timeout_ms": 10000,
                                   "retry": {"max_retries": 3, "delay_ms": 200}},
                   "command": {"kind": "run", "command": ["true"]}}]
    }))
    .expect("graph");
    let id = JUDGE.to_string();
    let attempt = store_op(ctx, |s| {
        s.submit_graph(1, spec, 0).unwrap();
        s.set_state(1, &id, TaskState::Running, 1).unwrap();
        s.get(1, &id).unwrap().unwrap().attempt.unwrap().id
    });
    let main = TaskResult {
        exit_code: Some(0),
        output: None,
        error: None,
    };
    store_op(ctx, |s| {
        s.complete(
            1,
            &id,
            Completion::succeeded(Some(attempt.clone()), main),
            2,
        )
        .unwrap()
    });
    let handle = if retry_wait {
        begin(ctx, &attempt, 1);
        let failed = PostprocessReport::failed(
            1,
            tasty_agent::task::postprocess::PostprocessCause::NonzeroExit,
            "exited with code 1",
        );
        store_op(ctx, |s| {
            s.complete(
                1,
                &id,
                Completion::postprocessed(Some(attempt.clone()), failed),
                now_ms(),
            )
            .unwrap()
        });
        DispatchHandle::PostprocessProcess {
            pid: 0xFFFF_FFFE,
            run: 1,
        }
    } else {
        DispatchHandle::ShellProcess { pid: 0xFFFF_FFFE }
    };
    let phase = judge(ctx).attempt.unwrap().postprocess.unwrap().phase;
    assert!(
        matches!(phase, tasty_agent::task::postprocess::PostprocessPhase::Pending { run, .. } if run == if retry_wait { 2 } else { 1 }),
        "{phase:?}"
    );
    let MemoryValue::Json(handle) =
        handle_value(serde_json::to_value(handle).unwrap(), Some(&attempt))
    else {
        panic!("handle value is JSON");
    };
    put(ctx, &handle_key(&id), handle);
    holds_gpu(ctx);
}

/// 후처리를 기다리던 회차는 재시작을 넘어 풀 요소를 쥔 채 예약대로 후처리를 실행하고,
/// 끝난 뒤 반환한다. 풀 요소를 받는다는 이유로 `host restart` 실패가 되지 않는다.
#[test]
fn a_pending_postprocess_keeps_its_pool_member_and_runs_as_scheduled_after_a_restart() {
    for retry_wait in [false, true] {
        let (td, ctx) = fresh_ctx();
        let log = td.path().join_local("pp.log");
        holding_judge_pending(&ctx, &log, retry_wait);

        purge_stale_agent_state_on_boot(&ctx, &[1]);
        assert_eq!(
            judge(&ctx).state,
            TaskState::Running,
            "retry_wait={retry_wait}"
        );
        assert_eq!(
            gpu_holders(&ctx),
            vec![JUDGE.to_string()],
            "retry_wait={retry_wait}: 부팅 정리가 요소를 돌려줬다"
        );

        let mut runner = restarted_runner(&ctx);
        assert_eq!(
            gpu_holders(&ctx),
            vec![JUDGE.to_string()],
            "retry_wait={retry_wait}"
        );
        tick_until(&ctx, &mut runner, "postprocess ran", || {
            judge(&ctx).state.is_terminal()
        });
        assert_eq!(
            judge(&ctx).state,
            TaskState::Succeeded,
            "retry_wait={retry_wait}"
        );
        assert_eq!(runs(&log), 1);
        tick_until(&ctx, &mut runner, "pool member returned", || {
            gpu_holders(&ctx).is_empty()
        });
    }
}

/// 본 작업은 끝났고 결과도 저장됐지만 task 에 반영하기 전에 재시작한 회차. 결과를 되찾은 뒤 남은 후처리를
/// 실행하고 풀 요소를 돌려준다.
#[test]
fn a_recovered_main_result_goes_on_to_the_postprocess_and_returns_its_pool_member() {
    for boots in [false, true] {
        let case = format!("boots={boots}");
        let (td, ctx) = fresh_ctx();
        let log = td.path().join_local("pp.log");
        holding_judge_with_a_saved_main_result(&ctx, &log);

        if boots {
            purge_stale_agent_state_on_boot(&ctx, &[1]);
        }
        let mut runner = restarted_runner(&ctx);
        assert_eq!(
            gpu_holders(&ctx),
            vec![JUDGE.to_string()],
            "{case}: 후처리가 남았는데 풀 요소를 쥐고 있지 않다"
        );
        tick_until(&ctx, &mut runner, &case, || judge(&ctx).state.is_terminal());
        assert_eq!(judge(&ctx).state, TaskState::Succeeded, "{case}");
        assert_eq!(runs(&log), 1, "{case}");
        tick_until(&ctx, &mut runner, &case, || gpu_holders(&ctx).is_empty());
    }
}

/// 풀 gpu(요소 1개)의 요소를 받은 judge. 본 작업이 성공한 결과는 저장됐지만 task 에는 아직 반영하지 않았다.
fn holding_judge_with_a_saved_main_result(ctx: &RunnerContext, log: &std::path::Path) {
    let script = format!("echo pp >> '{}'; printf true", log.display());
    let spec: TaskGraphSpec = serde_json::from_value(json!({
        "contract_version": 2,
        "tasks": [{"id": JUDGE, "output_schema": {"type": "boolean"},
                   "input_schema": {"type": "object",
                                    "fields": {"gpu": {"type": "pool_element"}}},
                   "bindings": {"gpu": {"take": "gpu"}},
                   "postprocess": {"command": ["sh", "-c", script], "timeout_ms": 10000},
                   "command": {"kind": "run", "command": ["true"]}}]
    }))
    .expect("graph");
    let id = JUDGE.to_string();
    let attempt = store_op(ctx, |s| {
        s.submit_graph(1, spec, 0).unwrap();
        s.set_state(1, &id, TaskState::Running, 1).unwrap();
        s.get(1, &id).unwrap().unwrap().attempt.unwrap().id
    });
    let pid = 0xFFFF_FFFE_u32;
    let MemoryValue::Json(handle) = handle_value(
        serde_json::to_value(DispatchHandle::ShellProcess { pid }).unwrap(),
        Some(&attempt),
    ) else {
        panic!("handle value is JSON");
    };
    put(ctx, &handle_key(&id), handle);
    holds_gpu(ctx);
    put(
        ctx,
        &super::super::runner_host::run_result_key(&id),
        json!({"kind": "done", "exit_code": 0, "pid": pid}),
    );
}

/// 되찾은 본 작업의 점유를 넘겨받는 동안 저장소 읽기가 한 번 실패해도, 후처리까지 끝난 뒤 풀 요소가 남지 않는다.
/// 몇 번째 읽기가 실패하는지를 바꿔 가며 모두 본다.
#[test]
fn one_failed_read_during_the_start_does_not_leave_the_pool_member_behind() {
    for key in [
        "tasty.agent.typed_task.",
        "tasty.agent.run_result.",
        HANDLE_KEY_PREFIX,
    ] {
        let mut missed = false;
        for passed in 0.. {
            let case = format!("{key} 읽기 {passed}번 뒤 실패");
            let (td, mut ctx) = fresh_ctx();
            let faults = Arc::new(Faults::default().reading(key));
            use_faulty_store(&mut ctx, &faults);
            let log = td.path().join_local("pp.log");
            holding_judge_with_a_saved_main_result(&ctx, &log);

            Faults::arm(&faults.key_reads_passed, passed);
            Faults::arm(&faults.key_reads, 1);
            let (mut runner, mut unread) =
                restored_runner(&ctx, 1, Arc::new(AtomicBool::new(false)));
            let failed = faults
                .key_reads
                .swap(0, std::sync::atomic::Ordering::SeqCst)
                == 0;
            Faults::arm(&faults.key_reads_passed, 0);
            // 시작할 때 이어받지 못한 회차는 같은 러너의 다음 tick 이 이어받는다.
            let taken = runner.running.contains_key(JUDGE);
            retry_unread(&ctx, 1, &mut runner, &mut unread);
            assert!(!unread.is_left(), "{case}");
            assert!(
                runner.running.contains_key(JUDGE) || judge(&ctx).state.is_terminal(),
                "{case}: 회차를 잊었다"
            );
            missed |= !taken;
            if !judge(&ctx).state.is_terminal() {
                tick_until(&ctx, &mut runner, &case, || judge(&ctx).state.is_terminal());
            }
            assert!(gpu_holders(&ctx).is_empty(), "{case}: 풀 요소가 남았다");
            if !failed {
                assert!(passed > 0, "{key} 를 읽지 않았다");
                break;
            }
        }
        assert!(missed, "{key}: 읽기 실패가 복원에 닿지 않았다");
    }
}

/// 이어 갈 수 없는 후처리 단계의 회차를 저장한다. `started` 면 후처리의 시작을 적은 뒤 그 handle 은 저장하지
/// 못해 본 작업의 handle 이 남았고, 아니면 후처리 단계에서 이어 갈 수 없는 대기 handle 이 남았다.
fn unresumable_postprocess(ctx: &RunnerContext, log: &std::path::Path, started: bool) {
    holding_judge_pending(ctx, log, false);
    let attempt = judge(ctx).attempt.unwrap().id;
    if started {
        begin(ctx, &attempt, 1);
    } else {
        let external = DispatchHandle::AwaitExternal {
            wait_key: "1".into(),
            deadline_ms: u64::MAX,
        };
        let MemoryValue::Json(external) =
            handle_value(serde_json::to_value(external).unwrap(), Some(&attempt))
        else {
            panic!("handle value is JSON");
        };
        put(ctx, &handle_key(JUDGE), external);
    }
}

fn handle_is_left(ctx: &RunnerContext) -> bool {
    ctx.with_store(|mem| mem.get(&Scope::Global, &handle_key(JUDGE)).unwrap())
        .is_some()
}

/// 이어 갈 수 없는 후처리 단계의 회차는 host restart 실패로 끝난다. 후처리를 시작하지 않고, 쥐고 있던
/// 풀 요소를 돌려준다.
#[test]
fn an_unresumable_postprocess_fails_without_running_and_holds_no_pool_member() {
    for started in [false, true] {
        let (td, ctx) = fresh_ctx();
        let log = td.path().join_local("pp.log");
        unresumable_postprocess(&ctx, &log, started);

        let mut runner = started_runner(&ctx);
        tick(&ctx, &mut runner);
        tick(&ctx, &mut runner);
        let state = judge(&ctx).state;
        assert!(
            matches!(&state, TaskState::Failed { error } if error == "host restart"),
            "started={started}: {state:?}"
        );
        assert!(gpu_holders(&ctx).is_empty(), "started={started}");
        assert!(!handle_is_left(&ctx), "started={started}");
        assert_eq!(runs(&log), 0, "started={started}");
    }
}

/// 앞 정리가 예산 예약을 돌려주지 못한 후처리 단계의 회차도 host restart 실패로 끝난다. 후처리를 시작하지 않고,
/// 남은 handle 로 다음 정리가 예약을 돌려준다.
#[test]
fn an_unresumable_postprocess_fails_even_if_its_reservation_could_not_be_returned() {
    use tasty_agent::budget::{self, EntryOrigin, EntryState, LedgerStore};
    let (td, mut ctx) = fresh_ctx();
    let faults = Arc::new(Faults::default().reading(budget::STATE_KEY));
    use_faulty_store(&mut ctx, &faults);
    let memory = budget::Budget {
        cpu_millis: None,
        memory_mib: Some(8 * 1024),
    };
    ctx.budget.set_budget(memory);
    let log = td.path().join_local("pp.log");
    unresumable_postprocess(&ctx, &log, true);
    // 이전 호스트가 이 회차로 받은 승인 예약.
    ctx.with_store(|mem| {
        let at = budget::Context {
            budget: memory,
            now_ms: 1,
            pressure: budget::PressureReading::Unmeasured,
            probe: &budget::SystemProbe,
        };
        let amount = budget::Amount {
            cpu_millis: 0,
            memory_mib: 1024,
        };
        let granted = LedgerStore::new(mem, HOST_OWNER)
            .transact(|l| budget::runner_request(l, 1, JUDGE, amount, &at))
            .unwrap();
        assert_eq!(granted, budget::GateDecision::Granted);
    });
    let reserved = || {
        ctx.with_store(|mem| {
            let ledger = LedgerStore::new(mem, HOST_OWNER).load().unwrap();
            ledger.entries.iter().any(|e| {
                e.state == EntryState::Granted
                    && matches!(&e.origin, EntryOrigin::Runner { task_id, .. } if task_id == JUDGE)
            })
        })
    };

    Faults::arm(&faults.key_reads, u32::MAX);
    let mut runner = started_runner(&ctx);
    tick(&ctx, &mut runner);
    tick(&ctx, &mut runner);
    Faults::arm(&faults.key_reads, 0);
    let state = judge(&ctx).state;
    assert!(
        matches!(&state, TaskState::Failed { error } if error == "host restart"),
        "{state:?}"
    );
    assert!(
        reserved() && handle_is_left(&ctx),
        "돌려주지 못한 예약이 있는데 handle 을 지웠다"
    );
    settle::settle_unwatched_handles(&ctx, 1, &mut Default::default(), |_| false);
    assert!(!reserved() && !handle_is_left(&ctx));
    assert_eq!(runs(&log), 0);
}

/// 시간 초과로 끝낸 후처리의 보고를 반영하기 전에 다시 시작해도, 묶음에 구성원이 남은 동안 보고를 반영하지
/// 않고 풀 요소를 쥔다. 묶음의 구성원은 시험의 자식이라 시험이 회수할 때까지 묶음에 남는다.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_restart_still_waits_for_the_group_of_a_timed_out_postprocess() {
    use std::os::unix::process::CommandExt;
    let (_td, ctx) = fresh_ctx();
    let sleeper = |group: i32| {
        std::process::Command::new("sleep")
            .arg("60")
            .process_group(group)
            .spawn()
            .unwrap()
    };
    let mut leader = sleeper(0);
    let pid = leader.id();
    let started_at = tasty_agent::platform::process_start::start_time(pid).unwrap();
    let mut member = sleeper(pid as i32);
    holding_judge_in_postprocess(&ctx, pid, started_at);
    let attempt = judge(&ctx).attempt.unwrap().id;
    let report = PostprocessReport::failed(1, PostprocessCause::Timeout, "timed out");
    put(
        &ctx,
        &postprocess_result_key(JUDGE),
        json!({"attempt_id": attempt, "report": report}),
    );
    leader.kill().unwrap();
    leader.wait().unwrap();

    let mut runner = started_runner(&ctx);
    tick(&ctx, &mut runner);
    tick(&ctx, &mut runner);
    let (waiting, held) = (judge(&ctx), gpu_holders(&ctx));
    member.kill().unwrap();
    member.wait().unwrap();
    let phase = waiting.attempt.unwrap().postprocess.unwrap().phase;
    assert!(
        matches!(phase, PostprocessPhase::Started { run: 1, .. }),
        "묶음이 비기 전에 보고를 반영했다: {phase:?}"
    );
    assert_eq!(held, vec![JUDGE.to_string()]);
    // 묶음이 비면 저장된 시간 초과 보고를 반영해 남은 재시도를 예약한다.
    tick_until(&ctx, &mut runner, "the timeout was reported", || {
        let phase = judge(&ctx).attempt.unwrap().postprocess.unwrap().phase;
        !matches!(phase, PostprocessPhase::Started { run: 1, .. })
    });
    assert!(!matches!(judge(&ctx).state, TaskState::Unknown { .. }));
}

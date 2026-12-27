//! 취소한 task 의 프로세스: 프로세스 묶음을 끝내고 종료를 확인한 뒤에 풀 요소를 반환한다.
//! 러너가 지켜볼 때(tick 이 종결을 흡수), 러너가 없을 때(취소 시 바로), 재시작 뒤(reload)를 본다.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::platform::process_start;
use tasty_agent::runner::{DispatchOutcome, PollOutcome, TaskExecutor};
use tasty_agent::{Task, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryStore, MemoryValue, PutOpts, Scope};

use crate::pool::PoolManager;
use crate::pool::fixture::{define_slots, task_takes, wants};
use crate::process_gone_tests_support::gone;
use crate::runner_host::{HostExecutor, RunnerContext, handle_key};
use crate::test_runs::{run_of, sh, stored};
use crate::{TaskScope, TaskService};

const WAIT: Duration = Duration::from_secs(10);

fn memory(dir: &Path) -> Arc<Mutex<dyn MemoryStorage>> {
    Arc::new(Mutex::new(
        MemoryStore::open(&dir.join_local("mem.db")).unwrap(),
    ))
}

/// `dir` 에 요소 1개짜리 풀 `gpu` 를 정의하고 그 배정 표를 돌려준다.
fn gpu_pool(pools: &PoolManager, dir: &Path) -> PoolManager {
    define_slots(pools, dir, "gpu", 1);
    pools.clone()
}

fn ctx_on(memory: Arc<Mutex<dyn MemoryStorage>>) -> RunnerContext {
    RunnerContext {
        scope_stopping: Arc::new(AtomicBool::new(false)),
        memory: tasty_memory::writer::MemoryAccess::inline(memory),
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
    }
}

/// 자식이 손자를 만들고 손자의 PID 를 `pid_file` 에 쓴 뒤 기다리는 명령.
fn family_script(pid_file: &Path) -> String {
    format!("sleep 60 & echo $! > {}; wait", pid_file.display())
}

fn read_pid(pid_file: &Path) -> u32 {
    let deadline = Instant::now() + WAIT;
    let mut pid = None;
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(10), |_| {
            pid = std::fs::read_to_string(pid_file)
                .ok()
                .and_then(|s| s.trim().parse().ok());
            pid.is_some()
        }),
        "grandchild pid was not written"
    );
    pid.expect("pid")
}

fn eventually_gone(pid: u32) -> bool {
    let deadline = Instant::now() + WAIT;
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(10), |_| gone(pid))
}

/// 이전 호스트가 띄운 Run 처럼 새 프로세스 그룹으로 실행한다. 회수는 별도 스레드가 한다(재시작
/// 뒤에는 init 이, 같은 호스트에서는 watcher 가 회수한다).
fn spawn_family(pid_file: &Path) -> (u32, u64, u32) {
    let mut cmd = std::process::Command::new("sh");
    cmd.arg("-c").arg(family_script(pid_file)).process_group(0);
    let mut child = cmd.spawn().unwrap();
    let pid = child.id();
    let started_at = process_start::start_time(pid).unwrap();
    std::thread::spawn(move || child.wait());
    (pid, started_at, read_pid(pid_file))
}

/// 풀 `gpu` 의 요소 하나를 입력 `gpu` 로 받는 실행.
fn run_task(mem: &Arc<Mutex<dyn MemoryStorage>>, pid_file: &Path) -> Task {
    run_command(mem, family_script(pid_file))
}

fn run_command(mem: &Arc<Mutex<dyn MemoryStorage>>, script: String) -> Task {
    let run = wants(run_of("tr-family", sh(&script)), "gpu", "gpu");
    stored(&mut *mem.lock().unwrap(), run)
}

/// 러너가 요소를 받고 실행한 뒤 멈췄거나 호스트가 다시 뜬 상태: Running 이고, 실행 handle 이 저장돼 있고,
/// 풀 `gpu` 의 요소가 그 task 에 이어져 있다. 배정은 호스트가 다시 떠도 남는다.
fn hold(mem: &Arc<Mutex<dyn MemoryStorage>>, pools: &PoolManager, id: &str, pid: u32, t: u64) {
    let attempt = running_attempt(mem, id);
    put_handle(mem, id, &handle_record(pid, t, attempt.as_deref()));
    task_takes(pools, "gpu", 1, id);
}

/// 저장소에서 task 를 취소한다. 러너는 다음 tick 에 이것을 보고 회차를 놓는다.
fn cancel_stored(mem: &Arc<Mutex<dyn MemoryStorage>>, id: &str) {
    let mut guard = mem.lock().unwrap();
    TaskStore::new(&mut *guard, HOST_OWNER)
        .cancel(1, &id.to_string(), 2000)
        .unwrap();
}

/// 풀 `gpu` 의 요소를 쥔 task.
fn gpu_holders(pools: &PoolManager) -> Vec<String> {
    crate::pool::fixture::holders(pools, "gpu")
}

fn handle_left(mem: &Arc<Mutex<dyn MemoryStorage>>, id: &str) -> bool {
    let guard = mem.lock().unwrap();
    guard
        .get(&Scope::Global, &handle_key(id))
        .unwrap()
        .is_some()
}

/// 러너가 지켜보는 Run 을 취소하면 tick 이 종결을 흡수해(release_permit) 묶음을 끝낸다. 종료를
/// 확인하기 전에는 풀 요소를 쥐고 있고, 확인한 다음 maintain 에서 반환한다.
#[test]
fn a_watched_run_is_killed_with_its_children_before_its_pool_member_returns() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("grandchild.pid");
    let task = run_task(&mem, &pid_file);
    let mut exec = HostExecutor::new(ctx.clone());
    let DispatchOutcome::Started(handle) = exec.dispatch(&task) else {
        panic!("dispatch");
    };
    let grandchild = read_pid(&pid_file);
    let tasty_agent::runner::DispatchHandle::ShellProcess { pid } = handle else {
        panic!("{handle:?}");
    };
    assert!(matches!(exec.poll(&handle), PollOutcome::Active));
    let stored = ctx.with_store(|mem| crate::runner_host::stored_process(mem, 1, &task.id));
    assert_eq!(stored.map(|p| p.pid), Some(pid));
    assert!(stored.unwrap().started_at.is_some(), "시작 시각을 저장한다");

    cancel_stored(&mem, &task.id);
    exec.release_permit(&task.id);
    assert_eq!(
        gpu_holders(&pools),
        vec![task.id.clone()],
        "종료 확인 전에 반환했다"
    );
    let deadline = Instant::now() + WAIT;
    // holds_by 로 바꾸지 않는다. 요소 반환은 maintain 이 끝난 종료를 거둘 때만 일어나므로 기한 뒤 maintain
    // 없이 읽는 관측으로는 완료를 볼 수 없다. 기한 검사는 이미 읽기 뒤·maintain 앞에 있다.
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        exec.maintain();
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(
        gpu_holders(&pools).is_empty(),
        "종료를 확인했는데 반환하지 않았다"
    );
    assert!(gone(pid), "Run 이 남았다");
    assert!(eventually_gone(grandchild), "Run 이 만든 프로세스가 남았다");
    assert!(!handle_left(&mem, &task.id));
}

/// 결과 불명으로 끝난 Run 도 같다. 프로세스가 끝난 것을 확인하기 전에는 요소가 그 task 에 이어져 있고,
/// 확인한 뒤에 회수한다.
#[test]
fn a_run_that_ended_unknown_keeps_its_pool_member_until_its_exit_is_confirmed() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("grandchild.pid");
    let task = run_task(&mem, &pid_file);
    let mut exec = HostExecutor::new(ctx.clone());
    let DispatchOutcome::Started(handle) = exec.dispatch(&task) else {
        panic!("dispatch");
    };
    let grandchild = read_pid(&pid_file);
    let tasty_agent::runner::DispatchHandle::ShellProcess { pid } = handle else {
        panic!("{handle:?}");
    };
    assert_eq!(gpu_holders(&pools), vec![task.id.clone()]);

    {
        let mut guard = mem.lock().unwrap();
        let unknown = TaskState::Unknown {
            reason: Some("the result was lost".into()),
        };
        let mut store = TaskStore::new(&mut *guard, HOST_OWNER);
        store
            .set_state(1, &task.id, TaskState::Running, 1500)
            .unwrap();
        store.set_state(1, &task.id, unknown, 2000).unwrap();
    }
    exec.release_permit(&task.id);
    assert_eq!(
        gpu_holders(&pools),
        vec![task.id.clone()],
        "returned before the exit was confirmed"
    );

    let deadline = Instant::now() + WAIT;
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        exec.maintain();
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(gone(pid), "the run is still alive");
    assert!(eventually_gone(grandchild), "a child of the run is left");
    assert!(
        gpu_holders(&pools).is_empty(),
        "not returned after the exit was confirmed"
    );
}

/// 러너가 없을 때 취소하면 취소가 바로 묶음을 끝내고, 종료를 확인한 뒤 반환한다.
#[test]
fn cancelling_with_no_runner_kills_the_run_then_returns_its_pool_member() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let svc = TaskService::new(
        tasty_memory::writer::MemoryAccess::inline(mem.clone()),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(svc.runner_registry().clone());
    let pools = gpu_pool(svc.pools(), td.path());
    let pid_file = td.path().join_local("grandchild.pid");
    let task = run_task(&mem, &pid_file);
    let (pid, started_at, grandchild) = spawn_family(&pid_file);
    hold(&mem, &pools, &task.id, pid, started_at);

    svc.task_cancel(&scope, &task.id, 2000).unwrap();
    assert!(eventually_gone(pid), "취소한 Run 이 남았다");
    assert!(eventually_gone(grandchild), "Run 이 만든 프로세스가 남았다");
    let deadline = Instant::now() + WAIT;
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(
        gpu_holders(&pools).is_empty(),
        "취소한 Run 의 풀 요소가 남았다"
    );
    assert!(!handle_left(&mem, &task.id));
}

/// 재시작 뒤 러너를 켜기 전에(부팅 정리 전에) 취소한 Run 은 reload 가 끝내고 반환한다.
#[test]
fn a_run_cancelled_before_the_restart_cleanup_is_killed_by_it() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("grandchild.pid");
    let task = run_task(&mem, &pid_file);
    let (pid, started_at, grandchild) = spawn_family(&pid_file);
    hold(&mem, &pools, &task.id, pid, started_at);
    {
        let mut guard = mem.lock().unwrap();
        TaskStore::new(&mut *guard, HOST_OWNER)
            .cancel(1, &task.id, 2000)
            .unwrap();
    }

    super::purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert!(gone(pid), "취소한 Run 이 남았다");
    assert!(eventually_gone(grandchild), "Run 이 만든 프로세스가 남았다");
    assert!(
        gpu_holders(&pools).is_empty(),
        "취소한 Run 의 풀 요소가 남았다"
    );
    assert!(!handle_left(&mem, &task.id));
}

/// 저장한 PID 를 다른 프로세스가 쓰고 있으면(시작 시각이 다르다) 같은 Run 이 아니다. 끝내지 않고,
/// Run 은 이미 끝난 것으로 본다.
#[test]
fn a_reused_pid_is_neither_killed_nor_taken_for_the_run() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("unused.pid");
    let me = std::process::id();
    let reused = process_start::start_time(me).unwrap() + 1;

    // Running 이면 결과 불명으로 끝낸다(재시작 뒤 같은 프로세스가 아니다).
    let running = run_task(&mem, &pid_file);
    hold(&mem, &pools, &running.id, me, reused);
    assert!(super::purge_and_reload_on_restart(&ctx, 1).is_empty());
    let state = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER)
            .get(1, &running.id)
            .unwrap()
            .unwrap()
            .state
    });
    assert!(matches!(state, TaskState::Unknown { .. }), "{state:?}");
    assert!(gpu_holders(&pools).is_empty());

    // 취소한 task 의 handle 이 가리키는 다른 프로세스는 끝내지 않는다(이 시험 프로세스가 산다).
    let other = wants(run_of("tr-other", sh("true")), "gpu", "gpu");
    let other = stored(&mut *mem.lock().unwrap(), other).id;
    hold(&mem, &pools, &other, me, reused);
    {
        let mut guard = mem.lock().unwrap();
        TaskStore::new(&mut *guard, HOST_OWNER)
            .cancel(1, &other, 4000)
            .unwrap();
    }
    let ended = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER)
            .get(1, &other)
            .unwrap()
            .unwrap()
    });
    assert!(super::settle_ended_task(&ctx, 1, &ended));
    assert!(gpu_holders(&pools).is_empty());
}

/// 리더는 끝났지만 그룹 구성원이 출력을 쥐고 있어 Run 이 끝나지 않은 명령. 구성원의 PID 를 쓴다.
fn leader_exits_member_holds_output(pid_file: &Path) -> String {
    format!("sleep 60 & echo $! > {}; exit 0", pid_file.display())
}

/// 리더가 끝날 때까지 기다린다. watcher 가 회수하므로 PID 가 사라진다.
fn wait_leader_reaped(pid: u32) {
    let deadline = Instant::now() + WAIT;
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(10), |_| {
            process_start::start_time(pid).is_none()
        }),
        "leader did not end"
    );
}

/// 리더가 먼저 끝나고 구성원이 출력을 쥔 채 남은 Run 은 아직 Running 이다. 취소하면 리더 생존과
/// 관계없이 그룹을 끝내고, 그룹이 빈 뒤에 반환한다.
#[test]
fn cancelling_a_run_whose_leader_ended_kills_the_members_still_holding_its_output() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("member.pid");
    let task = run_command(&mem, leader_exits_member_holds_output(&pid_file));
    let mut exec = HostExecutor::new(ctx.clone());
    let DispatchOutcome::Started(handle) = exec.dispatch(&task) else {
        panic!("dispatch");
    };
    let tasty_agent::runner::DispatchHandle::ShellProcess { pid } = handle else {
        panic!("{handle:?}");
    };
    let member = read_pid(&pid_file);
    wait_leader_reaped(pid);
    assert!(
        matches!(exec.poll(&handle), PollOutcome::Active),
        "출력을 쥔 구성원이 남아 Run 은 끝나지 않았다"
    );

    cancel_stored(&mem, &task.id);
    exec.release_permit(&task.id);
    let deadline = Instant::now() + WAIT;
    // holds_by 로 바꾸지 않는다. 요소 반환은 maintain 이 끝난 종료를 거둘 때만 일어나므로 기한 뒤 maintain
    // 없이 읽는 관측으로는 완료를 볼 수 없다. 기한 검사는 이미 읽기 뒤·maintain 앞에 있다.
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        exec.maintain();
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(gpu_holders(&pools).is_empty(), "반환하지 않았다");
    assert!(gone(member), "반환했는데 출력을 쥔 구성원이 살아 있다");
}

/// 러너가 꺼진 동안의 취소도 같다. watcher 는 러너가 멈춰도 출력을 기다리므로 이 호스트의 Run 이다.
#[test]
fn cancelling_with_no_runner_kills_the_members_left_after_the_leader() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let svc = TaskService::new(
        tasty_memory::writer::MemoryAccess::inline(mem.clone()),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(svc.runner_registry().clone());
    let pools = gpu_pool(svc.pools(), td.path());
    // 러너의 문맥은 서비스와 같은 배정 표를 쓴다.
    let ctx = RunnerContext {
        pools: pools.clone(),
        ..ctx_on(mem.clone())
    };
    let pid_file = td.path().join_local("member.pid");
    let task = run_command(&mem, leader_exits_member_holds_output(&pid_file));
    {
        let mut exec = HostExecutor::new(ctx.clone());
        let DispatchOutcome::Started(handle) = exec.dispatch(&task) else {
            panic!("dispatch");
        };
        let tasty_agent::runner::DispatchHandle::ShellProcess { pid } = handle else {
            panic!("{handle:?}");
        };
        {
            let mut guard = mem.lock().unwrap();
            TaskStore::new(&mut *guard, HOST_OWNER)
                .set_state(1, &task.id, TaskState::Running, 1100)
                .unwrap();
        }
        wait_leader_reaped(pid);
        // 러너가 멈춘다(executor 가 사라진다). 풀 요소와 handle 은 남는다.
    }
    let member = read_pid(&pid_file);
    assert!(!gone(member));
    assert_eq!(gpu_holders(&pools), vec![task.id.clone()]);

    svc.task_cancel(&scope, &task.id, 2000).unwrap();
    let deadline = Instant::now() + WAIT;
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(gpu_holders(&pools).is_empty(), "반환하지 않았다");
    assert!(gone(member), "반환했는데 출력을 쥔 구성원이 살아 있다");
    assert!(!handle_left(&mem, &task.id));
}

/// 이 시험 프로세스의 자식으로 `pgid` 그룹에 들어가는 구성원. 시험이 회수하기 전까지 좀비로 그룹에 남는다.
fn spawn_member(pgid: u32) -> std::process::Child {
    std::process::Command::new("sleep")
        .arg("60")
        .process_group(pgid as i32)
        .spawn()
        .unwrap()
}

/// 재시작 뒤 넘겨받은 Run 도 취소하면 그룹 전체를 끝내고, 그룹이 빈 뒤에야 반환한다(리더만 보지 않는다).
#[test]
fn a_restored_run_returns_its_holdings_only_after_its_group_is_empty() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("grandchild.pid");
    let task = run_task(&mem, &pid_file);
    let (pid, started_at, _grandchild) = spawn_family(&pid_file);
    let mut member = spawn_member(pid);
    hold(&mem, &pools, &task.id, pid, started_at);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(super::purge_and_reload_on_restart(&ctx, 1).len(), 1);
    let task = super::load_task(&ctx, 1, &task.id).unwrap();
    // 요소는 재시작을 넘어 그 task 에 이어져 있다.
    exec.adopt_restored_run(1, &task);
    assert_eq!(gpu_holders(&pools), vec![task.id.clone()]);

    cancel_stored(&mem, &task.id);
    exec.release_permit(&task.id);
    assert!(eventually_gone(pid), "리더가 남았다");
    // 구성원은 SIGKILL 을 받았지만 회수 전(좀비)이라 그룹이 비지 않았다.
    for _ in 0..30 {
        exec.maintain();
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        gpu_holders(&pools),
        vec![task.id.clone()],
        "그룹이 비기 전에 반환했다"
    );
    member.wait().unwrap();
    let deadline = Instant::now() + WAIT;
    // holds_by 로 바꾸지 않는다. 요소 반환은 maintain 이 끝난 종료를 거둘 때만 일어나므로 기한 뒤 maintain
    // 없이 읽는 관측으로는 완료를 볼 수 없다. 기한 검사는 이미 읽기 뒤·maintain 앞에 있다.
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        exec.maintain();
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(
        gpu_holders(&pools).is_empty(),
        "그룹이 빈 뒤에도 반환하지 않았다"
    );
}

/// 러너가 꺼진 동안의 취소는 종료 확인을 기다리지 않고 응답한다. 확인 전까지 점유는 남고, 확인한 뒤
/// 백그라운드에서 반환한다.
#[test]
fn cancel_with_no_runner_answers_before_the_exit_is_confirmed() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let svc = TaskService::new(
        tasty_memory::writer::MemoryAccess::inline(mem.clone()),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(svc.runner_registry().clone());
    let pools = gpu_pool(svc.pools(), td.path());
    let pid_file = td.path().join_local("unused.pid");
    let task = run_task(&mem, &pid_file);
    // 시험이 회수하기 전까지 좀비로 남아 끝난 것이 확인되지 않는 Run.
    let mut leader = std::process::Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = leader.id();
    let started_at = process_start::start_time(pid).unwrap();
    hold(&mem, &pools, &task.id, pid, started_at);

    let t0 = Instant::now();
    svc.task_cancel(&scope, &task.id, 2000).unwrap();
    let took = t0.elapsed();
    assert!(
        took < super::settle::KILL_CONFIRM_WAIT,
        "취소 응답이 종료 확인을 기다렸다: {took:?}"
    );
    tasty_utils::time::sleep(Duration::from_millis(300));
    assert_eq!(
        gpu_holders(&pools),
        vec![task.id.clone()],
        "종료 확인 전에 반환했다"
    );
    leader.wait().unwrap();
    let deadline = Instant::now() + WAIT;
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(
        gpu_holders(&pools).is_empty(),
        "확인한 뒤에도 반환하지 않았다"
    );
    assert!(!handle_left(&mem, &task.id));
}

/// 그룹 안에 시험이 회수하지 않은 구성원(좀비)을 남기는 이전 회차. SIGKILL 뒤에도 그룹이 비지 않아
/// 종료 확인이 기다린다. 리더는 별도 스레드가 회수한다.
fn spawn_unconfirmable_group() -> (u32, u64, std::process::Child) {
    let mut leader = std::process::Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = leader.id();
    let started_at = process_start::start_time(pid).unwrap();
    let member = spawn_member(pid);
    std::thread::spawn(move || leader.wait());
    (pid, started_at, member)
}

/// Running 으로 바꾸고 회차 id 를 돌려준다.
fn running_attempt(mem: &Arc<Mutex<dyn MemoryStorage>>, id: &str) -> Option<String> {
    let mut guard = mem.lock().unwrap();
    let task = TaskStore::new(&mut *guard, HOST_OWNER)
        .set_state(1, &id.to_string(), TaskState::Running, 1100)
        .unwrap();
    task.attempt.map(|a| a.id)
}

fn handle_record(pid: u32, t: u64, attempt: Option<&str>) -> serde_json::Value {
    let mut v = serde_json::json!({
        "kind": "shell_process", "data": {"pid": pid}, "started_at": t});
    if let Some(a) = attempt {
        v[crate::runner_host::HANDLE_ATTEMPT_FIELD] = a.into();
    }
    v
}

fn put_handle(mem: &Arc<Mutex<dyn MemoryStorage>>, id: &str, record: &serde_json::Value) {
    mem.lock()
        .unwrap()
        .put(
            HOST_OWNER,
            &Scope::Global,
            &handle_key(id),
            &crate::runner_host::store_keys::with_workspace(&MemoryValue::Json(record.clone()), 1),
            &PutOpts::default(),
        )
        .unwrap();
}

/// 저장된 handle 의 프로세스 PID.
fn stored_pid(mem: &Arc<Mutex<dyn MemoryStorage>>, id: &str) -> Option<u32> {
    let guard = mem.lock().unwrap();
    crate::runner_host::stored_process(&*guard, 1, id).map(|p| p.pid)
}

fn state_of(mem: &Arc<Mutex<dyn MemoryStorage>>, id: &str) -> TaskState {
    let mut guard = mem.lock().unwrap();
    TaskStore::new(&mut *guard, HOST_OWNER)
        .get(1, &id.to_string())
        .unwrap()
        .unwrap()
        .state
}

/// 러너가 꺼진 동안 취소한 회차의 그룹이 비기 전에 retry 하고 러너를 켜도, 새 회차는 옛 handle 이
/// 정리될 때까지 시작하지 않는다(옛 그룹과 풀 요소를 함께 쓰지 않는다). 옛 그룹이 빈 뒤 시작한 새
/// 회차의 점유와 handle 은 옛 회차의 정리가 건드리지 않는다.
#[test]
fn a_retry_waits_until_the_cancelled_attempts_group_is_confirmed_empty() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let svc = TaskService::new(
        tasty_memory::writer::MemoryAccess::inline(mem.clone()),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(svc.runner_registry().clone());
    let pools = gpu_pool(svc.pools(), td.path());
    let pid_file = td.path().join_local("new-attempt.pid");
    let task = run_task(&mem, &pid_file);
    let (pid, started_at, mut member) = spawn_unconfirmable_group();
    let old = running_attempt(&mem, &task.id);
    task_takes(&pools, "gpu", 1, &task.id);
    put_handle(
        &mem,
        &task.id,
        &handle_record(pid, started_at, old.as_deref()),
    );

    svc.task_cancel(&scope, &task.id, 2000).unwrap();
    svc.task_retry(&scope, &task.id, 2100).unwrap();
    assert!(svc.runner_registry().start(svc.runner_context(&scope), 1));
    // 러너 시작 때 reload 정리가 2초(`KILL_CONFIRM_WAIT`) 기다린 뒤 tick 이 돈다. 그 뒤 몇 tick 을 본다.
    tasty_utils::time::sleep(super::settle::KILL_CONFIRM_WAIT + Duration::from_millis(1500));
    assert!(
        matches!(state_of(&mem, &task.id), TaskState::Ready),
        "옛 그룹이 비기 전에 새 회차가 시작했다: {:?}",
        state_of(&mem, &task.id)
    );
    assert!(!pid_file.exists());
    assert_eq!(gpu_holders(&pools), vec![task.id.clone()]);
    assert_eq!(stored_pid(&mem, &task.id), Some(pid));
    let (ready, _) = svc
        .task_get_with_revision(&scope, &task.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::task::task_phase(&ready, &svc.stored_handle_ids(1)),
        Some(crate::task::WAITING_PREVIOUS_ATTEMPT)
    );

    member.wait().unwrap();
    let new_child = read_pid(&pid_file);
    let deadline = Instant::now() + WAIT;
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(10), |_| matches!(
            state_of(&mem, &task.id),
            TaskState::Running
        )),
        "새 회차가 시작하지 않았다"
    );
    // 옛 회차의 백그라운드·tick 정리가 끝날 시간을 준다.
    tasty_utils::time::sleep(Duration::from_millis(1500));
    let new = stored_pid(&mem, &task.id).expect("새 회차의 handle 이 지워졌다");
    assert_ne!(new, pid);
    assert_eq!(
        gpu_holders(&pools),
        vec![task.id.clone()],
        "새 회차의 풀 요소를 놓았다"
    );
    assert!(!gone(new_child));

    svc.task_cancel(&scope, &task.id, 3000).unwrap();
    let deadline = Instant::now() + WAIT;
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(gpu_holders(&pools).is_empty());
    assert!(eventually_gone(new_child));
    assert!(svc.runner_registry().stop(1));
}

/// 정리는 확인한 handle(회차·프로세스)일 때만 지우고 반환한다. 그 사이 다른 회차의 handle 이
/// 들어왔으면 그 회차의 handle 과 점유를 건드리지 않는다.
#[test]
fn settling_an_attempt_leaves_another_attempts_handle_and_holdings_alone() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("unused.pid");
    let task = run_task(&mem, &pid_file);
    running_attempt(&mem, &task.id);
    task_takes(&pools, "gpu", 1, &task.id);
    let current = handle_record(7, 70, Some("t#2"));
    put_handle(&mem, &task.id, &current);
    {
        let mut guard = mem.lock().unwrap();
        TaskStore::new(&mut *guard, HOST_OWNER)
            .cancel(1, &task.id, 2000)
            .unwrap();
    }
    use super::settle::{Stored, finalize};
    // 회차가 다르거나(같은 PID 라도) 프로세스가 다르면(v1 처럼 회차가 없어도) 손대지 않는다.
    for earlier in [
        handle_record(7, 70, Some("t#1")),
        handle_record(6, 60, Some("t#2")),
        handle_record(6, 60, None),
    ] {
        finalize(&ctx, 1, &task.id, &Stored::of(&earlier));
        assert_eq!(stored_pid(&mem, &task.id), Some(7), "{earlier}");
        assert_eq!(gpu_holders(&pools), vec![task.id.clone()], "{earlier}");
    }
    finalize(&ctx, 1, &task.id, &Stored::of(&current));
    assert_eq!(stored_pid(&mem, &task.id), None);
    assert!(gpu_holders(&pools).is_empty());
}

/// reload 정리(2초)가 종료를 확인하지 못해 남긴 handle 은 러너가 켜져 있는 동안 tick 이 계속 다시
/// 본다. 그룹이 빈 뒤 정리해 점유를 반환한다(다음 재시작까지 묶이지 않는다).
#[test]
fn a_handle_the_reload_could_not_settle_is_settled_by_the_running_runner() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let svc = TaskService::new(
        tasty_memory::writer::MemoryAccess::inline(mem.clone()),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(svc.runner_registry().clone());
    let pools = gpu_pool(svc.pools(), td.path());
    let pid_file = td.path().join_local("unused.pid");
    let task = run_task(&mem, &pid_file);
    let (pid, started_at, mut member) = spawn_unconfirmable_group();
    let attempt = running_attempt(&mem, &task.id);
    task_takes(&pools, "gpu", 1, &task.id);
    put_handle(
        &mem,
        &task.id,
        &handle_record(pid, started_at, attempt.as_deref()),
    );
    // 러너가 꺼진 동안 저장소에서 바로 취소된 회차(백그라운드 정리가 없다).
    {
        let mut guard = mem.lock().unwrap();
        TaskStore::new(&mut *guard, HOST_OWNER)
            .cancel(1, &task.id, 2000)
            .unwrap();
    }
    assert!(svc.runner_registry().start(svc.runner_context(&scope), 1));
    tasty_utils::time::sleep(super::settle::KILL_CONFIRM_WAIT + Duration::from_millis(1000));
    assert_eq!(
        gpu_holders(&pools),
        vec![task.id.clone()],
        "그룹이 비기 전에 반환했다"
    );
    assert!(eventually_gone(pid));

    member.wait().unwrap();
    let deadline = Instant::now() + WAIT;
    while !gpu_holders(&pools).is_empty() && Instant::now() < deadline {
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(
        gpu_holders(&pools).is_empty(),
        "러너가 남은 handle 을 다시 보지 않았다"
    );
    assert_eq!(stored_pid(&mem, &task.id), None);
    assert!(svc.runner_registry().stop(1));
}

/// 러너가 꺼진 동안 취소해 이전 회차의 종료를 확인하는 중인 실행은 정리된 것이 아니고 지울 수 없다(지우면
/// handle 이 사라져 확인 뒤 풀 요소를 반환할 정리가 없어진다). 요소를 쥐지 않은 실행도 handle 만으로 같다. 그룹이
/// 빈 뒤 정리가 끝나면 지울 수 있다.
#[test]
fn a_run_still_confirming_its_exit_is_neither_settled_nor_deleted() {
    for (takes_gpu, refusal) in [
        (true, "still holds a pool element"),
        (false, "have not been confirmed ended"),
    ] {
        let td = tempfile::tempdir().unwrap();
        let mem = memory(td.path());
        let svc = TaskService::new(
            tasty_memory::writer::MemoryAccess::inline(mem.clone()),
            Arc::new(OnceLock::new()),
            Arc::new(crate::completion::fixture::Resolver::default()),
        );
        let scope = TaskScope::new(svc.runner_registry().clone());
        let desk = crate::task_runs::TaskRunDesk::new(svc.clone(), td.path().join_local("defs"));
        let pools = gpu_pool(svc.pools(), td.path());
        let mut run = run_of("tr-family", sh("true"));
        if takes_gpu {
            run = wants(run, "gpu", "gpu");
        }
        let task = stored(&mut *mem.lock().unwrap(), run);
        let (pid, started_at, mut member) = spawn_unconfirmable_group();
        let attempt = running_attempt(&mem, &task.id);
        if takes_gpu {
            task_takes(&pools, "gpu", 1, &task.id);
        }
        put_handle(
            &mem,
            &task.id,
            &handle_record(pid, started_at, attempt.as_deref()),
        );
        svc.task_cancel(&scope, &task.id, 2000).unwrap();

        let refused = desk.delete(&task.id).unwrap_err().to_string();
        assert!(refused.contains(refusal), "{refused}");
        assert_eq!(desk.settled(&task.id), Ok(false));
        assert_eq!(desk.processes_ended(&task.id), Ok(false));
        assert_eq!(stored_pid(&mem, &task.id), Some(pid));
        assert_eq!(gpu_holders(&pools).len(), usize::from(takes_gpu));

        member.wait().unwrap();
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + WAIT,
                Duration::from_millis(10),
                |_| desk.settled(&task.id) == Ok(true),
            ),
            "그룹이 빈 뒤 정리하지 않았다: {takes_gpu}"
        );
        assert!(crate::pool::fixture::holders_after_cleanup(&pools, "gpu", 1, &task.id).is_empty());
        assert_eq!(desk.processes_ended(&task.id), Ok(true));
        desk.delete(&task.id).unwrap();
        assert!(desk.status(&task.id).is_err());
    }
}

/// 이전 회차의 handle 이 남은 Ready task 의 단계는 `waiting_previous_attempt` 다. Running 이거나
/// handle 이 없으면 원래 단계(`Task::phase`)를 따른다.
#[test]
fn a_ready_task_with_a_leftover_handle_is_waiting_for_its_previous_attempt() {
    use crate::task::{WAITING_PREVIOUS_ATTEMPT, task_phase};
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let mut task = run_task(&mem, &td.path().join_local("unused.pid"));
    let handles: std::collections::HashSet<String> = [task.id.clone()].into();
    task.state = TaskState::Ready;
    assert_eq!(task_phase(&task, &handles), Some(WAITING_PREVIOUS_ATTEMPT));
    assert_eq!(task_phase(&task, &Default::default()), None);
    task.state = TaskState::Running;
    assert_eq!(task_phase(&task, &handles), task.phase());
}

/// 러너가 취소를 보기 전에 재시도가 저장돼도 취소한 프로세스를 끝낸다. 재시도한 회차는 그 종료를 확인하고
/// 점유를 돌려준 뒤에 시작한다.
#[test]
fn a_run_retried_before_its_cancel_was_seen_is_killed_before_the_new_attempt_starts() {
    let td = tempfile::tempdir().unwrap();
    let mem = memory(td.path());
    let ctx = ctx_on(mem.clone());
    let pools = gpu_pool(&ctx.pools, td.path());
    let pid_file = td.path().join_local("grandchild.pid");
    let task = run_task(&mem, &pid_file);
    let mut runner = tasty_agent::runner::RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let in_store = |work: &mut dyn FnMut(&mut TaskStore<'_>)| {
        let mut guard = mem.lock().unwrap();
        work(&mut TaskStore::new(&mut *guard, HOST_OWNER));
    };
    let current = || {
        let mut found = None;
        in_store(&mut |store| found = store.get(1, &task.id).unwrap());
        found.expect("task")
    };
    let tick = |runner: &mut tasty_agent::runner::RunnerLoop<HostExecutor>| {
        runner.tick(
            1,
            1400,
            &[current()],
            |_, id, state, now| {
                in_store(&mut |store| drop(store.set_state(1, id, state.clone(), now).unwrap()));
                Ok(())
            },
            |_, id, _, _| panic!("{id} has nothing to report"),
        );
    };

    tick(&mut runner);
    assert_eq!(current().state, TaskState::Running);
    let old = read_pid(&pid_file);
    let stored = || ctx.with_store(|mem| crate::runner_host::stored_process(mem, 1, &task.id));
    let first = stored().expect("the first attempt's process").pid;
    std::fs::remove_file(&pid_file).unwrap();
    in_store(&mut |store| {
        store.cancel(1, &task.id, 1200).unwrap();
        store.retry(1, &task.id, 1300).unwrap();
    });
    assert_eq!(current().state, TaskState::Ready);

    let restarted = tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| {
            tick(&mut runner);
            current().state == TaskState::Running
        },
    );
    // 새 회차가 돌기 시작했을 때 옛 프로세스는 이미 없어야 한다.
    let old_gone = gone(first);
    let second = stored().map(|p| p.pid);
    let descendant_gone = eventually_gone(old);
    if restarted {
        let new = read_pid(&pid_file);
        assert_eq!(gpu_holders(&pools), vec![task.id.clone()]);
        runner.executor.release_permit(&task.id);
        assert!(eventually_gone(new));
    } else {
        runner.executor.release_permit(&task.id);
        assert!(eventually_gone(old));
    }
    assert!(restarted, "재시도한 회차가 시작되지 않았다");
    assert!(old_gone, "취소한 Run 이 새 회차와 함께 돌았다");
    assert!(descendant_gone, "취소한 Run 이 만든 프로세스가 남았다");
    assert_ne!(second, Some(first));
}

#[path = "preprocess_stop_tests.rs"]
mod preprocess;

#[path = "unread_leader_tests.rs"]
mod unread_leader_tests;

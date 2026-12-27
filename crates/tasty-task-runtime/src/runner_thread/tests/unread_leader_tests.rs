//! 리더의 시작 시각을 읽지 못한 정리. 끝났는지도 같은 프로세스인지도 모르므로, 다시 읽힐 때까지 풀 요소와
//! handle 을 남기고 읽히면 그때 끝낸다.

use crate::runner_host::{RunProc, lookup_faults};

use super::*;

/// 요소 하나짜리 풀 `gpu` 를 `dir` 에 정의한 문맥.
fn pooled_ctx(mem: Arc<Mutex<dyn MemoryStorage>>, dir: &Path) -> RunnerContext {
    let ctx = ctx_on(mem);
    define_slots(&ctx.pools, dir, "gpu", 1);
    ctx
}

/// 러너가 시작한 Run. executor 가 지켜본다.
struct Watched {
    dir: tempfile::TempDir,
    mem: Arc<Mutex<dyn MemoryStorage>>,
    ctx: RunnerContext,
    exec: HostExecutor,
    task: Task,
    handle: tasty_agent::runner::DispatchHandle,
    pid: u32,
}

impl Watched {
    fn started(command: impl FnOnce(&Path) -> String) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mem = memory(dir.path());
        let ctx = pooled_ctx(mem.clone(), dir.path());
        let pid_file = dir.path().join_local("member.pid");
        let task = run_command(&mem, command(&pid_file));
        let mut exec = HostExecutor::new(ctx.clone());
        let DispatchOutcome::Started(handle) = exec.dispatch(&task) else {
            panic!("dispatch");
        };
        let tasty_agent::runner::DispatchHandle::ShellProcess { pid } = handle else {
            panic!("{handle:?}");
        };
        running_attempt(&mem, &task.id);
        Self {
            dir,
            mem,
            ctx,
            exec,
            task,
            handle,
            pid,
        }
    }

    /// watcher 가 끝을 확인한 결과를 러너가 받을 때까지 기다린다.
    fn finished(&mut self) {
        let (exec, handle) = (&mut self.exec, &self.handle);
        assert!(tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(10),
            |_| !matches!(exec.poll(handle), PollOutcome::Active),
        ));
    }

    /// 저장소에서 task 를 취소하고 러너가 그 회차를 놓는다. 요소는 끝난 task 의 것만 풀로 돌아간다.
    fn cancel(&mut self) {
        cancel_stored(&self.mem, &self.task.id);
        self.exec.release_permit(&self.task.id);
    }

    fn member(&self) -> u32 {
        read_pid(&self.dir.path().join_local("member.pid"))
    }

    fn holds(&self) -> bool {
        holds(&self.ctx, &self.mem, &self.task.id)
    }

    /// 요소도 handle 도 남지 않았는가.
    fn returned(&self) -> bool {
        gpu_holders(&self.ctx.pools).is_empty() && !handle_left(&self.mem, &self.task.id)
    }

    /// tick 의 정리를 돌려 요소와 handle 이 풀리는지 본다.
    fn eventually_returned(&mut self) -> bool {
        let (ctx, mem, id, exec) = (&self.ctx, &self.mem, &self.task.id, &mut self.exec);
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(10),
            |_| {
                exec.maintain();
                gpu_holders(&ctx.pools).is_empty() && !handle_left(mem, id)
            },
        )
    }
}

/// 그 task 가 요소를 쥐고 있고 handle 도 남았는가.
fn holds(ctx: &RunnerContext, mem: &Arc<Mutex<dyn MemoryStorage>>, id: &str) -> bool {
    gpu_holders(&ctx.pools) == vec![id.to_string()] && handle_left(mem, id)
}

/// 취소하는 tick 에 읽지 못하면 아무것도 놓지 않고, 다시 읽히는 tick 에 묶음을 끝낸 뒤 놓는다. 리더가 먼저
/// 끝나고 구성원이 출력을 쥔 Run 도 같다.
#[test]
fn a_cancelled_run_keeps_its_holdings_until_its_leader_can_be_read() {
    for leader_ended in [false, true] {
        let mut run = Watched::started(|pid_file| {
            if leader_ended {
                leader_exits_member_holds_output(pid_file)
            } else {
                family_script(pid_file)
            }
        });
        let member = run.member();
        if leader_ended {
            wait_leader_reaped(run.pid);
        }
        lookup_faults::fail(run.pid, u32::MAX);
        run.cancel();
        for _ in 0..3 {
            assert!(
                run.holds(),
                "끝낼지 판정하지 못했는데 놓았다: {leader_ended}"
            );
            run.exec.maintain();
        }
        assert!(!gone(member), "{leader_ended}");

        lookup_faults::fail(run.pid, 0);
        assert!(run.eventually_returned(), "{leader_ended}");
        assert!(gone(run.pid) && eventually_gone(member), "{leader_ended}");
    }
}

/// 첫 조회만 실패해도 같다. 뒤의 조회와 섞어 끝낼 것이 없다고 판정하지 않는다.
#[test]
fn one_failed_lookup_does_not_release_a_cancelled_run() {
    let mut run = Watched::started(family_script);
    let member = run.member();
    lookup_faults::fail(run.pid, 1);
    run.cancel();
    assert!(run.holds(), "끝내지 않은 Run 의 요소를 놓았다");
    assert!(run.eventually_returned());
    assert!(gone(run.pid) && eventually_gone(member));
}

/// 출력을 닫고 남은 구성원은 Run 이 아니다. watcher 가 끝을 확인한 Run 은 리더의 PID 를 읽지 못해도 구성원을
/// 남긴 채 그 tick 에 놓는다.
#[test]
fn a_finished_run_releases_without_ending_the_daemon_it_left() {
    for unread in [0, u32::MAX] {
        let mut run = Watched::started(|pid_file| {
            format!(
                "sleep 60 >/dev/null 2>&1 & echo $! > {}; exit 0",
                pid_file.display()
            )
        });
        run.finished();
        let daemon = run.member();
        lookup_faults::fail(run.pid, unread);
        // 러너는 끝난 Run 의 결과를 기록한 뒤에 그 회차를 놓는다.
        {
            let mut guard = run.mem.lock().unwrap();
            TaskStore::new(&mut *guard, HOST_OWNER)
                .set_state(1, &run.task.id, TaskState::Succeeded, 2000)
                .unwrap();
        }
        run.exec.release_permit(&run.task.id);
        lookup_faults::fail(run.pid, 0);
        assert!(gpu_holders(&run.ctx.pools).is_empty(), "{unread}");
        assert!(!handle_left(&run.mem, &run.task.id), "{unread}");
        assert!(!gone(daemon), "정상 종료한 Run 의 데몬을 끝냈다: {unread}");
        RunProc {
            pid: daemon,
            started_at: process_start::start_time(daemon),
        }
        .terminate();
        assert!(eventually_gone(daemon));
    }
}

/// 판정하지 못해 기다리는 동안 Run 이 스스로 끝나면, 여전히 읽지 못해도 watcher 의 확인으로 놓는다.
#[test]
fn a_run_that_ends_while_it_cannot_be_judged_is_released_by_its_watcher() {
    let mut run = Watched::started(|pid_file| {
        format!(
            "sleep 60 >/dev/null 2>&1 & echo $! > {0}; until [ -e {0}.go ]; do sleep 0.01; done",
            pid_file.display()
        )
    });
    let daemon = run.member();
    lookup_faults::fail(run.pid, u32::MAX);
    run.cancel();
    run.exec.maintain();
    let held = run.holds();
    std::fs::write(run.dir.path().join_local("member.pid.go"), "").unwrap();
    let returned = run.eventually_returned();
    lookup_faults::fail(run.pid, 0);
    let daemon_left = !gone(daemon);
    RunProc {
        pid: daemon,
        started_at: process_start::start_time(daemon),
    }
    .terminate();
    assert!(eventually_gone(daemon));
    assert!(held, "끝나기 전에 놓았다");
    assert!(returned, "끝을 확인했는데 놓지 않았다");
    assert!(daemon_left, "스스로 끝난 Run 의 데몬을 끝냈다");
}

/// 저장한 PID 를 다른 프로세스가 쓰면 끝낼 것이 없다. 읽지 못했으면 다시 읽힌 tick 에 그 프로세스를 두고 놓는다.
#[test]
fn a_run_whose_pid_was_reused_releases_without_ending_the_other_process() {
    for unread in [0, 1] {
        let mut other = std::process::Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let mut run = Watched::started(|_| "true".into());
        // 앞 프로세스의 끝을 확인한 것은 뒤에 넘겨받은 프로세스의 끝이 아니다.
        run.finished();
        let reused = process_start::start_time(other.id()).unwrap() + 1;
        let proc = RunProc {
            pid: other.id(),
            started_at: Some(reused),
        };
        run.exec.adopt_process(&run.task.id, proc);
        lookup_faults::fail(other.id(), unread);
        run.cancel();
        assert_eq!(run.holds(), unread > 0, "{unread}");
        run.exec.maintain();
        assert!(!run.holds(), "{unread}");
        assert!(
            other.try_wait().unwrap().is_none(),
            "다른 프로세스를 끝냈다"
        );
        other.kill().unwrap();
        other.wait().unwrap();
    }
}

/// 러너가 지켜보지 않는 동안 취소한 Run. 풀 요소와 handle 이 남아 있다. task, 리더의 PID 와 시작 시각, 구성원의
/// PID 를 돌려준다.
fn cancelled_family(
    mem: &Arc<Mutex<dyn MemoryStorage>>,
    ctx: &RunnerContext,
    dir: &Path,
) -> (Task, u32, u64, u32) {
    let pid_file = dir.join_local("member.pid");
    let task = run_task(mem, &pid_file);
    let (pid, started_at, member) = spawn_family(&pid_file);
    hold(mem, &ctx.pools, &task.id, pid, started_at);
    cancel_stored(mem, &task.id);
    (task, pid, started_at, member)
}

/// 러너 밖의 취소 정리는 기다리는 동안 다시 판정해 끝낸다.
#[test]
fn the_cancel_cleanup_ends_the_process_once_its_leader_can_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(dir.path());
    let ctx = pooled_ctx(mem.clone(), dir.path());
    let (task, leader, started_at, member) = cancelled_family(&mem, &ctx, dir.path());
    let captured = {
        let guard = mem.lock().unwrap();
        let (task, revision) = TaskStore::read_record(&*guard, 1, &task.id)
            .unwrap()
            .unwrap();
        let entry = guard.get(&Scope::Global, &handle_key(&task.id));
        super::super::settle::CapturedSettlement::new(task, revision, entry.unwrap().unwrap())
    };
    lookup_faults::fail(leader, u32::MAX);
    let settler = ctx.clone();
    let settling =
        std::thread::spawn(move || super::super::settle::settle_captured(&settler, 1, &captured));
    let judged = || u32::MAX - lookup_faults::left(leader);
    assert!(tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(5),
        |_| judged() >= 5,
    ));
    assert!(!settling.is_finished() && holds(&ctx, &mem, &task.id) && !gone(leader));

    lookup_faults::fail(leader, 0);
    let ended = eventually_gone(leader);
    if !ended {
        RunProc {
            pid: leader,
            started_at: Some(started_at),
        }
        .terminate();
    }
    assert!(settling.join().unwrap());
    assert!(ended, "다시 읽힌 뒤에도 신호를 보내지 않았다");
    assert!(eventually_gone(member));
    assert!(gpu_holders(&ctx.pools).is_empty() && !handle_left(&mem, &task.id));
}

/// 러너 종료의 정리는 handle 을 읽는 동안 기한이 지났으면 한 번 확인만 하고 기다리지 않는다.
#[test]
fn the_cleanup_of_a_stopping_runner_does_not_wait_past_the_deadline_it_read_through() {
    use tasty_memory::testing::faults::{Faults, FaultyStore};
    let faults = Arc::new(Faults::default().reading(crate::runner_host::HANDLE_KEY_PREFIX));
    let dir = tempfile::tempdir().unwrap();
    let mem: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    let ctx = pooled_ctx(mem.clone(), dir.path());
    let (task, pid, started_at, member) = cancelled_family(&mem, &ctx, dir.path());
    // 끝난 것을 확인할 수 없는 동안 기한까지 되풀이해 확인한다. 그 횟수로 기다렸는지를 본다.
    lookup_faults::fail(pid, u32::MAX);
    let deadline = Instant::now() + Duration::from_secs(1);
    *faults.on_read.lock().unwrap() = Some(Box::new(move || {
        tasty_utils::time::sleep(deadline.saturating_duration_since(Instant::now()));
    }));
    super::super::settle::settle_at_runner_end(&ctx, 1, deadline);
    *faults.on_read.lock().unwrap() = None;
    let judged = u32::MAX - lookup_faults::left(pid);
    lookup_faults::fail(pid, 0);
    assert!(holds(&ctx, &mem, &task.id));
    RunProc {
        pid,
        started_at: Some(started_at),
    }
    .terminate();
    assert!(eventually_gone(pid) && eventually_gone(member));
    assert!(judged > 0, "정리를 시작하지 않았다");
    assert!(judged < 10, "기한이 지난 뒤에 기다렸다: 조회 {judged}번");
}

/// 저장한 PID 를 조회할 권한이 없는 다른 프로세스가 쓰면 그 프로세스가 끝날 때까지 매번 거절된다. 신호를 보내지
/// 않고 놓는다.
#[test]
fn a_pid_taken_by_a_process_that_refuses_the_lookup_does_not_keep_the_holdings() {
    let mut other = std::process::Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let reused = process_start::start_time(other.id()).unwrap() + 1;
    lookup_faults::deny(other.id(), u32::MAX);

    // 러너가 취소하는 tick.
    let mut run = Watched::started(|_| "true".into());
    run.finished();
    let proc = RunProc {
        pid: other.id(),
        started_at: Some(reused),
    };
    run.exec.adopt_process(&run.task.id, proc);
    run.cancel();
    let released = run.returned();

    // 저장된 handle 로 하는 정리.
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(dir.path());
    let ctx = pooled_ctx(mem.clone(), dir.path());
    let task = run_task(&mem, &dir.path().join_local("unused.pid"));
    hold(&mem, &ctx.pools, &task.id, other.id(), reused);
    let ended = {
        let mut guard = mem.lock().unwrap();
        let mut store = TaskStore::new(&mut *guard, HOST_OWNER);
        store.cancel(1, &task.id, 2000).unwrap();
        store.get(1, &task.id).unwrap().unwrap()
    };
    let settled = super::super::settle_ended_task(&ctx, 1, &ended);
    let refused = u32::MAX - lookup_faults::left(other.id());
    lookup_faults::deny(other.id(), 0);
    let alive = other.try_wait().unwrap().is_none();
    other.kill().unwrap();
    other.wait().unwrap();

    assert!(refused > 0);
    assert!(released, "취소하는 tick 에 놓지 않았다");
    assert!(settled && gpu_holders(&ctx.pools).is_empty() && !handle_left(&mem, &task.id));
    assert!(alive, "다른 프로세스를 끝냈다");
}

/// 기다리는 중에 기한이 지나면 새 신호를 보내지 않고 끝났는지만 한 번 더 본다. 시각은 시험이 정한다.
#[test]
fn a_wait_that_passes_its_deadline_sends_no_new_signal() {
    let dir = tempfile::tempdir().unwrap();
    let (pid, started_at, member) = spawn_family(&dir.path().join_local("member.pid"));
    let proc = RunProc {
        pid,
        started_at: Some(started_at),
    };
    // 계속 읽지 못하면 판정과 확인이 한 번씩 조회한다. 조회 수로 기한 뒤에 다시 판정했는지 본다.
    lookup_faults::fail(pid, u32::MAX);
    let start = Instant::now();
    let left = Duration::from_millis(1);
    let (clock, slept) = (
        std::cell::Cell::new(start),
        std::cell::RefCell::new(Vec::new()),
    );
    let ended = super::super::settle::end_by_on(
        proc,
        start + left,
        || clock.get(),
        |asked| {
            slept.borrow_mut().push(asked);
            clock.set(clock.get() + asked);
        },
    );
    let lookups = u32::MAX - lookup_faults::left(pid);
    lookup_faults::fail(pid, 0);
    proc.terminate();
    assert!(eventually_gone(pid) && eventually_gone(member));
    assert!(!ended);
    assert_eq!(*slept.borrow(), [left], "기한을 넘겨 잤다");
    assert_eq!(lookups, 3, "첫 판정, 첫 확인, 깬 뒤의 확인뿐이어야 한다");
}

/// 러너를 다시 켤 때 살아 있는 Run 의 시작 시각을 읽지 못하면 끝난 것으로 보지 않는다. 이어받아 다음 조회마다
/// 다시 판정하고, 읽힌 뒤 끝난 것이 확인되면 그때 끝낸다.
#[test]
fn a_restored_run_that_cannot_be_read_is_judged_again_instead_of_ending() {
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(dir.path());
    let ctx = pooled_ctx(mem.clone(), dir.path());
    let pid_file = dir.path().join_local("member.pid");
    let task = run_task(&mem, &pid_file);
    let (pid, started_at, member) = spawn_family(&pid_file);
    hold(&mem, &ctx.pools, &task.id, pid, started_at);
    let running = || matches!(state_of(&mem, &task.id), TaskState::Running);

    lookup_faults::fail(pid, u32::MAX);
    let restored = super::super::purge_and_reload_on_restart(&ctx, 1);
    let kept_by_reload = running() && holds(&ctx, &mem, &task.id);

    let registry = super::super::RunnerRegistry::new();
    assert!(registry.start(ctx.clone(), 1));
    let before = lookup_faults::left(pid);
    let polled = tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(5),
        |_| before - lookup_faults::left(pid) >= 4,
    );
    let kept_by_polls = running() && holds(&ctx, &mem, &task.id);

    lookup_faults::fail(pid, 0);
    RunProc {
        pid,
        started_at: Some(started_at),
    }
    .terminate();
    assert!(eventually_gone(pid) && eventually_gone(member));
    let returned = tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| !running() && gpu_holders(&ctx.pools).is_empty() && !handle_left(&mem, &task.id),
    );
    drop(registry);

    assert!(kept_by_reload, "읽지 못한 Run 을 끝난 것으로 봤다");
    assert_eq!(restored.len(), 1);
    assert!(polled, "이어받은 Run 을 다시 판정하지 않았다");
    assert!(kept_by_polls, "읽지 못한 조회로 Run 을 끝냈다");
    assert!(returned);
    let state = state_of(&mem, &task.id);
    assert!(
        matches!(&state, TaskState::Unknown { reason: Some(why) }
            if why.starts_with(crate::runner_host::RUN_RESULT_LOST)),
        "{state:?}"
    );
}

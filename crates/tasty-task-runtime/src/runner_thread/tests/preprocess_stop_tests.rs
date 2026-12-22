//! 전처리가 도는 동안의 취소·재시도·러너 종료·재시작. 어느 길로 끝나도 전처리 프로세스가 끝난 것을
//! 확인한 뒤에 점유를 놓고 다음 회차를 시작한다.

use tasty_agent::runner::RunnerLoop;
use tasty_agent::task::contract::TaskContract;

use super::*;

/// 끝나지 않는 전처리를 가진 task. 전처리는 자기 PID 를 `pid_file` 에 적는다.
struct Waiting {
    _dir: tempfile::TempDir,
    mem: Arc<Mutex<dyn MemoryStorage>>,
    ctx: RunnerContext,
    pid_file: std::path::PathBuf,
    task: Task,
}

impl Waiting {
    fn new() -> Self {
        Self::preparing("exec sleep 60", 60_000)
    }

    /// 전처리가 PID 를 적은 뒤 `script` 를 자기 폴더에서 돌린다.
    fn preparing(script: &str, timeout_ms: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mem = memory(dir.path());
        Self::stored_in(dir, mem, script, timeout_ms)
    }

    fn stored_in(
        dir: tempfile::TempDir,
        mem: Arc<Mutex<dyn MemoryStorage>>,
        script: &str,
        timeout_ms: u64,
    ) -> Self {
        let metadata = serde_json::json!({});
        Self::with(dir, mem, script, timeout_ms, metadata, "true", true)
    }

    /// `main` 은 본 작업이 자기 폴더에서 돌릴 셸 명령이다. 요소 1개짜리 풀 `gpu` 를 그 폴더에 정의한다.
    /// `takes_gpu` 면 task 는 그 요소 하나를 입력 `slot` 으로 받는다.
    fn with(
        dir: tempfile::TempDir,
        mem: Arc<Mutex<dyn MemoryStorage>>,
        script: &str,
        timeout_ms: u64,
        metadata: serde_json::Value,
        main: &str,
        takes_gpu: bool,
    ) -> Self {
        let ctx = ctx_on(mem.clone());
        define_slots(&ctx.pools, dir.path(), "gpu", 1);
        let pid_file = dir.path().join_local("preprocess.pid");
        let script = format!("echo $$ > preprocess.pid; {script}");
        let contract: TaskContract = serde_json::from_value(serde_json::json!({
            "contract_version": 2,
            "preprocess": {"command": ["sh", "-c", script], "timeout_ms": timeout_ms,
                           "cwd": dir.path()}}))
        .unwrap();
        let mut contract = Some(contract);
        if takes_gpu {
            wants(&mut contract, "slot", "gpu");
        }
        let contract = contract.expect("a contract");
        let task = {
            let mut guard = mem.lock().unwrap();
            TaskStore::new(&mut *guard, HOST_OWNER, &ctx.agent_seq)
                .create_typed(
                    TaskCreateOpts {
                        created_by_surface: None,
                        workspace_id: 1,
                        name: "prepared".into(),
                        command: TaskCommand::Run {
                            command: vec!["sh".into(), "-c".into(), main.into()],
                            workspace_id: 1,
                            cwd: Some(dir.path().to_path_buf()),
                        },
                        depends_on: vec![],
                        on_failure: OnFailure::Abort,
                        metadata,
                        now_ms: 1000,
                    },
                    contract,
                )
                .unwrap()
        };
        Self {
            _dir: dir,
            mem,
            ctx,
            pid_file,
            task,
        }
    }

    fn store<T>(&self, work: impl FnOnce(&mut TaskStore<'_>) -> T) -> T {
        let mut guard = self.mem.lock().unwrap();
        work(&mut TaskStore::new(
            &mut *guard,
            HOST_OWNER,
            &self.ctx.agent_seq,
        ))
    }

    fn current(&self) -> Task {
        self.store(|store| store.get(1, &self.task.id).unwrap().expect("task"))
    }

    fn runner(&self) -> RunnerLoop<HostExecutor> {
        RunnerLoop::new(HostExecutor::new(self.ctx.clone()))
    }

    fn tick(&self, runner: &mut RunnerLoop<HostExecutor>) {
        self.tick_seeing(runner, &self.current());
    }

    /// 앞에서 읽어 둔 `task` 로 도는 tick.
    fn tick_seeing(&self, runner: &mut RunnerLoop<HostExecutor>, task: &Task) {
        runner.tick(
            1,
            1400,
            std::slice::from_ref(task),
            |_, id, state, now| {
                self.store(|store| drop(store.set_state(1, id, state.clone(), now).unwrap()));
                Ok(())
            },
            |_, id, completion, now| {
                self.store(|store| store.complete(1, id, completion, now).map(drop))
            },
        );
    }

    /// 전처리가 도는 러너와 그 전처리의 PID.
    fn started(&self) -> (RunnerLoop<HostExecutor>, u32) {
        let mut runner = self.runner();
        self.tick(&mut runner);
        assert_eq!(self.current().state, TaskState::Running);
        (runner, read_pid(&self.pid_file))
    }

    fn cancel(&self) {
        self.store(|store| drop(store.cancel(1, &self.task.id, 1200).unwrap()));
    }

    /// 전처리의 리더가 회수되고 결과가 나올 때까지 기다린다.
    fn reported(&self, runner: &RunnerLoop<HostExecutor>) {
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + WAIT,
                Duration::from_millis(5),
                |_| runner.executor.preparations_reported(),
            ),
            "전처리가 끝나지 않았다"
        );
    }

    /// 러너 밖의 취소 정리가 지금 잡아 두는 task 와 handle.
    fn captured(&self) -> super::super::settle::CapturedSettlement {
        let guard = self.mem.lock().unwrap();
        let (task, revision) = TaskStore::read_record(&*guard, 1, &self.task.id)
            .unwrap()
            .unwrap();
        let entry = guard.get(&Scope::Workspace(1), &handle_key(&self.task.id));
        super::super::settle::CapturedSettlement::new(task, revision, entry.unwrap().unwrap())
    }

    /// 러너 밖의 취소 정리를 시작하고, 그 정리가 시작 표시 때문에 반환을 미룬 것을 확인한다.
    fn settling_is_put_off(
        &self,
        captured: super::super::settle::CapturedSettlement,
    ) -> std::thread::JoinHandle<bool> {
        let checks = || {
            let checks = &self.ctx.task_waker_hub.start_checks;
            checks.load(std::sync::atomic::Ordering::SeqCst)
        };
        let (ctx, before) = (self.ctx.clone(), checks());
        let settling =
            std::thread::spawn(move || super::super::settle::settle_captured(&ctx, 1, &captured));
        // 두 번째 확인은 첫 시도가 반환하지 않고 돌아온 뒤에만 나온다.
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + WAIT,
                Duration::from_millis(5),
                |_| settling.is_finished() || checks() >= before + 2,
            ),
            "정리가 시작 표시를 확인하지 않았다"
        );
        assert!(
            !settling.is_finished() && self.holds_pool_member(),
            "본 작업이 도는데 점유를 놓았다"
        );
        settling
    }

    fn go(&self) {
        std::fs::write(self._dir.path().join_local("go"), "").unwrap();
    }

    fn holds_pool_member(&self) -> bool {
        gpu_holders(&self.ctx.pools) == vec![self.task.id.clone()]
            && handle_left(&self.mem, &self.task.id)
    }

    /// tick 을 돌려 점유와 handle 이 풀리는지 본다.
    fn eventually_returned(&self, runner: &mut RunnerLoop<HostExecutor>) -> bool {
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(10),
            |_| {
                self.tick(runner);
                gpu_holders(&self.ctx.pools).is_empty() && !handle_left(&self.mem, &self.task.id)
            },
        )
    }

    fn stored_handle(&self) -> serde_json::Value {
        let guard = self.mem.lock().unwrap();
        let entry = guard.get(&Scope::Workspace(1), &handle_key(&self.task.id));
        match entry.unwrap().expect("the handle").value {
            MemoryValue::Json(value) => value,
            other => panic!("{other:?}"),
        }
    }

    fn put(&self, handle: &serde_json::Value) {
        put_handle(&self.mem, &self.task.id, handle);
    }

    /// 호스트가 다시 시작한 상태다. task 의 배정은 풀 관리자가 파일에서 되살리므로 앞 호스트가 받은 요소가
    /// 그 task 에 이어진 채 남는다.
    fn host_restarted(&self) {
        assert!(self.holds_pool_member());
    }

    /// 앞 호스트가 남긴 전처리를 복원한 러너.
    fn restored(&self) -> RunnerLoop<HostExecutor> {
        super::super::restored_runner(&self.ctx, 1, Arc::new(AtomicBool::new(false))).0
    }

    /// 점유가 풀렸는가. 풀렸으면 그때 전처리 프로세스는 이미 없어야 한다.
    fn returned_after(&self, pid: u32) -> bool {
        let returned = gpu_holders(&self.ctx.pools).is_empty();
        assert!(!returned || gone(pid), "전처리가 남았는데 점유를 놓았다");
        returned
    }
}

#[test]
fn a_task_retried_while_preparing_starts_again_only_after_its_preparation_ended() {
    let f = Waiting::new();
    let (mut runner, first) = f.started();
    std::fs::remove_file(&f.pid_file).unwrap();
    f.cancel();
    f.store(|store| drop(store.retry(1, &f.task.id, false, 1300).unwrap()));
    assert_eq!(f.current().state, TaskState::Ready);

    f.tick(&mut runner);
    assert_eq!(
        f.current().state,
        TaskState::Ready,
        "끝난 것을 확인하기 전에 새 회차를 시작했다"
    );
    let restarted = tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| {
            f.tick(&mut runner);
            f.current().state == TaskState::Running
        },
    );
    assert!(restarted, "재시도한 회차가 시작되지 않았다");
    assert!(gone(first), "두 전처리가 함께 돌았다");
    assert_eq!(gpu_holders(&f.ctx.pools), vec![f.task.id.clone()]);
    let second = read_pid(&f.pid_file);
    drop(runner);
    assert!(eventually_gone(second));
}

#[test]
fn cancelling_a_preparing_task_returns_its_pool_member_after_the_preparation_ended() {
    let f = Waiting::new();
    let (mut runner, pid) = f.started();
    f.cancel();
    f.tick(&mut runner);
    assert_eq!(
        gpu_holders(&f.ctx.pools),
        vec![f.task.id.clone()],
        "종료를 확인하기 전에 놓았다"
    );
    let returned = tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| {
            f.tick(&mut runner);
            f.returned_after(pid)
        },
    );
    assert!(returned, "종료를 확인했는데 놓지 않았다");
    assert!(!handle_left(&f.mem, &f.task.id));
}

/// 러너가 끝나면 전처리를 확인할 곳이 없어지므로, 끝날 때 프로세스가 끝난 것까지 기다린다.
#[test]
fn a_runner_ends_after_the_preparations_it_started() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    drop(runner);
    assert!(gone(pid), "러너가 전처리보다 먼저 끝났다");
}

/// 멈추는 중인 러너의 task 를 취소하면 러너 밖의 정리가 맡는다.
#[test]
fn a_cancel_settled_outside_the_runner_waits_for_the_preparation_to_end() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    f.cancel();
    assert!(super::super::settle_ended_task(&f.ctx, 1, &f.current()));
    assert!(f.returned_after(pid), "정리했는데 점유가 남았다");
    drop(runner);
}

/// 호스트가 꺼진 뒤에도 남은 전처리가 있으면, 끝낸 것을 확인한 뒤 handle 을 지우고 결과 불명으로 끝낸다.
#[test]
fn a_restart_ends_the_preparation_left_by_the_last_host_and_fails_the_attempt() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    f.host_restarted();
    let reloaded = super::super::purge_and_reload_on_restart(&f.ctx, 1);
    assert!(reloaded.is_empty());
    assert!(f.returned_after(pid), "끝난 회차의 점유가 남았다");
    assert!(!handle_left(&f.mem, &f.task.id));
    let state = f.current().state;
    assert!(matches!(state, TaskState::Unknown { .. }), "{state:?}");
    drop(runner);
}

/// 남은 전처리가 끝난 것을 확인하지 못하면 handle 과 요소를 남기고, 다음 복원이 확인한 뒤 끝낸다
/// ([`a_runner_settles_a_preparation_that_ends_after_the_restart`]).
#[test]
fn a_restart_keeps_the_pool_element_while_the_preparation_is_not_confirmed_ended() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    let mut member = spawn_member(pid);
    f.host_restarted();

    // 남긴 전처리를 러너에 넘긴다. 부팅 정리처럼 받는 러너가 없으면 다음 복원이 다시 본다.
    assert_eq!(
        super::super::purge_and_reload_on_restart(&f.ctx, 1).len(),
        1
    );
    assert_eq!(f.current().state, TaskState::Running);
    assert!(handle_left(&f.mem, &f.task.id));
    assert!(f.holds_pool_member(), "확인하지 못한 회차의 요소를 놓았다");

    member.wait().unwrap();
    assert!(super::super::purge_and_reload_on_restart(&f.ctx, 1).is_empty());
    assert!(f.returned_after(pid), "끝난 회차의 점유가 남았다");
    let state = f.current().state;
    assert!(matches!(state, TaskState::Unknown { .. }), "{state:?}");
    drop(runner);
}

/// `go` 가 생길 때까지 기다렸다가 0 으로 끝나는 전처리.
const UNTIL_GO: &str = "while [ ! -e go ]; do sleep 0.01; done";

/// 저장한 PID 를 다른 프로세스가 받았으면 앞 묶음은 이미 빈 것이다. 그 프로세스를 건드리지 않고 끝낸다.
#[test]
fn a_restart_does_not_wait_for_a_process_that_reused_the_pid_of_the_preparation() {
    let f = Waiting::new();
    let (runner, _) = f.started();
    let mut other = crate::process_gone_tests_support::OwnedChild::leading_group(
        std::process::Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap(),
    );
    let mut handle = f.stored_handle();
    let started_at = process_start::start_time(other.id()).unwrap();
    handle["preprocess"] = serde_json::json!({"pid": other.id(), "started_at": started_at + 1});
    f.put(&handle);
    f.host_restarted();

    super::super::purge_and_reload_on_restart(&f.ctx, 1);
    let state = f.current().state;
    assert!(matches!(state, TaskState::Unknown { .. }), "{state:?}");
    assert!(gpu_holders(&f.ctx.pools).is_empty());
    assert!(!handle_left(&f.mem, &f.task.id));
    assert!(other.try_wait().is_none(), "다른 프로세스를 끝냈다");
    drop(runner);
}

/// 재시작 정리가 확인하지 못한 전처리는 켜져 있는 러너가 다시 확인한다. 그동안 요소는 그 task 에
/// 이어져 있어 다른 요청이 받지 못한다.
#[test]
fn a_runner_settles_a_preparation_that_ends_after_the_restart() {
    let f = Waiting::new();
    let (last_host, pid) = f.started();
    let mut member = spawn_member(pid);
    f.host_restarted();

    let mut runner = f.restored();
    for _ in 0..3 {
        f.tick(&mut runner);
        assert_eq!(f.current().state, TaskState::Running);
        assert!(f.holds_pool_member());
    }
    member.wait().unwrap();
    assert!(f.eventually_returned(&mut runner));
    let state = f.current().state;
    assert!(matches!(state, TaskState::Unknown { .. }), "{state:?}");
    drop(last_host);
}

/// 그 사이 취소하고 재시도해도 묶음이 빈 뒤에 점유를 놓고 새 회차를 시작한다.
#[test]
fn a_retry_waits_for_a_preparation_left_by_the_last_host() {
    let f = Waiting::new();
    let (last_host, pid) = f.started();
    let mut member = spawn_member(pid);
    f.host_restarted();
    let mut runner = f.restored();
    std::fs::remove_file(&f.pid_file).unwrap();
    f.cancel();
    f.store(|store| drop(store.retry(1, &f.task.id, false, 1300).unwrap()));
    for _ in 0..3 {
        f.tick(&mut runner);
        assert_eq!(f.current().state, TaskState::Ready);
        assert!(f.holds_pool_member());
    }
    member.wait().unwrap();
    assert!(tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| {
            f.tick(&mut runner);
            f.current().state == TaskState::Running
        },
    ));
    let second = read_pid(&f.pid_file);
    assert!(gone(pid));
    drop(runner);
    assert!(eventually_gone(second));
    drop(last_host);
}

/// task 목록을 읽은 뒤 취소되고 그 tick 에 전처리가 성공해도 본 작업을 시작하지 않는다.
#[test]
fn a_task_cancelled_after_it_was_listed_does_not_start_its_command() {
    let f = Waiting::preparing(UNTIL_GO, 60_000);
    let (mut runner, _) = f.started();
    let listed = f.current();
    f.cancel();
    f.go();
    f.reported(&runner);
    f.tick_seeing(&mut runner, &listed);
    let handle = f.stored_handle();
    assert_eq!(
        handle["kind"], "await_dispatch_answer",
        "본 작업을 시작했다"
    );
    assert!(f.eventually_returned(&mut runner));
    assert!(matches!(f.current().state, TaskState::Cancelled));
}

/// 같은 순서로 취소하고 재시도까지 했으면 앞 회차의 본 작업을 시작하지 않는다.
#[test]
fn a_task_retried_after_it_was_listed_does_not_start_the_command_of_the_earlier_attempt() {
    let f = Waiting::preparing(UNTIL_GO, 60_000);
    let (mut runner, _) = f.started();
    let listed = f.current();
    f.cancel();
    f.store(|store| drop(store.retry(1, &f.task.id, false, 1300).unwrap()));
    f.go();
    f.reported(&runner);
    f.tick_seeing(&mut runner, &listed);
    assert_eq!(f.stored_handle()["kind"], "await_dispatch_answer");
    assert_eq!(f.current().state, TaskState::Ready);
    // 새 회차가 이미 Running 이어도 앞 회차의 것은 시작하지 않는다.
    f.store(|store| {
        drop(
            store
                .set_state(1, &f.task.id, TaskState::Running, 1350)
                .unwrap(),
        )
    });
    let of = |task: &Task| task.attempt.as_ref().map(|a| a.id.clone());
    assert_ne!(of(&f.current()), of(&listed));
    f.tick_seeing(&mut runner, &listed);
    assert_eq!(f.stored_handle()["kind"], "await_dispatch_answer");
    drop(runner);
}

/// task 를 읽지 못하면 본 작업을 미루고, 전처리 결과를 버리지 않고 다음 tick 에 시작한다.
#[test]
fn a_command_waits_while_its_task_cannot_be_read() {
    use tasty_memory::testing::faults::{Faults, FaultyStore};
    let faults = Arc::new(Faults::default().reading("tasty.agent.task."));
    let mem: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    let f = Waiting::stored_in(tempfile::tempdir().unwrap(), mem, UNTIL_GO, 60_000);
    let (mut runner, _) = f.started();
    f.go();
    f.reported(&runner);
    let listed = f.current();
    Faults::arm(&faults.key_reads, 1);
    f.tick_seeing(&mut runner, &listed);
    assert_eq!(
        faults.key_reads.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(f.current().state, TaskState::Running);
    assert_eq!(f.stored_handle()["kind"], "await_dispatch_answer");
    f.tick_seeing(&mut runner, &listed);
    assert!(f.eventually_returned(&mut runner));
    assert_eq!(f.current().state, TaskState::Succeeded);
}

/// 러너가 본 작업을 시작하는 동안의 백그라운드 취소 정리는, 끝난 전처리의 handle 만 보고 점유를 놓지 않는다.
#[test]
fn a_cancel_settled_in_the_background_waits_for_a_command_being_started() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    let handle = f.stored_handle();
    f.cancel();
    drop(runner);
    assert!(gone(pid));
    f.put(&handle);
    let starting = f.ctx.task_waker_hub.begin_start(1, &f.task.id);
    let settling = f.settling_is_put_off(f.captured());
    let me = std::process::id();
    f.put(&handle_record(
        me,
        process_start::start_time(me).unwrap(),
        None,
    ));
    drop(starting);
    assert!(settling.join().unwrap());
    assert!(f.holds_pool_member(), "본 작업이 도는데 점유를 놓았다");
}

/// 리더가 0 으로 끝났어도 시간 초과로 멈춘 전처리는 실패다.
#[test]
fn a_preparation_that_timed_out_after_its_leader_ended_is_a_failure() {
    let f = Waiting::preparing("sleep 60 & exit 0", 300);
    let (mut runner, _) = f.started();
    f.reported(&runner);
    f.tick(&mut runner);
    let TaskState::Failed { error } = f.current().state else {
        panic!("{:?}", f.current().state);
    };
    assert!(error.contains("before the timeout"), "{error}");
    assert!(f.eventually_returned(&mut runner));
}

/// 리더를 회수했어도 묶음에 구성원이 남았으면 끝난 것이 아니다. 취소를 본 때가 리더의 회수보다 앞이든
/// 뒤든, 전처리가 실패했든 같다.
#[test]
fn holdings_stay_until_the_process_group_of_the_preparation_is_empty() {
    for (script, cancel_first) in [
        ("exec sleep 60", true),
        (UNTIL_GO, false),
        ("while [ ! -e go ]; do sleep 0.01; done; exit 3", false),
    ] {
        let f = Waiting::preparing(script, 60_000);
        let (mut runner, pid) = f.started();
        let mut member = spawn_member(pid);
        if cancel_first {
            f.cancel();
            f.tick(&mut runner);
        }
        f.go();
        f.reported(&runner);
        if !cancel_first && !script.contains("exit") {
            f.cancel();
        }
        for _ in 0..3 {
            f.tick(&mut runner);
            assert!(f.holds_pool_member(), "{script}");
        }
        assert!(f.current().state.is_terminal());
        member.wait().unwrap();
        assert!(f.eventually_returned(&mut runner), "{script}");
    }
}

/// 리더를 회수한 뒤에도 남아 도는 구성원은 Run 의 취소처럼 묶음에 신호를 보내 끝낸다.
#[test]
fn members_left_after_the_leader_was_collected_are_ended() {
    let f = Waiting::new();
    let (mut runner, pid) = f.started();
    let mut kept = spawn_member(pid);
    f.cancel();
    f.tick(&mut runner);
    f.reported(&runner);
    // 회수하지 않은 구성원이 묶음을 붙잡고 있어 새 구성원이 들어간다.
    let mut late = spawn_member(pid);
    f.tick(&mut runner);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(10),
            |_| late.try_wait().unwrap().is_some(),
        ),
        "남은 구성원을 끝내지 않았다"
    );
    assert!(f.holds_pool_member());
    kept.wait().unwrap();
    assert!(f.eventually_returned(&mut runner));
}

/// 러너가 취소를 본 tick 바로 뒤나 보기 전에 멈춰도, 끝낸 전처리의 점유를 돌려주고 끝난다.
#[test]
fn a_runner_that_stops_after_a_cancel_returns_the_pool_member() {
    for seen in [true, false] {
        let f = Waiting::new();
        let (mut runner, pid) = f.started();
        f.cancel();
        if seen {
            f.tick(&mut runner);
        }
        super::super::end_runner(&f.ctx, 1, runner);
        assert!(f.returned_after(pid), "seen={seen}");
        assert!(!handle_left(&f.mem, &f.task.id));
    }
}

/// 취소하지 않은 회차의 점유와 handle 은 러너가 끝나도 남는다.
#[test]
fn a_runner_that_stops_keeps_the_holdings_of_a_running_task() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    super::super::end_runner(&f.ctx, 1, runner);
    assert!(gone(pid));
    assert_eq!(f.current().state, TaskState::Running);
    assert!(f.holds_pool_member());
}

/// 본 작업의 handle 을 끝내 저장하지 못했으면, 러너가 끝날 때의 정리도 저장된 전처리의 handle 만 보고
/// 점유를 놓지 않는다.
#[test]
fn a_runner_that_stops_keeps_the_pool_member_of_a_run_whose_handle_was_not_saved() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    f.cancel();
    drop(runner);
    assert!(gone(pid) && f.holds_pool_member());
    let settle = || super::super::settle::settle_at_runner_end(&f.ctx, 1, Instant::now() + WAIT);
    let unsaved = f.ctx.task_waker_hub.begin_start(1, &f.task.id);
    settle();
    assert!(f.holds_pool_member(), "본 작업이 도는데 점유를 놓았다");
    drop(unsaved);
    settle();
    assert!(gpu_holders(&f.ctx.pools).is_empty() && !handle_left(&f.mem, &f.task.id));
}

/// 저장소의 task 를 다시 읽기 전에 시작하는 중이라고 표시한다. 저장소를 붙잡아 러너를 그 읽기에 세워 두고 본다.
#[test]
fn a_command_that_follows_its_preparation_is_marked_before_its_task_is_read() {
    let f = Waiting::preparing(UNTIL_GO, 60_000);
    let (mut runner, _) = f.started();
    f.go();
    f.reported(&runner);
    let listed = f.current();
    let (mem, hub, id) = (
        f.mem.clone(),
        f.ctx.task_waker_hub.clone(),
        f.task.id.clone(),
    );
    let (held, holding) = std::sync::mpsc::channel();
    let observer = std::thread::spawn(move || {
        let _store = mem.lock().unwrap();
        held.send(()).unwrap();
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(5),
            |_| hub.is_starting(1, &id),
        )
    });
    holding.recv().unwrap();
    f.tick_seeing(&mut runner, &listed);
    assert!(observer.join().unwrap(), "표시 없이 task 를 읽었다");
    assert!(f.eventually_returned(&mut runner));
    assert!(!f.ctx.task_waker_hub.is_starting(1, &f.task.id));
}

/// 러너가 끝날 때는 리더를 회수한 전처리의 남은 구성원도 끝낸다.
#[test]
fn a_runner_that_stops_ends_the_members_left_by_a_finished_preparation() {
    let f = Waiting::preparing(UNTIL_GO, 60_000);
    let (runner, pid) = f.started();
    let mut kept = spawn_member(pid);
    f.go();
    f.reported(&runner);
    let mut late = spawn_member(pid);
    super::super::end_runner(&f.ctx, 1, runner);
    let ended = tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| late.try_wait().unwrap().is_some(),
    );
    if !ended {
        late.kill().unwrap();
        late.wait().unwrap();
    }
    kept.kill().unwrap();
    kept.wait().unwrap();
    assert!(ended, "남은 구성원을 끝내지 않았다");
}

/// 끝나지 않은 전처리가 지금 회차의 것이 아니면, 그 전처리로 지금 회차를 끝내지 않도록 러너에 넘기지 않는다.
#[test]
fn a_restart_does_not_hand_over_a_preparation_of_another_attempt() {
    // 풀 요소를 받는 task 면 재시작 정리가 그 회차를 먼저 끝내므로 요소를 받지 않는 task 로 본다.
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(dir.path());
    let f = Waiting::with(
        dir,
        mem,
        "exec sleep 60",
        60_000,
        serde_json::json!({}),
        "true",
        false,
    );
    let (last_host, pid) = f.started();
    let mut member = spawn_member(pid);
    let mut handle = f.stored_handle();
    handle[crate::runner_host::HANDLE_ATTEMPT_FIELD] = "an earlier attempt".into();
    f.put(&handle);
    assert!(super::super::purge_and_reload_on_restart(&f.ctx, 1).is_empty());
    assert_eq!(f.current().state, TaskState::Running);
    assert!(
        handle_left(&f.mem, &f.task.id),
        "끝나지 않은 전처리의 기록을 지웠다"
    );
    member.wait().unwrap();
    drop(last_host);
}

/// 본 작업의 handle 을 끝내 저장하지 못한 채 러너가 내려가도, 러너 밖의 취소 정리는 저장된 전처리의
/// handle 만 보고 점유를 놓지 않는다. 다음 러너가 시작하면 예전처럼 정리한다.
#[test]
fn a_run_whose_handle_was_never_saved_keeps_its_pool_member_after_the_runner_is_gone() {
    use tasty_memory::testing::faults::{Faults, FaultyStore};
    let faults = Arc::new(Faults::default().writing(crate::runner_host::HANDLE_KEY_PREFIX));
    let mem: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    let f = Waiting::with(
        tempfile::tempdir().unwrap(),
        mem,
        UNTIL_GO,
        60_000,
        serde_json::json!({}),
        "echo $$ > main.pid; exec sleep 60",
        true,
    );
    let (mut runner, _) = f.started();
    f.go();
    f.reported(&runner);
    Faults::arm(&faults.key_writes, u32::MAX);
    f.tick(&mut runner);
    let main = read_pid(&f._dir.path().join_local("main.pid"));
    assert_eq!(f.stored_handle()["kind"], "await_dispatch_answer");
    f.cancel();
    let captured = f.captured();
    super::super::end_runner(&f.ctx, 1, runner);
    Faults::arm(&faults.key_writes, 0);

    let settling = f.settling_is_put_off(captured);
    assert!(!gone(main), "본 작업이 끝나 있어 시험이 성립하지 않는다");
    let next = f.restored();
    assert!(!f.ctx.task_waker_hub.is_starting(1, &f.task.id));
    assert!(settling.join().unwrap());
    assert!(gpu_holders(&f.ctx.pools).is_empty() && !handle_left(&f.mem, &f.task.id));
    drop(next);
    let main_proc = crate::runner_host::RunProc {
        pid: main,
        started_at: process_start::start_time(main),
    };
    assert_eq!(
        main_proc.terminate(),
        crate::runner_host::Termination::Signalled
    );
    assert!(eventually_gone(main));
}

/// 예산 예약을 돌려주지 못했거나 task 를 읽지 못했으면 handle 을 남기고, 다음 정리가 모두 정리한다.
#[test]
fn a_handle_stays_until_the_holdings_of_its_task_are_returned() {
    use tasty_agent::budget::{self, EntryOrigin, EntryState, LedgerStore};
    use tasty_memory::testing::faults::{Faults, FaultyStore};
    for unread in [budget::STATE_KEY, "tasty.agent.task."] {
        let faults = Arc::new(Faults::default().reading(unread));
        let mem: Arc<Mutex<dyn MemoryStorage>> =
            Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
        let memory = serde_json::json!({"resources": {"memory": "1Gi"}});
        let dir = tempfile::tempdir().unwrap();
        let f = Waiting::with(dir, mem, "exec sleep 60", 60_000, memory, "true", true);
        f.ctx.budget.set_budget(budget::Budget {
            cpu_millis: None,
            memory_mib: Some(8 * 1024),
        });
        let reserved = || {
            let mut guard = f.mem.lock().unwrap();
            let ledger = LedgerStore::new(&mut *guard, HOST_OWNER).load().unwrap();
            ledger.entries.iter().any(|e| {
                e.state == EntryState::Granted
                    && matches!(&e.origin, EntryOrigin::Runner { task_id, .. } if *task_id == f.task.id)
            })
        };
        let (runner, pid) = f.started();
        assert!(f.holds_pool_member() && reserved());
        f.cancel();
        drop(runner);
        assert!(gone(pid));
        let ended = f.current();

        Faults::arm(&faults.key_reads, 1);
        assert!(!super::super::settle_ended_task(&f.ctx, 1, &ended));
        let unused = faults.key_reads.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(unused, 0, "{unread}");
        assert!(handle_left(&f.mem, &f.task.id), "{unread}");
        assert!(reserved(), "{unread}");

        assert!(super::super::settle_ended_task(&f.ctx, 1, &ended));
        assert!(!handle_left(&f.mem, &f.task.id), "{unread}");
        assert!(
            gpu_holders(&f.ctx.pools).is_empty() && !reserved(),
            "{unread}"
        );
    }
}

/// 풀의 정의가 이미 지워졌어도 요소를 돌려준 것으로 끝난다. handle 이 영영 남지 않는다.
#[test]
fn a_pool_whose_definition_no_longer_exists_does_not_keep_the_handle() {
    let f = Waiting::new();
    let (runner, _) = f.started();
    f.cancel();
    drop(runner);
    assert!(f.holds_pool_member());
    std::fs::remove_file(tasty_agent::pool::def_path(f._dir.path(), "gpu")).unwrap();
    assert!(super::super::settle_ended_task(&f.ctx, 1, &f.current()));
    assert!(!handle_left(&f.mem, &f.task.id));
    let held = f.ctx.pools.held_by_tasks(Some((1, &f.task.id)));
    assert!(held.is_empty());
}

/// 러너가 끝날 때의 정리는 기한이 지났으면 시작하지 않는다. 남은 것은 다음 정리의 몫이다.
#[test]
fn the_cleanup_of_a_stopping_runner_starts_nothing_after_its_deadline() {
    let f = Waiting::new();
    let (runner, pid) = f.started();
    f.cancel();
    drop(runner);
    assert!(gone(pid));
    super::super::settle::settle_at_runner_end(&f.ctx, 1, Instant::now());
    assert!(f.holds_pool_member(), "기한이 지난 뒤에 정리를 시작했다");
    super::super::settle::settle_at_runner_end(&f.ctx, 1, Instant::now() + WAIT);
    assert!(gpu_holders(&f.ctx.pools).is_empty() && !handle_left(&f.mem, &f.task.id));
}

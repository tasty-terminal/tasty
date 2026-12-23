//! 러너 제어는 호스트에 하나다. 켜면 task 가 지정한 workspace 마다 러너 스레드가 돌고, 켜져 있는 동안
//! 새로 task 를 받은 workspace 는 제출 때 시작한다. 정지 중에 다시 켠 workspace 는 그 스레드가 끝난
//! 뒤 시작한다.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::Value;
use tasty_agent::TaskState;
use tasty_ipc::host_call::HostIpcInjector;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_ipc::server::IpcCommand;
use tasty_memory::writer::{ChangeFeed, MemoryAccess, MemoryRequest, MemoryWriter, WriterStore};
use tasty_memory::{MemoryStorage, MemoryStore};
use tasty_utils::test_wait::holds_by_every;

use crate::pool::fixture::wants;
use crate::test_runs::{custom, read, run_in, started, stored};
use crate::{TaskScope, TaskService};

const WAIT: Duration = Duration::from_secs(10);
/// 시험이 쥔 요청이 상한으로 풀리지 않게 하는 러너의 응답 대기 상한.
const HELD_DISPATCH_TIMEOUT: Duration = Duration::from_secs(60);

struct Host {
    svc: TaskService,
    scope: TaskScope,
    /// 메인 스레드 역할. 러너가 보낸 host 요청이 여기로 온다.
    rx: mpsc::Receiver<IpcCommand>,
    mem: Arc<Mutex<dyn MemoryStorage>>,
    _writer: Option<MemoryWriter<WriterStore>>,
    _td: tempfile::TempDir,
}

fn host() -> Host {
    host_with(false)
}

/// 저장소 요청을 별도 스레드가 처리하는 호스트. 기다리지 않는 읽기의 답은 시험이 거둘 때 온다.
fn queued_host() -> Host {
    host_with(true)
}

fn host_with(queued: bool) -> Host {
    let td = tempfile::tempdir().unwrap();
    let mem: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(
        MemoryStore::open(&td.path().join_local("mem.db")).unwrap(),
    ));
    let host_ipc = Arc::new(OnceLock::new());
    let (tx, rx) = mpsc::channel::<IpcCommand>();
    host_ipc
        .set(HostIpcInjector::new(tx, Arc::new(|| {})))
        .ok()
        .expect("set once");
    let changes = Arc::new(ChangeFeed::default());
    let writer = queued.then(|| {
        tasty_memory::writer::spawn(
            WriterStore::shared(mem.clone()),
            changes.clone(),
            tasty_utils::batch_writer::Limits::default(),
            Arc::new(tasty_utils::batch_writer::SystemClock),
            Arc::new(|| {}),
        )
        .unwrap()
    });
    let access = match &writer {
        Some(writer) => MemoryAccess::writer(writer.handle(), changes),
        None => MemoryAccess::inline(mem.clone()),
    };
    let svc = TaskService::new(
        access,
        host_ipc,
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    svc.set_host_dispatch_timeout(HELD_DISPATCH_TIMEOUT);
    let scope = svc.host_scope();
    Host {
        svc,
        scope,
        rx,
        mem,
        _writer: writer,
        _td: td,
    }
}

/// 저장소를 붙잡아 뒤의 요청이 답을 받지 못하게 한다. 돌려준 끝으로 신호를 보내거나 버리면 풀린다.
fn hold_store(host: &Host) -> mpsc::Sender<()> {
    let (release, held) = mpsc::channel::<()>();
    let (holding, started) = mpsc::channel();
    let ticket = host
        .svc
        .memory_access()
        .submit(MemoryRequest::read(0, move |_| {
            if holding.send(()).is_ok() {
                // 보내는 끝을 버려도 풀린다.
                held.recv().ok();
            }
            Ok(())
        }));
    assert!(ticket.is_ok(), "the store did not accept the request");
    started.recv_timeout(WAIT).expect("the store is held");
    release
}

/// 그 workspace 를 지정한 Ready 실행 하나. 메서드 이름에 workspace 를 실어 어느 것이 나갔는지 본다.
fn task_in(host: &Host, workspace_id: u32, name: &str) {
    let content = custom(&format!("fake.ws{workspace_id}"));
    let run = run_in(workspace_id, &format!("tr-{name}"), content, Value::Null);
    stored(&mut *host.mem.lock().unwrap(), run);
}

/// 러너 시작 IPC 가 하는 대로 호스트 러너를 켠다.
fn start(host: &Host) -> bool {
    host.svc.host_runner_start(&host.scope)
}

fn answer(cmd: IpcCommand) {
    let id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
    cmd.response_tx
        .send(JsonRpcResponse::success(id, serde_json::json!({})))
        .expect("runner waits for the dispatch");
}

/// 다음 dispatch 의 메서드 이름. 받은 요청에는 바로 답한다.
fn next_method(host: &Host) -> String {
    let cmd = host.rx.recv_timeout(WAIT).expect("runner sent a dispatch");
    let method = cmd.request.method.clone();
    answer(cmd);
    method
}

/// 러너를 붙잡은 동안의 시작 요청은 받아 두고, 풀면 그대로 이룬다. 붙잡은 동안에는 아무 task 도 나가지 않는다.
#[test]
fn a_start_while_the_runners_are_held_takes_effect_when_they_are_let_go() {
    let host = host();
    task_in(&host, 1, "one");
    host.svc.hold_runners();
    start(&host);
    host.svc.poll_runner_stops();
    assert!(!host.svc.runner_start(&host.scope, 1));
    assert!(host.rx.recv_timeout(Duration::from_millis(500)).is_err());
    host.svc.let_runners_start();
    assert_eq!(next_method(&host), "fake.ws1");
}

#[test]
fn starting_the_host_runner_runs_the_tasks_of_every_designated_workspace() {
    let host = host();
    task_in(&host, 1, "one");
    task_in(&host, 2, "two");
    assert_eq!(host.svc.host_runner_status(&host.scope).state(), "stopped");
    assert_eq!(
        host.svc.host_runner_status(&host.scope).ready_count,
        Some(2)
    );

    assert!(start(&host));

    let mut sent = [next_method(&host), next_method(&host)];
    sent.sort_unstable();
    assert_eq!(sent, ["fake.ws1", "fake.ws2"]);
    assert_eq!(host.svc.host_runner_status(&host.scope).state(), "running");
    assert!(
        !start(&host),
        "a second start reports the runner as already on"
    );
}

#[test]
fn a_workspace_that_gets_its_first_task_while_the_runner_is_on_starts_at_submit() {
    let host = host();
    assert!(start(&host));
    assert_eq!(host.svc.runner_worker_finished(5), None);

    task_in(&host, 5, "late");
    host.svc.ensure_runner(&host.scope, 5);

    assert_eq!(next_method(&host), "fake.ws5");
}

#[test]
fn a_submit_does_not_start_anything_while_the_host_runner_is_off() {
    let host = host();
    task_in(&host, 1, "idle");

    host.svc.ensure_runner(&host.scope, 1);

    assert_eq!(
        host.svc.runner_worker_finished(1),
        None,
        "no runner thread was registered"
    );
    assert_eq!(host.svc.host_runner_status(&host.scope).state(), "stopped");
    // 같은 호출이 켜진 뒤에는 스레드를 등록한다.
    assert!(start(&host));
    assert!(host.svc.runner_worker_finished(1).is_some());
}

#[test]
fn a_start_during_a_stop_takes_effect_once_the_stopping_thread_has_ended() {
    let host = host();
    task_in(&host, 1, "first");
    task_in(&host, 1, "second");
    assert!(start(&host));
    let held = host.rx.recv_timeout(WAIT).expect("first dispatch");

    let receipt = host.svc.host_runner_stop(&host.scope);
    assert_eq!(host.svc.host_runner_status(&host.scope).state(), "stopping");
    // 정지 중에 다시 켠다. 그 workspace 의 스레드는 아직 끝나지 않아 지금은 새로 시작하지 못한다.
    assert!(start(&host));
    answer(held);

    // 메인 루프가 하는 회수를 시험이 한다. 끝난 스레드를 회수한 뒤 남은 Ready task 가 나간다.
    let deadline = Instant::now() + WAIT;
    let mut restarted = None;
    assert!(
        holds_by_every(deadline, Duration::from_millis(10), |_| {
            host.svc.poll_runner_stops();
            if restarted.is_none() {
                restarted = host.rx.try_recv().ok();
            }
            restarted.is_some()
        }),
        "the remaining task was not dispatched after the restart"
    );
    answer(restarted.expect("dispatch"));
    assert_ne!(receipt.poll(), super::RunnerStopObservation::Waiting);
    assert_eq!(host.svc.host_runner_status(&host.scope).state(), "running");
}

#[test]
fn stopping_the_host_runner_stops_every_workspace_and_leaves_ready_tasks() {
    let host = host();
    task_in(&host, 1, "one");
    task_in(&host, 2, "two");
    assert!(start(&host));
    next_method(&host);
    next_method(&host);

    let receipt = host.svc.host_runner_stop(&host.scope);
    let deadline = Instant::now() + WAIT;
    assert!(
        holds_by_every(deadline, Duration::from_millis(10), |_| {
            host.svc.poll_runner_stops();
            receipt.poll() != super::RunnerStopObservation::Waiting
        }),
        "the runner threads did not stop"
    );
    assert_eq!(host.svc.host_runner_status(&host.scope).state(), "stopped");

    // 꺼진 뒤에 받은 task 는 나가지 않고 Ready 로 남는다.
    task_in(&host, 2, "after-stop");
    host.svc.ensure_runner(&host.scope, 2);
    host.svc.poll_runner_stops();
    assert_eq!(
        host.svc.host_runner_status(&host.scope).ready_count,
        Some(1)
    );
    assert!(host.rx.try_recv().is_err());
}

#[test]
fn the_boot_cleanup_reaches_runs_of_a_workspace_that_is_no_longer_live() {
    let host = host();
    // 살아 있는 workspace 는 1 뿐이다. 9 를 지정한 실행은 닫힌 workspace 의 것이고, 요소를 받는데
    // 이어 갈 handle 이 없다.
    let handle = {
        let mut guard = host.mem.lock().unwrap();
        let run = run_in(9, "tr-abandoned", custom("fake.ws9"), Value::Null);
        let run = started(&mut *guard, wants(run, "slot", "p"));
        stored(
            &mut *guard,
            run_in(9, "tr-waiting", custom("fake.ws9"), Value::Null),
        );
        run.id
    };

    host.svc.purge_stale_agent_state_on_boot(&host.scope, &[1]);

    let mut guard = host.mem.lock().unwrap();
    let state = read(&mut *guard, &handle).state;
    assert!(
        matches!(&state, TaskState::Failed { error } if error == "host restart"),
        "{state:?}"
    );
    // 시작하지 않은 실행은 러너가 켜지면 돈다.
    assert_eq!(read(&mut *guard, "tr-waiting").state, TaskState::Ready);
}

/// 켜는 요청은 저장소를 읽기 전에 끝난다. 그 읽기에 잡히지 않은 첫 제출도 workflow workspace 의 러너를
/// 얻는다.
#[test]
fn a_first_submission_that_overlaps_the_start_request_still_runs() {
    let host = queued_host();
    host.svc.set_workflow_workspace(7);

    // 저장소 읽기의 답은 메인 루프가 거둘 때 온다. 거두지 않아 아직 오지 않은 상태다.
    let release = hold_store(&host);
    assert!(host.svc.host_runner_start(&host.scope));
    release.send(()).unwrap();
    task_in(&host, 7, "overlapping");
    host.svc.ensure_runner(&host.scope, 7);

    assert_eq!(next_method(&host), "fake.ws7");
    assert_eq!(host.svc.memory_access().detached_len(), 1);
}

/// workflow workspace 는 task 기록이 없어도 켤 때 러너 스레드를 갖는다.
#[test]
fn the_workflow_workspace_gets_its_runner_at_start_without_any_task() {
    let host = host();
    host.svc.set_workflow_workspace(7);

    assert!(host.svc.host_runner_start(&host.scope));

    assert!(host.svc.runner_worker_finished(7).is_some());
}

/// start 의 저장소 읽기가 끝나기 전에 온 stop 은 뒤늦은 답에 덮이지 않는다.
#[test]
fn a_stop_that_arrives_before_the_start_answer_keeps_the_runner_off() {
    for stops in [true, false] {
        let host = queued_host();
        task_in(&host, 1, "kept-ready");

        let release = hold_store(&host);
        assert!(host.svc.host_runner_start(&host.scope));
        let access = host.svc.memory_access();
        assert_eq!(access.detached_len(), 1, "the answer already arrived");
        if stops {
            let receipt = host.svc.host_runner_stop(&host.scope);
            assert_ne!(receipt.poll(), super::RunnerStopObservation::Waiting);
        }
        release.send(()).unwrap();
        assert!(
            holds_by_every(Instant::now() + WAIT, Duration::from_millis(5), |_| {
                access.reap_detached();
                access.detached_len() == 0
            }),
            "the start answer did not arrive"
        );

        if stops {
            assert_eq!(host.svc.host_runner_status(&host.scope).state(), "stopped");
            assert_eq!(host.svc.runner_worker_finished(1), None);
            assert!(host.rx.try_recv().is_err());
        } else {
            // 대조: 끄지 않았으면 그 답이 러너를 세운다.
            assert_eq!(next_method(&host), "fake.ws1");
        }
    }
}

/// 저장소를 읽지 않는 답이 상태 조회의 답과 같다. workflow workspace 가 없어도 켜진 것을 안다.
#[test]
fn liveness_agrees_with_the_status_and_needs_no_workflow_workspace() {
    let host = host();
    let agreed = || {
        let status = host.svc.host_runner_status(&host.scope);
        let live = host.scope.host_runner_liveness();
        assert_eq!(live, (status.running, status.crashed));
        live
    };
    assert_eq!(agreed(), (false, false));

    assert!(start(&host));
    assert_eq!(host.svc.workflow_workspace(), None);
    assert_eq!(agreed(), (true, false));

    host.svc.set_workflow_workspace(7);
    assert!(!start(&host), "it was already on");
    let registry = host.svc.runner_registry();
    let control = registry.lock_recovering().get(&7).cloned().unwrap();
    control.crashed.store(true, Ordering::Release);
    assert_eq!(agreed(), (false, true));
    control.crashed.store(false, Ordering::Release);

    host.svc.host_runner_stop(&host.scope);
    assert_eq!(agreed(), (false, false));
}

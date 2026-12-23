//! 러너 제어는 호스트에 하나다. 켜면 task 가 지정한 workspace 마다 러너 스레드가 돌고, 켜져 있는 동안
//! 새로 task 를 받은 workspace 는 제출 때 시작한다. 정지 중에 다시 켠 workspace 는 그 스레드가 끝난
//! 뒤 시작한다.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{OnFailure, TaskCommand, TaskStore};
use tasty_ipc::host_call::HostIpcInjector;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_ipc::server::IpcCommand;
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryStore};
use tasty_utils::test_wait::holds_by_every;

use crate::{TaskScope, TaskService};

const WAIT: Duration = Duration::from_secs(10);
/// 시험이 쥔 요청이 상한으로 풀리지 않게 하는 러너의 응답 대기 상한.
const HELD_DISPATCH_TIMEOUT: Duration = Duration::from_secs(60);

struct Host {
    _td: tempfile::TempDir,
    mem: Arc<Mutex<dyn MemoryStorage>>,
    svc: TaskService,
    scope: TaskScope,
    /// 메인 스레드 역할. 러너가 보낸 host 요청이 여기로 온다.
    rx: mpsc::Receiver<IpcCommand>,
}

fn host() -> Host {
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
    let svc = TaskService::new(
        tasty_memory::writer::MemoryAccess::inline(mem.clone()),
        host_ipc,
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    svc.set_host_dispatch_timeout(HELD_DISPATCH_TIMEOUT);
    let scope = svc.host_scope();
    Host {
        _td: td,
        mem,
        svc,
        scope,
        rx,
    }
}

/// 그 workspace 를 지정한 Ready task 하나. 메서드 이름에 workspace 를 실어 어느 것이 나갔는지 본다.
fn task_in(host: &Host, workspace_id: u32, name: &str) {
    task_at(host, workspace_id, name, 1000);
}

fn task_at(host: &Host, workspace_id: u32, name: &str, now_ms: u64) {
    let mut guard = host.mem.lock().unwrap();
    let seq: &AtomicU64 = host.scope.agent_seq();
    TaskStore::new(&mut *guard, HOST_OWNER, seq)
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id,
            name: name.to_string(),
            command: TaskCommand::Custom {
                ipc_method: format!("fake.ws{workspace_id}"),
                params: serde_json::json!({}),
                poll: None,
            },
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms,
        })
        .unwrap();
}

/// 러너 시작 IPC 가 하는 대로, 저장된 task 가 지정한 workspace 를 읽어 호스트 러너를 켠다.
fn start(host: &Host) -> bool {
    let workspaces: std::collections::BTreeSet<u32> = {
        let mut guard = host.mem.lock().unwrap();
        let seq: &AtomicU64 = host.scope.agent_seq();
        TaskStore::new(&mut *guard, HOST_OWNER, seq)
            .list_all()
            .unwrap()
            .iter()
            .map(|task| task.workspace_id)
            .collect()
    };
    let workspaces: Vec<u32> = workspaces.into_iter().collect();
    let started = host.svc.host_runner_start(&host.scope);
    host.svc.host_runner_cover(&host.scope, &workspaces);
    started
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
fn the_boot_cleanup_reaches_tasks_of_a_workspace_that_is_no_longer_live() {
    let host = host();
    let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system()).unwrap() as u64;
    // 살아 있는 workspace 는 1 뿐이다. 9 를 지정한 task 는 닫힌 workspace 의 것이다.
    task_at(&host, 9, "abandoned", 1000);
    task_at(&host, 9, "recent", now);

    host.svc.purge_stale_agent_state_on_boot(&host.scope, &[1]);

    let mut guard = host.mem.lock().unwrap();
    let seq: &AtomicU64 = host.scope.agent_seq();
    let names: Vec<String> = TaskStore::new(&mut *guard, HOST_OWNER, seq)
        .list_all()
        .unwrap()
        .into_iter()
        .map(|task| task.name)
        .collect();
    assert_eq!(names, ["recent"]);
}

/// 켜는 요청은 저장소를 읽기 전에 끝난다. 그 읽기에 잡히지 않은 첫 제출도 workflow workspace 의 러너를
/// 얻는다.
#[test]
fn a_first_submission_that_overlaps_the_start_request_still_runs() {
    let host = host();
    host.svc.set_workflow_workspace(7);

    // 저장소 읽기(task 가 없다)의 답이 오기 전의 상태다.
    assert!(host.svc.host_runner_start(&host.scope));
    task_in(&host, 7, "overlapping");
    host.svc.ensure_runner(&host.scope, 7);
    host.svc.host_runner_cover(&host.scope, &[]);

    assert_eq!(next_method(&host), "fake.ws7");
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
    let host = host();
    task_in(&host, 1, "kept-ready");

    assert!(host.svc.host_runner_start(&host.scope));
    let receipt = host.svc.host_runner_stop(&host.scope);
    host.svc.host_runner_cover(&host.scope, &[1]);

    let deadline = Instant::now() + WAIT;
    assert!(
        holds_by_every(deadline, Duration::from_millis(10), |_| {
            host.svc.poll_runner_stops();
            receipt.poll() != super::RunnerStopObservation::Waiting
        }),
        "the runner threads did not stop"
    );
    assert_eq!(host.svc.host_runner_status(&host.scope).state(), "stopped");
    assert_eq!(host.svc.runner_worker_finished(1), None);
    assert!(host.rx.try_recv().is_err());
}

//! 호스트가 꺼지면서 큐의 상태 조회를 거절해도 그 회차는 아직 도는 것으로 남고, 다시 켜면 조회를 이어 끝낸다.
//! agent 세션에 보내던 지시를 거절하면 다시 켠 뒤 그 지시를 보낸다.
//! 시험이 조회를 쥔 채 정지를 요청한 뒤 거절하므로 순서가 정해져 있다.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::{Task, TaskState};
use tasty_ipc::host_call::HostIpcInjector;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_ipc::server::IpcCommand;
use tasty_memory::{MemoryStorage, MemoryStore};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by_every;

use super::RunnerStopObservation;
use crate::test_runs::{read, run_of, stored};
use crate::{TaskScope, TaskService};

const WAIT: Duration = Duration::from_secs(10);
/// 시험이 쥔 요청이 상한으로 풀리지 않게 하는 러너의 응답 대기 상한.
const HELD_DISPATCH_TIMEOUT: Duration = Duration::from_secs(60);
const RUN: &str = "tr-polled";

/// 한 번 켠 호스트. 시험이 메인 루프 대신 `rx` 의 요청에 답한다.
struct Host {
    svc: TaskService,
    scope: TaskScope,
    rx: mpsc::Receiver<IpcCommand>,
    mem: Arc<Mutex<dyn MemoryStorage>>,
}

impl Host {
    fn boot(dir: &Path) -> Self {
        let mem: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(
            MemoryStore::open(&dir.join_local("mem.db")).unwrap(),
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
        Self {
            svc,
            scope,
            rx,
            mem,
        }
    }

    fn start(&self) {
        assert!(self.svc.runner_start(&self.scope, 1));
    }

    fn next(&self, method: &str) -> IpcCommand {
        let cmd = self.rx.recv_timeout(WAIT).expect("a host request");
        assert_eq!(cmd.request.method, method);
        cmd
    }

    fn task(&self) -> Task {
        read(&mut *self.mem.lock().unwrap(), RUN)
    }

    fn ended(&self) -> Task {
        let mut task = self.task();
        let ended = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
            task = self.task();
            task.state.is_terminal()
        });
        assert!(ended, "the task is still {:?}", task.state);
        task
    }

    /// 상태를 물어 완료를 아는 실행을 시작하고 첫 조회를 쥔다.
    fn polling(&self) -> IpcCommand {
        let content = json!({"command": {
            "kind": "custom", "ipc_method": "fake.spawn", "params": {},
            "poll": {"poll_method": "fake.state", "map_from_response": {"surface_id": "surface_id"},
                "state_field": "state", "terminal_states": ["idle"], "interval_ms": 0}}});
        stored(&mut *self.mem.lock().unwrap(), run_of(RUN, content));
        self.start();
        answer(self.next("fake.spawn"), json!({"surface_id": 9}));
        self.next("fake.state")
    }
}

fn answer(cmd: IpcCommand, result: Value) {
    let id = cmd.request.id.clone().unwrap_or(Value::Null);
    cmd.response_tx
        .send(JsonRpcResponse::success(id, result))
        .expect("the runner waits for the answer");
}

/// 꺼지는 호스트가 실행하지 않은 요청에 하는 답.
fn refuse(cmd: IpcCommand) {
    let id = cmd.request.id.clone().unwrap_or(Value::Null);
    cmd.response_tx
        .send(JsonRpcResponse::host_shutting_down(id))
        .expect("the runner waits for the answer");
}

#[test]
fn a_poll_refused_by_a_host_going_off_is_asked_again_after_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::boot(dir.path());
    let held = host.polling();
    assert_eq!(
        host.svc.poll_host_shutdown(),
        RunnerStopObservation::Waiting
    );
    refuse(held);
    let ended = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
        host.svc.poll_host_shutdown() == RunnerStopObservation::Joined
    });
    assert!(ended, "the runner did not stop");
    let task = host.task();
    assert_eq!(task.state, TaskState::Running, "{:?}", task.result);
    drop(host);

    let host = Host::boot(dir.path());
    host.start();
    let again = host.next("fake.state");
    assert_eq!(again.request.params["surface_id"], 9);
    answer(again, json!({"state": "idle", "said": "done"}));
    let task = host.ended();
    assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.result);
    let output = task.result.and_then(|result| result.output);
    assert_eq!(output.expect("an output")["said"], "done");
}

/// 같은 답이라도 정지를 요청받지 않은 러너에는 조회의 실패다.
#[test]
fn the_same_refusal_without_a_stop_fails_the_task() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::boot(dir.path());
    refuse(host.polling());
    let state = host.ended().state;
    assert!(matches!(state, TaskState::Failed { .. }), "{state:?}");
}

#[test]
fn an_instruction_refused_by_a_host_going_off_is_sent_once_after_the_next_start() {
    tasty_test_support::namespace_owners::publish_fixture();
    let dir = tempfile::tempdir().unwrap();
    let host = Host::boot(dir.path());
    let content = json!({"command": {"kind": "agent", "provider": "claude",
        "session": {"kind": "existing", "surface_id": 7}, "instruction": "review"}});
    stored(&mut *host.mem.lock().unwrap(), run_of(RUN, content));
    host.start();
    answer(host.next("claude.state"), json!({"state": "idle"}));
    let tell = host.next("claude.tell");
    let message = tell.request.params["message"].clone();
    assert_eq!(
        host.svc.poll_host_shutdown(),
        RunnerStopObservation::Waiting
    );
    refuse(tell);
    let ended = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
        host.svc.poll_host_shutdown() == RunnerStopObservation::Joined
    });
    assert!(ended, "the runner did not stop");
    let task = host.task();
    assert_eq!(task.state, TaskState::Running, "{:?}", task.result);
    drop(host);

    let host = Host::boot(dir.path());
    host.start();
    answer(host.next("claude.state"), json!({"state": "idle"}));
    let tell = host.next("claude.tell");
    assert_eq!(tell.request.params["surface_id"], 7);
    assert_eq!(tell.request.params["message"], message);
    answer(tell, json!({"ok": true}));
    // 다시 보내지 않고 세션의 상태를 본다.
    answer(host.next("claude.state"), json!({"state": "exited"}));
    let state = host.ended().state;
    assert!(matches!(state, TaskState::Failed { .. }), "{state:?}");
}

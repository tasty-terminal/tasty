//! 꺼지는 호스트는 러너에 정지를 요청한 뒤에 큐의 요청을 거절한다. 거꾸로면 러너가 그 거절을 task의 실패로 읽는다.

use std::sync::{Arc, Mutex, mpsc};

use serde_json::json;
use tasty_ipc::protocol::JsonRpcRequest;
use tasty_task_runtime::TaskScope;

use crate::adapters::test::mock_ipc_server::MockIpcServer;
use crate::app::App;
use crate::ipc::server::IpcCommand;
use crate::ports::ipc_server::IpcServerPort;

/// 요청을 꺼낼 때마다 러너가 아직 도는 것으로 보이는지 적는 서버.
struct Watching {
    queue: MockIpcServer,
    scope: TaskScope,
    seen: Arc<Mutex<Vec<bool>>>,
}

impl IpcServerPort for Watching {
    fn try_recv(&self) -> Result<IpcCommand, mpsc::TryRecvError> {
        let command = self.queue.try_recv()?;
        let (running, _) = self.scope.host_runner_liveness();
        self.seen.lock().unwrap().push(running);
        Ok(command)
    }

    fn port(&self) -> u16 {
        self.queue.port()
    }

    fn command_sender(&self) -> mpsc::Sender<IpcCommand> {
        self.queue.command_sender()
    }
}

/// 러너가 도는 호스트의 큐에 요청 하나를 두고 끈다. 그 요청을 거절할 때 러너가 돌고 있었는지 본다.
pub(crate) fn refuses_after_the_stop_request(app: &mut App, turn_off: impl FnOnce(&mut App)) {
    let scope = app.services.tasks.host_scope();
    app.services
        .tasks
        .runner_registry()
        .set_workflow_workspace(1);
    assert!(app.services.tasks.host_runner_start(&scope));
    assert!(scope.host_runner_liveness().0, "the runner is on");
    let queue = MockIpcServer::new();
    let (answer, answered) = mpsc::sync_channel(1);
    let request = JsonRpcRequest {
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: None,
        jsonrpc: "2.0".into(),
        method: "fake.state".into(),
        id: Some(json!(1)),
        params: json!({}),
        session_token: None,
    };
    let queued = queue.tx_clone().send(IpcCommand::new(request, answer));
    queued.expect("queued");
    let seen = Arc::new(Mutex::new(Vec::new()));
    app.hub.ipc_server = Some(Box::new(Watching {
        queue,
        scope,
        seen: seen.clone(),
    }));
    turn_off(app);
    let refused = answered.try_recv().expect("an answer").error;
    assert_eq!(refused.expect("a refusal").code, -32000);
    assert_eq!(*seen.lock().unwrap(), [false]);
}

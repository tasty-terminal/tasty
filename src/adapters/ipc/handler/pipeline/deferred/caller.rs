//! 응답을 미룬 요청의 원 호출자가 아직 있는지.

use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use tasty_ipc::protocol::JsonRpcRequest;
use tasty_ipc::server::{IpcCommand, LifecycleHandle};

enum Caller {
    Ipc(LifecycleHandle),
    /// plugin 프로세스가 끝나면 사라진다.
    Plugin(Weak<()>),
}

/// 일을 맡은 스레드가 원 호출자를 보는 칸. 호출자는 핸들러가 돌아간 뒤에 붙는다.
#[derive(Clone, Default)]
pub(crate) struct CallerWatch {
    caller: Arc<OnceLock<Caller>>,
    /// 멱등 키 없이 대기 기한을 준 요청의 기한. 지난 뒤에는 답을 찾을 길이 없다. 키가 있으면 같은 키로 다시 묻는다.
    until: Option<Instant>,
}

impl CallerWatch {
    pub(crate) fn of(request: &JsonRpcRequest) -> Self {
        let bound = request.response_timeout_ms.filter(|ms| *ms > 0);
        Self {
            caller: Arc::default(),
            until: bound
                .filter(|_| request.idempotency_key.is_none())
                .and_then(|ms| Instant::now().checked_add(Duration::from_millis(ms))),
        }
    }

    pub(super) fn plugin(&self, plugin_id: &str, binding: Weak<()>) {
        self.set(Caller::Plugin(binding), plugin_id);
    }

    pub(crate) fn command(&self, command: &IpcCommand) {
        self.set(Caller::Ipc(command.lifecycle()), &command.request.method);
    }

    fn set(&self, caller: Caller, who: &str) {
        if self.caller.set(caller).is_err() {
            tracing::error!(who, "a deferred reply got its caller twice");
        }
    }

    /// 답을 받을 호출자가 떠났다.
    pub(crate) fn left(&self) -> bool {
        let gone = match self.caller.get() {
            Some(Caller::Ipc(lifecycle)) => lifecycle.caller_left(),
            Some(Caller::Plugin(binding)) => binding.strong_count() == 0,
            None => false,
        };
        gone || self.until.is_some_and(|until| Instant::now() >= until)
    }
}

impl super::Deferred {
    /// IPC 명령에 답할 응답이다. 그 연결을 보게 한다.
    pub(crate) fn asked_by(self, command: &IpcCommand) -> Self {
        if let Some(watch) = &self.watch {
            watch.command(command);
        }
        self
    }
}

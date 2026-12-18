//! The desktop IPC adapter retains its shared request queue.
use serde_json::Value;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Instant;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_ipc::terminal_read::ReadOutcome;
use tasty_remote::connection::ConnectionEpoch;
pub(crate) use tasty_remote::terminal_read::{Client, ReadError, Request, SessionView};
static CLIENT: LazyLock<Mutex<Client>> = LazyLock::new(|| Mutex::new(Client::default()));

pub(crate) fn client() -> MutexGuard<'static, Client> {
    CLIENT.lock().unwrap_or_else(|poisoned| {
        tracing::warn!("attach terminal read state was poisoned; keeping its entries");
        poisoned.into_inner()
    })
}

pub(crate) fn unavailable(workspace: u32) -> Option<ReadError> {
    client().unavailable(workspace)
}

pub(crate) fn start(workspace: u32, local: u32, request: Request, now: Instant) -> u64 {
    client().begin(workspace, local, request, now)
}

/// 받은 결과를 보관한다. `epoch` 은 결과가 도착한 연결 세대다.
pub(crate) fn receive(epoch: &ConnectionEpoch, request_id: u64, outcome: ReadOutcome) {
    client().receive(epoch, request_id, outcome);
}

/// 미룬 응답. 아직이면 None 이다. 상한을 넘으면 `remote_timeout` 으로 끝낸다.
pub(crate) fn reply(request_id: u64, id: Value, now: Instant) -> Option<JsonRpcResponse> {
    client()
        .take_reply(request_id, now)
        .map(|reply| match reply {
            Ok(result) => JsonRpcResponse::success(id, result),
            Err(e) => JsonRpcResponse::error_with_data(id, e.code, e.message, e.data),
        })
}

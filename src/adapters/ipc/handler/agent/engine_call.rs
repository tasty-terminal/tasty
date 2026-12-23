//! workflow 엔진과 task 쪽에 묻고 메인 루프를 막지 않고 답한다.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use serde_json::{Value, json};
use tasty_agent::AgentError;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_memory::MemoryStorage;
use tasty_workflow::Error;
use tasty_workflow_runtime::Done;

use super::{AGENT_WORKFLOW_REFUSED, agent_err_to_response};
use crate::app::services::AppServices;

const STOPPING: &str = "the workflow engine is stopping";

/// 답을 보내는 쪽. 보내거나 버리면 메인 루프를 깨운다.
pub(super) struct Answer<T> {
    tx: Option<Sender<T>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl<T> Answer<T> {
    pub(super) fn send(self, value: T) {
        if let Some(tx) = &self.tx
            && tx.send(value).is_err()
        {
            tracing::debug!("the caller of a workflow command left before it was answered");
        }
    }
}

impl<T> Drop for Answer<T> {
    fn drop(&mut self) {
        // 끊긴 것이 보인 뒤에 깨운다.
        self.tx = None;
        (self.wake)();
    }
}

fn answer<T>(core: &AppServices) -> (Answer<T>, Receiver<T>) {
    let (tx, rx) = channel();
    let answer = Answer {
        tx: Some(tx),
        wake: core.reply_wake(),
    };
    (answer, rx)
}

fn reply_when<T: Send + 'static>(
    core: &AppServices,
    id: Value,
    rx: Receiver<T>,
    respond: impl FnOnce(&AppServices, Value, T) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let reply_id = id.clone();
    core.reply_with_file(
        id,
        move || match rx.try_recv() {
            Ok(value) => Some(Some(value)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        },
        move |core, value| match value {
            Some(value) => respond(core, reply_id, value),
            None => JsonRpcResponse::internal_error(reply_id, STOPPING),
        },
    )
}

/// 엔진에 명령을 넣고 그 답 뒤에 응답한다.
pub(super) fn reply_engine<T: Send + 'static>(
    core: &AppServices,
    id: Value,
    command: impl FnOnce(Done<T>),
    respond: impl FnOnce(&AppServices, Value, Result<T, Error>) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let (answer, rx) = answer(core);
    command(Box::new(move |result| answer.send(result)));
    reply_when(core, id, rx, respond)
}

/// 파일이나 다른 스레드를 기다리는 일을 별도 스레드에서 하고 그 답 뒤에 응답한다.
pub(in crate::adapters::ipc::handler) fn reply_in_thread<T: Send + 'static>(
    core: &AppServices,
    id: Value,
    name: &str,
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
    respond: impl FnOnce(&AppServices, Value, T) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let (answer, rx) = answer(core);
    let spawned = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || answer.send(work()));
    if let Err(error) = spawned {
        let why = format!("could not start the {name} thread: {error}");
        return JsonRpcResponse::internal_error(id, why);
    }
    reply_when(core, id, rx, |core, id, result| match result {
        Ok(value) => respond(core, id, value),
        Err(error) => engine_err_to_response(core, id, error),
    })
}

/// 저장된 실행이나 task 실행을 읽지 못한 까닭.
pub(super) enum ReadError {
    Workflow(Error),
    Task(AgentError),
}

impl From<Error> for ReadError {
    fn from(e: Error) -> Self {
        Self::Workflow(e)
    }
}

impl From<AgentError> for ReadError {
    fn from(e: AgentError) -> Self {
        Self::Task(e)
    }
}

/// 저장소를 한 시점에서 읽고 응답한다.
pub(super) fn reply_read<T: Send + 'static>(
    core: &AppServices,
    id: Value,
    params: &Value,
    mut body: impl FnMut(&mut dyn MemoryStorage) -> Result<T, ReadError> + Send + 'static,
    respond: impl FnOnce(&AppServices, Value, T) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |mem| Ok(body(mem)),
        move |core, id, read| match read {
            Ok(Ok(value)) => respond(core, id, value),
            Ok(Err(ReadError::Workflow(error))) => engine_err_to_response(core, id, error),
            Ok(Err(ReadError::Task(error))) => agent_err_to_response(id, error),
            Err(error) => JsonRpcResponse::error(id, -32603, format!("memory: {error}")),
        },
    )
}

/// 찾은 실행이 지금 연 저장소에 없다. 이 호스트가 자기 저장소를 열지 못해 임시 저장소를 쓰면 원래의 기록을 보지
/// 못한 것이므로, 실행이 없다고 하지 않고 지금 답하지 못한다고 한다.
pub(super) fn not_seen(core: &AppServices, id: &Value) -> Result<(), JsonRpcResponse> {
    let Some(cause) = core.tasks.store_fallback() else {
        return Ok(());
    };
    Err(JsonRpcResponse::error_with_data(
        id.clone(),
        -32603,
        "this host could not open its memory store, so whether it has that workflow run is not known"
            .to_string(),
        json!({"store_durable": false, "cause": cause}),
    ))
}

/// 정의 오류에는 정의 안의 위치를, 거절에는 사유를 싣는다. 명령이 가리킨 실행과 자리를 알면
/// [`refused_at`] 을 쓴다.
fn engine_err_to_response(core: &AppServices, id: Value, error: Error) -> JsonRpcResponse {
    if matches!(error, Error::RunNotFound(_))
        && let Err(unknown) = not_seen(core, &id)
    {
        return unknown;
    }
    let message = error.to_string();
    let (reason, run_id, slot) = match error {
        Error::Definition(e) => {
            let data = json!({"location": e.location});
            return JsonRpcResponse::error_with_data(id, -32602, message, data);
        }
        Error::Store(_) | Error::Tasks(_) | Error::Unreadable(_) => {
            return JsonRpcResponse::error(id, -32603, message);
        }
        Error::Refused { reason, .. } => (json!(reason), None, None),
        Error::RunNotFound(run) => (json!("run_not_found"), Some(run), None),
        Error::SlotNotFound { run_id, slot_id } => {
            (json!("slot_not_found"), Some(run_id), Some(slot_id))
        }
    };
    let data = json!({"reason": reason, "run_id": run_id, "slot": slot});
    JsonRpcResponse::error_with_data(id, AGENT_WORKFLOW_REFUSED, message, data)
}

/// 명령이 가리킨 실행과 자리를 거절에 싣는다.
pub(super) fn refused_at(
    core: &AppServices,
    id: Value,
    error: Error,
    run_id: &str,
    slot: Option<&str>,
) -> JsonRpcResponse {
    let mut resp = engine_err_to_response(core, id, error);
    if let Some(data) = resp.error.as_mut().and_then(|e| e.data.as_mut())
        && data.get("reason").is_some()
    {
        data["run_id"] = json!(run_id);
        data["slot"] = json!(slot);
    }
    resp
}

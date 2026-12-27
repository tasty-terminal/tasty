//! handshake v2 요청 채널(`purpose = request`). 허용한 메서드만 IPC 명령 큐로 주 스레드에 보내고,
//! 나머지 메서드는 큐에 넣지 않고 `-32601` 로 답한다.
//!
//! 큐에 넣은 요청의 호출자 문맥은 포워딩 포트의 일반 JSON-RPC 와 같은 `Local` 이다. 연결 경계는 SSH 와 handshake(레코드
//! 토큰·기기 서명)이고 별도 권한 검사는 없다(docs/features/remote-attach/index.md "원격 요청 채널").
//! 요청은 이 모듈이 공개 필드로 새로 만든다. 원격이 보낸 것은 `method` 와 `params` 뿐이라 원격이 세션
//! 토큰 같은 봉투 필드를 실을 길이 없다. 예외는 `workspace.create` 의 `params.idempotency_key` 하나다. 이
//! 모듈이 떼어 기기별 접두를 붙인 뒤 봉투의 멱등 키로 옮긴다.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_ipc::remote_link::{PeerInfo, RequestHandler, RequestServer};

use super::response_wait::{self, Waited};
use super::{CommandQueue, EnqueueRefused, TcpIpcServer};
use crate::ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use crate::ipc::server::IpcWaker;

/// 요청 채널에서 받는 메서드. 넣는 메서드는 `Local` 권한으로 돈다.
pub(super) const ALLOWED_METHODS: &[&str] = &["workspace.overview", "workspace.create"];

/// 허용하지 않은 메서드의 오류 문구. 이름을 싣지 않는다. 이름을 실으면 긴 이름의 오류 응답이 한 프레임을
/// 넘어 라이브러리가 `net.response_too_large` 로 바꾸므로 정수 코드 계약이 깨진다.
pub(super) const NOT_ON_THIS_CHANNEL: &str = "Method not found on the request channel";

fn validate_options(request: &JsonRpcRequest) -> Result<(), Value> {
    if request.method == "workspace.create"
        && !request.params.as_object().is_some_and(|obj| {
            obj.iter().all(|(key, value)| match key.as_str() {
                "name" | "cwd" => value.is_string(),
                "inherit_cwd" => {
                    value == "none"
                        || value.as_object().is_some_and(|source| {
                            source.len() == 1
                                && source
                                    .get("surface")
                                    .and_then(Value::as_u64)
                                    .is_some_and(|id| u32::try_from(id).is_ok())
                        })
                }
                _ => false,
            })
        })
    {
        return Err(error_value(-32602, "Invalid workspace creation options"));
    }
    Ok(())
}

/// `workspace.create` 의 `params` 에서 멱등 키를 떼어 봉투에 실을 키로 바꾼다. 요청 채널의 호출자는 모두 `Local`
/// 범위를 함께 쓰므로 보낸 기기를 접두로 붙여 다른 기기나 로컬 호출자의 키와 겹치지 않게 한다. 접두가 붙으면
/// 빈 키도 비어 보이지 않으므로 빈 키는 여기서 거절한다. 길이 상한은 라우팅 전의 봉투 검사가 본다.
fn take_create_key(device: &str, params: &mut Value) -> Result<Option<String>, Value> {
    let Some(key) = params
        .as_object_mut()
        .and_then(|options| options.remove("idempotency_key"))
    else {
        return Ok(None);
    };
    match key.as_str() {
        Some(key) if !key.is_empty() => Ok(Some(format!("request-channel:{device}:{key}"))),
        _ => Err(error_value(
            -32602,
            "idempotency_key must be a non-empty string",
        )),
    }
}

impl TcpIpcServer {
    /// 받아들인 요청 채널. 상대가 닫거나 읽기 제한을 넘길 때까지 이 연결 스레드에서 요청을 하나씩 답한다.
    /// 응답 기한은 이 연결의 읽기 제한(`read_timeout`)이다.
    pub(super) fn run_request_channel(
        server: RequestServer,
        queue: &CommandQueue,
        waker: &Option<IpcWaker>,
        read_timeout: Duration,
        peer: Option<std::net::SocketAddr>,
    ) {
        let handler = RemoteRequests::new(queue, waker, read_timeout);
        match server.serve(&handler) {
            Ok(()) => tracing::debug!("request channel from {peer:?} closed by the peer"),
            Err(error) => tracing::info!(%error, "request channel from {peer:?} ended"),
        }
    }
}

/// 요청 채널 하나의 처리기.
pub(super) struct RemoteRequests<'a> {
    queue: &'a CommandQueue,
    waker: &'a Option<IpcWaker>,
    bound: Duration,
    next_id: AtomicU64,
}

impl<'a> RemoteRequests<'a> {
    pub(super) fn new(
        queue: &'a CommandQueue,
        waker: &'a Option<IpcWaker>,
        bound: Duration,
    ) -> Self {
        Self {
            queue,
            waker,
            bound,
            next_id: AtomicU64::new(1),
        }
    }

    /// `device` 가 보낸 요청 하나의 답. 허용하지 않은 메서드는 큐에 넣지 않는다.
    pub(super) fn call(
        &self,
        device: &str,
        method: &str,
        mut params: Value,
    ) -> Result<Value, Value> {
        if !ALLOWED_METHODS.contains(&method) {
            return Err(error_value(
                tasty_ipc::protocol::METHOD_NOT_FOUND,
                NOT_ON_THIS_CHANNEL,
            ));
        }
        let key = if method == "workspace.create" {
            take_create_key(device, &mut params)?
        } else {
            None
        };
        self.enqueue(method, params, key)
    }

    /// 메서드 하나를 IPC 명령 큐에 넣고 답을 기다린다. 부르는 쪽이 받는 메서드를 이미 가렸다.
    fn enqueue(&self, method: &str, params: Value, key: Option<String>) -> Result<Value, Value> {
        let id = Value::from(self.next_id.fetch_add(1, Ordering::Relaxed));
        let request = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: method.to_string(),
            params,
            id: Some(id.clone()),
            session_token: None,
            caller_agent_id: None,
            response_timeout_ms: Some(u64::try_from(self.bound.as_millis()).unwrap_or(u64::MAX)),
            idempotency_key: key,
        };
        validate_options(&request)?;
        answer(self.dispatch(request, id))
    }

    /// 허용한 메서드를 큐에 넣고 기한까지 응답을 기다린다.
    fn dispatch(&self, request: JsonRpcRequest, id: Value) -> JsonRpcResponse {
        let wire_bytes = serde_json::to_string(&request).map_or(0, |line| line.len());
        // 주 스레드는 명령을 만든 시각부터 기한을 잰다. 그보다 앞서 잰 이 마감은 호스트 마감보다 늦지 않다.
        let deadline = Instant::now() + self.bound;
        let (resp_rx, lifecycle) =
            match TcpIpcServer::enqueue_request(request, wire_bytes, self.queue, self.waker) {
                Ok(queued) => queued,
                Err(EnqueueRefused::QueueFull(reason)) => {
                    return JsonRpcResponse::error(
                        id,
                        crate::ipc::protocol::ERR_COMMAND_QUEUE_FULL,
                        format!("{reason} — nothing ran; retry it as is after a pause"),
                    );
                }
                Err(EnqueueRefused::MainGone) => {
                    return crate::ipc::handler::pipeline::gate::shutting_down(id);
                }
            };
        let response = match response_wait::wait_until(&resp_rx, deadline) {
            Waited::Answer(response) => response,
            Waited::Expired => match lifecycle.withdraw() {
                tasty_ipc::server::Withdraw::NotRun => {
                    tasty_ipc::server::expired_before_run_response(id, self.bound)
                }
                tasty_ipc::server::Withdraw::Started => {
                    TcpIpcServer::wait_expired_response(id, self.bound, None)
                }
            },
            // 주 스레드가 답 없이 명령을 놓았다. 종료 중일 때다. 꺼내 실행한 뒤에 놓았을 수 있어
            // 실행하지 않았다는 표시를 붙이지 않는다.
            Waited::SenderDropped | Waited::PeerClosed => {
                JsonRpcResponse::error(id, -32000, "host is shutting down")
            }
        };
        lifecycle.record_answer(&response);
        response
    }
}

impl RequestHandler for RemoteRequests<'_> {
    fn handle(&self, peer: &PeerInfo, method: &str, params: Value) -> Result<Value, Value> {
        // 노드 사이의 요청은 주 스레드의 명령 큐를 거치지 않고 이 연결 스레드에서 답한다. 다른 머신에 접속해
        // 기다리는 일이 있어서다. 넘겨받은 요청의 마지막 노드로서 처리하는 이 프로그램의 메서드만 큐에 넣는다.
        if method.starts_with("network.")
            && let Some(network) = crate::network_nodes::serving()
        {
            let sender = peer.device_id().to_string();
            return network.answer(&sender, method, params, &|method, params, key| {
                // 네트워크 노드 서비스가 넘기는 메서드는 그쪽의 허용 목록에 든 것뿐이다.
                self.enqueue(method, params, key)
            });
        }
        self.call(&peer.device_id().to_string(), method, params)
    }
}

/// JSON-RPC 응답을 요청 채널의 답으로 옮긴다. `error` 는 `{code, message, data?}` 그대로다.
fn answer(response: JsonRpcResponse) -> Result<Value, Value> {
    match (response.result, response.error) {
        (Some(result), None) => Ok(result),
        (None, Some(error)) => Err(serde_json::to_value(error).unwrap_or_else(|_| {
            error_value(INTERNAL_ERROR, "the host error could not be encoded")
        })),
        _ => Err(error_value(
            INTERNAL_ERROR,
            "the host answer had neither or both of result and error",
        )),
    }
}

/// JSON-RPC 2.0 "Internal error".
const INTERNAL_ERROR: i32 = -32603;

fn error_value(code: i32, message: &str) -> Value {
    serde_json::json!({ "code": code, "message": message })
}

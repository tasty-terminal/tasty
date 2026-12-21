//! `agent budget-reserve`: 예약을 세우고, `--wait` 면 승인될 때까지 heartbeat 를 보내며 기다린다.
//!
//! 등록 요청은 실행마다 한 번 만든 멱등 키(`request_key` 와 같다)를 싣는다. 전송이 실패했거나 응답
//! 기한이 지나 결과를 모르면 다시 연결해 같은 키로 다시 보내, 호스트가 같은 예약을 돌려준다. 이
//! 명령의 연결에는 소켓 읽기 기한을 걸어, 연결이 열린 채 응답이 오지 않아도 결과 불명으로 본다.
//!
//! `--wait` 의 첫 줄은 예약 응답, 승인되면 둘째 줄로 승인된 항목을 출력한다. 장부에 넣을 수 없는
//! 요청(`no_candidate`)은 종료 코드 1이다. 기다리는 사이 예산이 줄어 `no_candidate` 가 되면 자기
//! 예약을 반환하고 등록 때와 같은 응답과 종료 코드로 끝난다. heartbeat 응답을 받지 못하면 다시
//! 연결해 받은 id 로 계속 묻는다. 대기 중 이 명령이 끝나면 heartbeat 가 끊겨 호스트가 대기 항목을
//! 지운다.

use std::net::TcpStream;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Value, json};
use tasty_ipc::client::{
    IpcConnection, JsonRpcCallError, KeyOutsideContract, UnsupportedCapability,
};
use tasty_ipc::protocol::{ERR_RESPONSE_TIMEOUT_OUTCOME_UNKNOWN, JsonRpcRequest};

use crate::dispatch::{ClientCommand, ClientCtx};
use crate::out::outln;

/// 호스트의 대기 heartbeat 시한(30초)보다 충분히 짧다.
const HEARTBEAT: Duration = Duration::from_secs(5);

/// 호스트의 대기 heartbeat 시한. 이만큼 묻지 못하면 호스트가 대기 항목을 이미 지웠다.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(30);

/// 이 명령의 연결에 거는 소켓 읽기 기한. 지나면 그 응답을 결과 불명으로 보고 연결을 버린다. 다시
/// 묻고도 호스트의 heartbeat 시한(30초) 안에 들도록 그보다 짧다.
const READ_DEADLINE: Duration = Duration::from_secs(10);

/// 결과를 모르는 등록을 같은 키로 다시 보내는 횟수(첫 전송 포함).
const REGISTER_ATTEMPTS: u32 = 5;

pub struct BudgetReserveWait {
    pub request: JsonRpcRequest,
}

impl ClientCommand for BudgetReserveWait {
    fn run(self: Box<Self>, ctx: &ClientCtx<'_>) -> Result<()> {
        let port = crate::port_file::read_port(ctx.port_file)?;
        let connect = move || -> Result<TcpStream> {
            TcpStream::connect(("127.0.0.1", port)).map_err(|e| {
                anyhow::anyhow!(
                    "{}",
                    tasty_i18n::t_fmt2(
                        "cli.request.connect_failed",
                        &port.to_string(),
                        &e.to_string()
                    )
                )
            })
        };
        let wait = self
            .request
            .params
            .get("wait")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let emit = |view: &Value| -> Result<()> {
            let text = if wait {
                serde_json::to_string(view)
            } else {
                serde_json::to_string_pretty(view)
            };
            outln!("{}", text.unwrap_or_default())
        };
        match follow(connect, &self.request, Pace::default(), emit, |stream| {
            IpcConnection::local(
                stream,
                crate::port_file::read_matching_record(ctx.port_file)?,
            )
        }) {
            Ok(true) => Ok(()),
            Ok(false) => std::process::exit(1),
            Err(e) => crate::rpc_error::exit_with(&e),
        }
    }
}

/// 다시 보내기·묻기 간격과 읽기 기한. 시험이 줄인다.
#[derive(Clone, Copy)]
struct Pace {
    heartbeat: Duration,
    heartbeat_timeout: Duration,
    retry: Duration,
    read_deadline: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            heartbeat: HEARTBEAT,
            heartbeat_timeout: HEARTBEAT_TIMEOUT,
            retry: Duration::from_secs(1),
            read_deadline: READ_DEADLINE,
        }
    }
}

/// 등록하고 `wait` 면 승인될 때까지 따라간다. 출력할 응답마다 `emit` 을 부른다. 승인됐거나 기다리지
/// 않는 등록이 받아졌으면 `true`, 장부에 넣을 수 없었으면 `false` 다.
fn follow(
    mut connect: impl FnMut() -> Result<TcpStream>,
    request: &JsonRpcRequest,
    pace: Pace,
    mut emit: impl FnMut(&Value) -> Result<()>,
    authenticate: impl Fn(TcpStream) -> Result<IpcConnection>,
) -> Result<bool> {
    // 공용 client 는 읽기 기한을 두지 않는다. 이 명령이 여는 연결에만 건다.
    let mut connect = || -> Result<IpcConnection> {
        let stream = connect()?;
        stream.set_read_timeout(Some(pace.read_deadline))?;
        authenticate(stream)
    };
    let key = registration_key(request);
    let (mut conn, first) = register(&mut connect, request, &key, pace)?;
    emit(&first)?;
    let wait = request
        .params
        .get("wait")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !wait {
        return Ok(true);
    }
    let Some(rid) = waiting_id(&first) else {
        return Ok(state(&first) == Some("granted"));
    };
    let poll = heartbeat_request(request, &rid);
    let mut answered_at = Instant::now();
    loop {
        tasty_utils::time::sleep(pace.heartbeat);
        let sent = match conn.as_mut() {
            Some(c) => c.send(&poll),
            None => connect().and_then(|mut c| {
                let out = c.send(&poll);
                conn = Some(c);
                out
            }),
        };
        let view = match sent {
            Ok(view) => view,
            Err(e) if e.downcast_ref::<JsonRpcCallError>().is_some() => return Err(e),
            // 응답을 받지 못했다(연결 끊김·읽기 기한 초과). 다시 연결해 같은 id 로 묻는다. 호스트의
            // 시한을 넘기면 끝낸다.
            Err(e) => {
                conn = None;
                if answered_at.elapsed() >= pace.heartbeat_timeout {
                    return Err(e);
                }
                continue;
            }
        };
        answered_at = Instant::now();
        if no_candidate(&view) {
            // 기다리는 사이 예산이 줄어 이 요청은 승인될 수 없다. 등록 때와 같이 끝낸다.
            release(conn.as_mut(), &mut connect, request, &rid);
            emit(&no_candidate_response())?;
            return Ok(false);
        }
        if state(&view) != Some("waiting") {
            emit(&view)?;
            return Ok(state(&view) == Some("granted"));
        }
    }
}

/// 등록의 멱등 키. 실행마다 한 번 만든 `request_key` 를 그대로 쓴다.
fn registration_key(request: &JsonRpcRequest) -> String {
    request
        .params
        .get("request_key")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("cli-{}", std::process::id()))
}

/// 결과를 모르는 실패(전송 실패·응답 기한 초과·같은 키의 앞 요청이 아직 처리 중)인가.
fn outcome_unknown(e: &anyhow::Error) -> bool {
    if e.downcast_ref::<UnsupportedCapability>().is_some()
        || e.downcast_ref::<KeyOutsideContract>().is_some()
    {
        return false;
    }
    match e.downcast_ref::<JsonRpcCallError>() {
        Some(call) => call.code == ERR_RESPONSE_TIMEOUT_OUTCOME_UNKNOWN,
        None => true,
    }
}

/// 등록 요청을 같은 키로 보낸다. 결과를 모르면 다시 연결해 다시 보낸다. 쓴 연결은 끊겼으면 없다.
fn register(
    connect: &mut impl FnMut() -> Result<IpcConnection>,
    request: &JsonRpcRequest,
    key: &str,
    pace: Pace,
) -> Result<(Option<IpcConnection>, Value)> {
    let mut last = None;
    for attempt in 0..REGISTER_ATTEMPTS {
        if attempt > 0 {
            tasty_utils::time::sleep(pace.retry);
        }
        let mut conn = match connect() {
            Ok(c) => c,
            Err(e) if attempt == 0 => return Err(e),
            Err(e) => {
                last = Some(e);
                continue;
            }
        };
        match conn.send_idempotent(request, key) {
            Ok(value) => return Ok((Some(conn), value)),
            Err(e) if outcome_unknown(&e) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.expect("at least one attempt"))
}

/// 자기 예약을 반환한다. 반환하지 못해도 heartbeat 가 끊기면 호스트가 대기 항목을 지운다.
fn release(
    conn: Option<&mut IpcConnection>,
    connect: &mut impl FnMut() -> Result<IpcConnection>,
    request: &JsonRpcRequest,
    rid: &str,
) {
    let mut req = request.clone();
    req.method = "agent.budget_release".into();
    req.params = json!({ "id": rid });
    req.idempotency_key = None;
    let sent = match conn {
        Some(c) => c.send(&req),
        None => connect().and_then(|mut c| c.send(&req)),
    };
    if let Err(e) = sent {
        crate::out::errln!("{}", crate::rpc_error::render(&e));
    }
}

fn state(view: &Value) -> Option<&str> {
    view.get("state").and_then(Value::as_str)
}

/// 판정 사유에 `no_candidate` 가 있다(예산 전체보다 큰 요청).
fn no_candidate(view: &Value) -> bool {
    view.get("reasons")
        .and_then(Value::as_array)
        .is_some_and(|r| {
            r.iter()
                .any(|x| x.get("reason").and_then(Value::as_str) == Some("no_candidate"))
        })
}

/// 등록 때 호스트가 돌려주는 것과 같은 `no_candidate` 응답.
fn no_candidate_response() -> Value {
    json!({"state": "no_candidate", "reasons": [{"reason": "no_candidate"}]})
}

/// 대기 중인 예약의 id. 승인됐거나 장부에 서지 못했으면 없다.
fn waiting_id(view: &Value) -> Option<String> {
    (state(view) == Some("waiting"))
        .then(|| view.get("id").and_then(Value::as_str).map(str::to_string))
        .flatten()
}

/// heartbeat 조회. 원 요청의 세션 토큰·에이전트 ID를 그대로 싣는다.
fn heartbeat_request(request: &JsonRpcRequest, rid: &str) -> JsonRpcRequest {
    let mut poll = request.clone();
    poll.method = "agent.budget_get".into();
    poll.params = json!({ "id": rid, "heartbeat": true });
    poll.idempotency_key = None;
    poll
}

#[cfg(test)]
#[path = "tests/budget_wait_tests.rs"]
mod tests;

//! 원격 workspace.create를 호출한다. 로컬 상태를 바꾸지 않으며 원격 생성은 Agent 요청으로 처리된다.
//! 블로킹 I/O이므로 CLI 또는 호스트 워커에서 호출한다.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tasty_ipc::remote_link::{RequestClient, RequestError};

use crate::browse::PROBE_TIMEOUT;
use crate::ssh::SshTarget;

/// 첫 답을 [`PROBE_TIMEOUT`]까지 기다린 뒤 같은 키로 다시 물어 기다리는 시간. 둘을 합치면 원격의 기본 응답
/// 기한(`heartbeat_timeout_secs` 30초)과 같다.
pub const CREATE_REASK_TIMEOUT: Duration = Duration::from_secs(25);
/// 만들기를 보낼 요청 채널의 읽기·쓰기 제한. 답을 기다리는 동안 원격이 보내는 것은 5초 간격의 Ping뿐이라, 제한이
/// [`PROBE_TIMEOUT`]이면 다시 묻기 전에 채널이 끊길 수 있다.
pub const CREATE_LINK_TIMEOUT: Duration = PROBE_TIMEOUT.saturating_add(CREATE_REASK_TIMEOUT);

/// 멱등 키를 모르는 판(0.18.0 이하)이 모르는 인자를 큐에 넣기 전에 거절하는 문구. 이미 나간 판의 문구라 지금
/// 서버의 문구가 바뀌어도 고치지 않는다.
const UNKNOWN_OPTION: &str = "Invalid workspace creation options";

/// 원격 생성 응답에서 추린 workspace 식별 정보.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CreatedRemoteWorkspace {
    pub id: u32,
    pub name: String,
    pub index: u32,
    /// 생성과 함께 만들어진 첫 surface id (원격 기준).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<u32>,
}

/// 인증된 채널에 `workspace.create`를 보낸다. 답이 늦으면 같은 멱등 키로 한 번 더 물어 처음 요청의 결과를 받으므로
/// workspace는 하나만 생긴다. 채널은 [`CREATE_LINK_TIMEOUT`]으로 연 것이어야 한다.
pub fn send_create(client: &RequestClient, params: Value) -> Result<Value, RequestError> {
    send_with(params, |params, timeout| {
        client.call("workspace.create", params, timeout)
    })
}

fn send_with(
    params: Value,
    mut send: impl FnMut(Value, Duration) -> Result<Value, RequestError>,
) -> Result<Value, RequestError> {
    let mut keyed = params.clone();
    if let Some(options) = keyed.as_object_mut() {
        options.insert("idempotency_key".to_owned(), Value::from(new_key()));
    }
    let mut answer = send(keyed.clone(), PROBE_TIMEOUT);
    if matches!(answer, Err(RequestError::TimedOut)) {
        answer = send(keyed, CREATE_REASK_TIMEOUT);
    }
    // 키를 모르는 원격은 키가 든 요청을 실행하지 않았다. 키 없이는 다시 물을 수 없으므로 한 번만 보낸다.
    if matches!(&answer, Err(RequestError::Remote(error)) if refuses_the_key(error)) {
        answer = send(params, PROBE_TIMEOUT);
    }
    answer
}

fn refuses_the_key(error: &Value) -> bool {
    error["code"] == -32602 && error["message"] == UNKNOWN_OPTION
}

/// 호출마다 다른 멱등 키(hex 32자).
fn new_key() -> String {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let now =
        tasty_utils::time::duration_since(tasty_utils::time::now_system(), std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
    let seed = format!(
        "{}:{}:{now}:{}",
        tasty_ipc::instance::instance_id(),
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed),
    );
    Sha256::digest(seed)
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// [`send_create`]로 만들고 응답에서 식별 정보를 추린다.
pub fn create_on(
    client: &RequestClient,
    name: Option<&str>,
    cwd: Option<&str>,
) -> Result<CreatedRemoteWorkspace> {
    create_with(name, cwd, |params| Ok(send_create(client, params)?))
}

fn create_with(
    name: Option<&str>,
    cwd: Option<&str>,
    send: impl FnOnce(serde_json::Value) -> Result<serde_json::Value>,
) -> Result<CreatedRemoteWorkspace> {
    let mut params = serde_json::Map::new();
    if let Some(n) = name {
        params.insert("name".to_string(), serde_json::Value::from(n));
    }
    if let Some(c) = cwd {
        params.insert("cwd".to_string(), serde_json::Value::from(c));
    }
    let resp = send(serde_json::Value::Object(params)).context("원격 workspace.create 실패")?;
    let created: tasty_ipc::stream::rpc::WorkspaceCreated = serde_json::from_value(resp)
        .context("원격 workspace.create 응답에 올바른 id가 없습니다")?;
    Ok(CreatedRemoteWorkspace {
        id: created.id,
        name: created.name,
        index: created.index.try_into()?,
        surface_id: created.surface_id,
    })
}

/// 접속 후 workspace를 만들고 터널을 닫는 CLI 내부용 경로.
/// 이어서 붙는 호출자는 create_on으로 같은 연결의 인스턴스를 고정한다.
#[doc(hidden)]
pub fn create(
    target: &SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
    name: Option<&str>,
    cwd: Option<&str>,
) -> Result<CreatedRemoteWorkspace> {
    let mut endpoint = crate::transport::AttachWay::resolve(
        target.clone(),
        remote_tasty,
        port_mode,
        port_file.map(str::to_owned),
    )?
    .deferred();
    create_on(&endpoint.request_client(CREATE_LINK_TIMEOUT)?, name, cwd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer() -> serde_json::Value {
        json!({
            "id": 7,
            "name": "build",
            "subtitle": "",
            "description": "",
            "index": 2,
            "surface_id": 31,
            "category": 0,
        })
    }

    /// 이름과 cwd는 같은 이름의 키로 가고, 응답의 네 값이 그대로 돌아온다.
    #[test]
    fn a_name_and_cwd_are_sent_and_the_answer_becomes_the_four_values() {
        let mut sent = None;
        let created = create_with(Some("build"), Some("/srv/work"), |params| {
            sent = Some(params);
            Ok(answer())
        })
        .unwrap();
        assert_eq!(sent, Some(json!({ "name": "build", "cwd": "/srv/work" })));
        assert_eq!(
            (
                created.id,
                created.name.as_str(),
                created.index,
                created.surface_id
            ),
            (7, "build", 2, Some(31))
        );
    }

    /// 이름과 cwd가 없으면 두 키를 보내지 않는다.
    #[test]
    fn a_missing_name_and_cwd_send_neither_key() {
        let mut sent = None;
        create_with(None, None, |params| {
            sent = Some(params);
            Ok(answer())
        })
        .unwrap();
        assert_eq!(sent, Some(json!({})));
    }

    /// `answers`를 차례로 돌려주며 만들기를 보내고, 보낸 것과 결과를 돌려준다.
    fn exchange(
        answers: Vec<Result<Value, RequestError>>,
    ) -> (Vec<(Value, Duration)>, Result<Value, RequestError>) {
        let mut answers = answers.into_iter();
        let mut sent = Vec::new();
        let result = send_with(json!({ "name": "build" }), |params, timeout| {
            sent.push((params, timeout));
            answers.next().expect("one more request than expected")
        });
        assert!(answers.next().is_none(), "an answer was not asked for");
        (sent, result)
    }

    /// 보낸 `params`에서 키를 떼고, 나머지가 원래 인자와 같은지 본다.
    fn key_of(params: &Value) -> String {
        let mut rest = params.clone();
        let key = rest.as_object_mut().unwrap().remove("idempotency_key");
        assert_eq!(rest, json!({ "name": "build" }));
        key.expect("a key").as_str().expect("a string").to_owned()
    }

    /// 첫 답이 오면 한 번만 보낸다. 키는 비어 있지 않고 만들 때마다 다르다.
    #[test]
    fn an_answered_create_is_sent_once_with_a_key_of_its_own() {
        let keys = [(); 2].map(|()| {
            let (sent, result) = exchange(vec![Ok(answer())]);
            assert_eq!(result.unwrap(), answer());
            assert_eq!((sent.len(), sent[0].1), (1, PROBE_TIMEOUT));
            key_of(&sent[0].0)
        });
        assert_eq!(keys[0].len(), 32);
        assert_ne!(keys[0], keys[1]);
    }

    /// 답이 늦으면 같은 요청을 한 번 더 보내고 그 답이 결과다. 그 답도 늦으면 시간 초과로 끝난다.
    #[test]
    fn a_late_answer_is_asked_for_once_more_with_the_same_key() {
        let (sent, result) = exchange(vec![Err(RequestError::TimedOut), Ok(answer())]);
        assert_eq!(result.unwrap(), answer());
        assert!(!key_of(&sent[0].0).is_empty());
        assert_eq!(sent[0].0, sent[1].0);
        assert_eq!(
            (sent[0].1, sent[1].1),
            (PROBE_TIMEOUT, CREATE_REASK_TIMEOUT)
        );

        let (_, result) = exchange(vec![
            Err(RequestError::TimedOut),
            Err(RequestError::TimedOut),
        ]);
        assert!(matches!(result, Err(RequestError::TimedOut)));
    }

    fn refusal(code: i32, message: &str) -> Result<Value, RequestError> {
        Err(RequestError::Remote(
            json!({ "code": code, "message": message }),
        ))
    }

    /// 키를 모르는 원격에는 키 없이 한 번만 더 보낸다. 그 답이 늦어도 다시 묻지 않는다.
    #[test]
    fn a_peer_that_does_not_know_the_key_gets_one_request_without_it() {
        for last in [Ok(answer()), Err(RequestError::TimedOut)] {
            let answered = last.is_ok();
            let (sent, result) = exchange(vec![refusal(-32602, UNKNOWN_OPTION), last]);
            assert_eq!(result.is_ok(), answered);
            assert_eq!(sent[1], (json!({ "name": "build" }), PROBE_TIMEOUT));
        }
    }

    /// 그 밖의 오류는 다시 보내지 않는다.
    #[test]
    fn other_errors_are_not_sent_again() {
        for refused in [
            refusal(-32602, "cwd does not exist"),
            refusal(-32061, UNKNOWN_OPTION),
            Err(RequestError::Protocol("broken")),
        ] {
            let (sent, result) = exchange(vec![refused]);
            assert!(result.is_err());
            assert_eq!(sent.len(), 1);
        }
    }
}

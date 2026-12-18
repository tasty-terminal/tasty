//! `agent task-await-input --wait`: 대기를 열고 닫힐 때까지 그 상태를 읽는다.
//!
//! 선언은 같은 내용으로 다시 보내도 같은 대기를 돌려주므로, 선언 뒤의 읽기는 늘 writer 순서의
//! 지금 레코드를 본다. 선언 직후 이미 닫힌 대기도 첫 읽기에서 바로 끝난다. 답으로 닫히면 답을
//! 표준 출력에 한 줄 JSON 으로 쓰고 0 으로 끝난다. 답 없이 닫혔거나(취소·기한 초과·회차 종결)
//! 대기를 더 찾을 수 없으면 이유를 표준 오류에 쓰고 [`CLOSED_EXIT_CODE`] 로 끝난다. 연결이
//! 끊기면 기다림만 끝나고 대기는 남는다.

use std::net::TcpStream;
use std::time::Duration;

use anyhow::Result;
use serde_json::{Value, json};
use tasty_ipc::client::IpcConnection;
use tasty_ipc::protocol::JsonRpcRequest;

use crate::dispatch::{ClientCommand, ClientCtx};
use crate::out::{errln, outln};

const POLL: Duration = Duration::from_millis(500);

/// 대기가 답 없이 닫혔을 때의 종료 코드. 통신·인자 오류의 1, 사용법 오류의 2 와 구별한다.
pub const CLOSED_EXIT_CODE: i32 = 3;

pub struct InputWait {
    pub request: JsonRpcRequest,
}

/// 기다림이 끝난 모양.
#[derive(Debug, PartialEq)]
enum Ended {
    Answered(Value),
    /// 답 없이 닫혔다. 값은 닫힌 이유다.
    Closed(String),
}

impl ClientCommand for InputWait {
    fn run(self: Box<Self>, ctx: &ClientCtx<'_>) -> Result<()> {
        let port = crate::port_file::read_port(ctx.port_file)?;
        let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| {
            anyhow::anyhow!(
                "{}",
                tasty_i18n::t_fmt2(
                    "cli.request.connect_failed",
                    &port.to_string(),
                    &e.to_string()
                )
            )
        })?;
        let mut conn = IpcConnection::local(
            stream,
            crate::port_file::read_matching_record(ctx.port_file)?,
        )?;
        let ended = follow(&self.request, |request| conn.send(request), POLL)
            .unwrap_or_else(|e| crate::rpc_error::exit_with(&e));
        match ended {
            Ended::Answered(answer) => {
                outln!("{}", serde_json::to_string(&answer).unwrap_or_default())
            }
            Ended::Closed(reason) => {
                errln!("input wait closed without an answer: {reason}");
                std::process::exit(CLOSED_EXIT_CODE);
            }
        }
    }
}

/// 선언하고 대기가 닫힐 때까지 상태를 읽는다.
fn follow(
    declare: &JsonRpcRequest,
    mut send: impl FnMut(&JsonRpcRequest) -> Result<Value>,
    poll: Duration,
) -> Result<Ended> {
    let opened = send(declare)?;
    let mut state = declare.clone();
    state.method = "agent.task_input_state".into();
    state.idempotency_key = None;
    state.params = json!({
        "workspace_id": opened.get("workspace_id"),
        "id": opened.get("id"),
        "wait_id": opened.get("wait_id"),
    });
    loop {
        let view = send(&state)?;
        match view.get("status").and_then(Value::as_str) {
            Some("open") => tasty_utils::time::sleep(poll),
            Some("closed") => {
                let reason = view.get("closed").and_then(Value::as_str).unwrap_or("?");
                return Ok(match view.get("answer") {
                    Some(answer) if reason == "answered" => Ended::Answered(answer.clone()),
                    _ => Ended::Closed(reason.to_string()),
                });
            }
            // 회차가 바뀌었거나 닫힌 기록에서 밀려났다.
            _ => return Ok(Ended::Closed("wait_superseded".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declare() -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".into(),
            method: "agent.task_await_input".into(),
            params: json!({"address": "1/1/tok/a", "prompt": "?"}),
            id: Some(json!(1)),
            session_token: Some("s".into()),
            caller_agent_id: None,
            response_timeout_ms: None,
            idempotency_key: Some("k".into()),
        }
    }

    /// 선언 응답 뒤 `states` 를 차례로 돌려주는 호스트. 받은 요청을 `seen` 에 남긴다.
    fn run(states: Vec<Value>) -> (Ended, Vec<JsonRpcRequest>) {
        let mut seen = Vec::new();
        let mut states = states.into_iter();
        let ended = follow(
            &declare(),
            |request| {
                seen.push(request.clone());
                // 선언은 wait id 를 싣지 않고, 상태 읽기는 싣는다.
                if request.params.get("wait_id").is_none() {
                    return Ok(
                        json!({"workspace_id": 1, "id": "a", "wait_id": "1.1", "opened": true}),
                    );
                }
                Ok(states.next().expect("another state read"))
            },
            Duration::ZERO,
        )
        .expect("follow");
        (ended, seen)
    }

    #[test]
    fn it_reads_the_wait_until_an_answer_closes_it() {
        let (ended, seen) = run(vec![
            json!({"status": "open"}),
            json!({"status": "open"}),
            json!({"status": "closed", "closed": "answered", "answer": {"choice": "pass"}}),
        ]);
        assert_eq!(ended, Ended::Answered(json!({"choice": "pass"})));
        assert_eq!(seen.len(), 4);
        let poll = &seen[1];
        assert_eq!(poll.method, "agent.task_input_state");
        assert_eq!(
            poll.params,
            json!({"workspace_id": 1, "id": "a", "wait_id": "1.1"})
        );
        // 읽기는 선언의 신원을 그대로 싣고 멱등 키는 싣지 않는다.
        assert_eq!(poll.session_token.as_deref(), Some("s"));
        assert_eq!(poll.idempotency_key, None);
    }

    #[test]
    fn a_wait_already_closed_at_the_first_read_ends_at_once() {
        let (ended, seen) = run(vec![
            json!({"status": "closed", "closed": "answered", "answer": "go"}),
        ]);
        assert_eq!(ended, Ended::Answered(json!("go")));
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn a_wait_closed_without_an_answer_or_lost_ends_with_its_reason() {
        for (state, reason) in [
            (
                json!({"status": "closed", "closed": "cancelled"}),
                "cancelled",
            ),
            (
                json!({"status": "closed", "closed": "input_timeout"}),
                "input_timeout",
            ),
            (json!({"status": "superseded"}), "wait_superseded"),
        ] {
            assert_eq!(run(vec![state]).0, Ended::Closed(reason.into()));
        }
    }
}

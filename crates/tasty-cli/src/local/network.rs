//! `tool network configure` 와 `tool network labels refresh`: 호스트에 구성이나 라벨 재조회를 시작시키고
//! 끝날 때까지 진행 상태를 읽는다.
//!
//! 일은 호스트가 실행한다. 이 명령은 시작 응답의 `config_id` 로 `network.configure_status` 를 읽다가
//! 끝난 상태를 표준 출력에 JSON 으로 쓴다. 실패로 끝나면 종료 코드 1이다. 이 명령이 먼저 끝나도
//! 호스트의 일은 계속 돈다.

use std::net::TcpStream;
use std::time::Duration;

use anyhow::Result;
use serde_json::{Value, json};
use tasty_ipc::client::IpcConnection;
use tasty_ipc::protocol::JsonRpcRequest;

use crate::dispatch::{ClientCommand, ClientCtx};
use crate::out::outln;

const POLL: Duration = Duration::from_millis(200);

pub struct Configure {
    pub request: JsonRpcRequest,
}

impl ClientCommand for Configure {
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
        outln!(
            "{}",
            serde_json::to_string_pretty(&ended).unwrap_or_default()
        )?;
        if ended.get("state").and_then(Value::as_str) == Some("completed") {
            Ok(())
        } else {
            std::process::exit(1)
        }
    }
}

/// 구성을 시작하고 끝난 상태가 나올 때까지 읽는다.
fn follow(
    start: &JsonRpcRequest,
    mut send: impl FnMut(&JsonRpcRequest) -> Result<Value>,
    poll: Duration,
) -> Result<Value> {
    let mut view = send(start)?;
    let mut status = start.clone();
    status.method = "network.configure_status".into();
    status.idempotency_key = None;
    status.params = json!({ "config_id": view.get("config_id") });
    while view.get("state").and_then(Value::as_str) == Some("running") {
        tasty_utils::time::sleep(poll);
        view = send(&status)?;
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".into(),
            method: "network.configure".into(),
            params: json!({}),
            id: Some(json!(1)),
            session_token: None,
            caller_agent_id: None,
            response_timeout_ms: None,
            idempotency_key: Some("k".into()),
        }
    }

    #[test]
    fn it_reads_the_status_of_the_started_configure_until_it_ends() {
        let mut sent = Vec::new();
        let ended = follow(
            &start(),
            |request| {
                sent.push((request.method.clone(), request.params.clone()));
                Ok(match sent.len() {
                    1 | 2 => json!({"config_id": "c1", "state": "running"}),
                    _ => json!({"config_id": "c1", "state": "completed", "nodes": 2}),
                })
            },
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(ended["state"], "completed");
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0].0, "network.configure");
        for (method, params) in &sent[1..] {
            assert_eq!(method, "network.configure_status");
            assert_eq!(params, &json!({"config_id": "c1"}));
        }
    }

    #[test]
    fn a_refused_start_is_the_error() {
        let refused = follow(
            &start(),
            |_| Err(anyhow::anyhow!("not a master")),
            Duration::ZERO,
        );
        assert_eq!(refused.unwrap_err().to_string(), "not a master");
    }
}

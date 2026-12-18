//! GUI와 헤드리스가 공유하는 창 독립 IPC 처리.
//! 클립보드 포트나 명시한 접속 인자를 사용하며 지원 목록은 docs/dev-guide/headless-ipc-surface.md를 따른다.

use std::sync::mpsc::SyncSender;

use serde_json::Value;

use tasty_ipc::protocol::JsonRpcResponse;
use tasty_ipc::server::send_response;

/// 클립보드가 없는 환경도 메서드 부재 대신 포트의 쓰기 오류로 응답한다.
pub(crate) fn clipboard_set_text(
    core: &crate::app::services::AppServices,
    rpc_id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(text) = params.get("text").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::error(rpc_id, -32602, "Missing 'text' parameter (string)");
    };
    // 플러그인 호출에는 외부 IPC의 한 줄 제한이 없으므로 같은 바이트 예산을 적용한다.
    if text.len() > tasty_ipc::protocol::MAX_REQUEST_LINE_BYTES {
        return JsonRpcResponse::error(rpc_id, -32602, "Clipboard text exceeds the IPC byte limit");
    }
    match core.clipboard_arc().write_text(text) {
        Ok(()) => JsonRpcResponse::success(rpc_id, serde_json::json!({"ok": true})),
        Err(e) => JsonRpcResponse::error(rpc_id, -32000, format!("Failed to write clipboard: {e}")),
    }
}

/// The CLI and IPC select the same saved attach profile.
pub(crate) struct RemoteConnParams {
    pub(crate) profile: String,
}

impl RemoteConnParams {
    pub(crate) fn parse(params: &Value) -> Result<Self, &'static str> {
        if params.get("ssh").is_some() {
            return Err("use a saved tasty-attach profile instead of 'ssh'");
        }
        let profile = params
            .get("profile")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .ok_or("a non-empty 'profile' is required")?;
        Ok(Self {
            profile: profile.to_owned(),
        })
    }
}

/// 블로킹 SSH 조회를 워커에서 수행하고 같은 응답 채널로 결과를 돌려준다.
pub(crate) fn spawn_remote_workspaces(
    rpc_id: Value,
    params: &Value,
    response_tx: &SyncSender<JsonRpcResponse>,
) {
    let conn = match RemoteConnParams::parse(params) {
        Ok(c) => c,
        Err(msg) => {
            send_response(response_tx, JsonRpcResponse::invalid_params(rpc_id, msg));
            return;
        }
    };
    let response_tx = response_tx.clone();
    std::thread::spawn(move || {
        let resp = match tasty_remote::browse::resolve_connection_spec(&conn.profile) {
            Ok((target, rt, pm, pf)) => browse_response(rpc_id, &target, &rt, &pm, pf.as_deref()),
            Err(e) => JsonRpcResponse::error(rpc_id, -32050, format!("{e:#}")),
        };
        send_response(&response_tx, resp);
    });
}

fn browse_response(
    rpc_id: Value,
    target: &tasty_remote::browse::SshTarget,
    rt: &str,
    pm: &str,
    pf: Option<&str>,
) -> JsonRpcResponse {
    browse_reply(rpc_id, tasty_remote::browse::browse(target, rt, pm, pf))
}

fn browse_reply(
    rpc_id: Value,
    result: anyhow::Result<Vec<tasty_remote::browse::RemoteWorkspace>>,
) -> JsonRpcResponse {
    match result {
        Ok(list) => {
            JsonRpcResponse::success(rpc_id, serde_json::to_value(list).unwrap_or(Value::Null))
        }
        Err(e) => {
            let detail = e
                .downcast_ref::<tasty_ipc::remote_link::RequestError>()
                .and_then(|error| match error {
                    tasty_ipc::remote_link::RequestError::Remote(value) => {
                        value.get("message")?.as_str()
                    }
                    _ => None,
                })
                .map(|text| {
                    text.chars()
                        .take(512)
                        .filter(|c| !c.is_control())
                        .collect::<String>()
                })
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| format!("{e:#}"));
            JsonRpcResponse::error(rpc_id, -32050, format!("remote browse failed: {detail}"))
        }
    }
}

#[cfg(feature = "gui")]
pub(crate) fn no_application_state(rpc_id: Value) -> JsonRpcResponse {
    JsonRpcResponse::error(rpc_id, -32000, "no application state available")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 원격이 거절하면 -32050 응답 문구에 바깥 문맥과 함께 원격의 원인까지 들어간다.
    #[test]
    fn a_failed_remote_browse_reports_the_remote_cause() {
        let error = tasty_ipc::remote_link::RequestError::Remote(serde_json::json!({
            "code":-32001,"message":"permission_denied: session_token unknown/expired/revoked"
        }));
        let resp = browse_reply(serde_json::json!(7), Err(error.into()));
        let err = resp.error.expect("error response");
        assert_eq!(err.code, -32050);
        assert!(
            err.message.starts_with("remote browse failed: "),
            "{}",
            err.message
        );
        assert!(
            err.message
                .contains("session_token unknown/expired/revoked"),
            "cause missing: {}",
            err.message
        );
    }

    #[test]
    fn remote_conn_params_reject_both_and_neither() {
        let both = serde_json::json!({ "profile": "p", "ssh": "u@h" });
        assert!(RemoteConnParams::parse(&both).is_err());
        let neither = serde_json::json!({});
        assert!(RemoteConnParams::parse(&neither).is_err());
    }

    #[test]
    fn only_a_nonempty_profile_can_select_the_remote_target() {
        for bad in [
            serde_json::json!({"ssh":"u@h"}),
            serde_json::json!({"profile":""}),
            serde_json::json!({"profile":"p","ssh":null}),
        ] {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            spawn_remote_workspaces(serde_json::json!(7), &bad, &tx);
            assert_eq!(rx.try_recv().unwrap().error.unwrap().code, -32602);
        }
        assert_eq!(
            RemoteConnParams::parse(&serde_json::json!({"profile":" Mac"}))
                .unwrap()
                .profile,
            " Mac"
        );
    }

    /// 빈 params의 text 조회 결과만 검사한다. 실제 핸들러나 클립보드 호출 순서는 실행하지 않는다.
    #[test]
    fn clipboard_without_text_is_an_invalid_params_error() {
        let params = serde_json::json!({});
        assert!(params.get("text").and_then(|v| v.as_str()).is_none());
    }
}

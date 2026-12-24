//! 고른 프로필의 상대에게 네트워크 역할과 그래프를 묻는다. 요청 채널은 이 조회를 받지 않으므로 SSH 터널(loopback
//! 프로필이면 그 포트)로 일반 JSON-RPC를 보낸다. 블로킹하므로 조회 세션의 worker에서만 부른다.
use super::{Failure, FailureCause, ResultValue};
use crate::browse::{self, Forwarding, RpcTarget};
use crate::outbound::AttemptToken;
use serde_json::{Value, json};

/// 상대가 답한 네트워크 상태.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CheckedPeer {
    /// `system.info`의 `network_role`. 네트워크 기능이 없는 옛 버전이면 없다.
    pub role: Option<String>,
    /// `network.show`의 답. 역할이 마스터일 때만 묻는다.
    pub graph: Option<Value>,
}

pub(super) fn ask(profile: &str, token: &AttemptToken) -> Result<ResultValue, Failure> {
    let (target, remote_tasty, port_mode, port_file) = browse::resolve_connection_spec(profile)
        .map_err(|error| super::browser_error_text(error, profile))?;
    let route = browse::resolve_endpoint(&target, &remote_tasty, &port_mode, port_file.as_deref());
    let (tunnel, port) = match route {
        Ok(route) => route,
        // 연결 레코드를 게시하지 않는 판은 네트워크 기능보다 오래됐다.
        Err(error) if tasty_ipc::remote_link::is_incompatible(&error) => {
            return Ok(ResultValue::Checked {
                instance: None,
                peer: CheckedPeer::default(),
            });
        }
        Err(error) => {
            return Err(Failure {
                cause: FailureCause::of(&error),
                message: super::browser_error_text(error, profile),
            });
        }
    };
    let call = |method| {
        call(port, tunnel.as_ref(), method, token).map_err(|error| {
            tracing::warn!("network check of profile {profile} failed at {method}: {error:#}");
            Failure {
                cause: FailureCause::of(&error),
                message: call_error_text(&error, port, tunnel.as_ref(), &target.destination),
            }
        })
    };
    let info = call("system.info")?;
    let text = |field: &str| info[field].as_str().map(str::to_owned);
    let role = text("network_role");
    let graph = match role.as_deref() {
        Some("master") => Some(call("network.show")?),
        _ => None,
    };
    Ok(ResultValue::Checked {
        instance: text("instance_id"),
        peer: CheckedPeer { role, graph },
    })
}

fn call(
    port: u16,
    tunnel: Option<&Forwarding>,
    method: &str,
    token: &AttemptToken,
) -> anyhow::Result<Value> {
    let verdict = tunnel.map(Forwarding::listener_verdict);
    let target = RpcTarget::forwarded(port, tunnel);
    browse::probe_method_bound(target, method, json!({}), Some(token)).map_err(
        |error| match verdict {
            Some(verdict) => verdict.explain_failure(error),
            None => error,
        },
    )
}

/// 요청 하나의 실패를 사용자에게 보일 문장. 오류의 원문은 로그에만 남긴다.
fn call_error_text(
    error: &anyhow::Error,
    port: u16,
    tunnel: Option<&Forwarding>,
    destination: &str,
) -> String {
    match error.downcast_ref::<crate::ssh::RemoteListenerAbsent>() {
        Some(absent) => absent.to_string(),
        None => tasty_i18n::t_args(
            "cli.remote_check.no_ipc_response",
            &[
                &tunnel.map_or(port, Forwarding::remote_port).to_string(),
                destination,
            ],
        ),
    }
}

#[cfg(test)]
mod tests;

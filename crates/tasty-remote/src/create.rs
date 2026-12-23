//! 원격 workspace.create를 호출한다. 로컬 상태를 바꾸지 않으며 원격 생성은 Agent 요청으로 처리된다.
//! 블로킹 I/O이므로 CLI 또는 호스트 워커에서 호출한다.

use anyhow::{Context, Result};

use crate::browse::PROBE_TIMEOUT;
use crate::ssh::SshTarget;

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

/// 인증된 채널에 생성 요청을 한 번만 보낸다. 응답이 없더라도 재시도하지 않는다.
pub fn create_on(
    client: &tasty_ipc::remote_link::RequestClient,
    name: Option<&str>,
    cwd: Option<&str>,
) -> Result<CreatedRemoteWorkspace> {
    create_with(name, cwd, |params| {
        Ok(client.call("workspace.create", params, PROBE_TIMEOUT)?)
    })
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
    create_on(&endpoint.request_client(PROBE_TIMEOUT)?, name, cwd)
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
}

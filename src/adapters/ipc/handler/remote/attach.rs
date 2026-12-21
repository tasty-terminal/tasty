//! attach 점유의 획득·해제·조회. 대상은 ID로 지정하며 사용자 포커스를 바꾸지 않는다.
//! 별도 토큰 대신 SSH와 loopback 연결을 신뢰한다. client_id는 stream.open에서 발급한다.

#[cfg(feature = "gui")]
use super::super::pipeline::params;
use crate::runtime::engine::engine_access::EngineMut;
use serde_json::json;

use crate::runtime::engine::engine_read::EngineRead;
use tasty_ipc::protocol::JsonRpcResponse;

use super::super::require_surface_id;

fn require_client_id(
    params: &serde_json::Value,
    id: &serde_json::Value,
) -> Result<u32, JsonRpcResponse> {
    super::super::pipeline::params::require_u32(params, "client_id", id)
}

pub(crate) fn release_marker(
    engine: &mut EngineMut<'_>,
    caller: &crate::ipc::caller::CallerContext,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    if !matches!(caller, crate::ipc::caller::CallerContext::Local { .. }) {
        return JsonRpcResponse::error(id, -32020, "local owner required");
    }
    let surface = match require_surface_id(params, &id) {
        Ok(value) => value,
        Err(err) => return err,
    };
    let Some(sequence) = super::super::pipeline::params::read_int::<u64>(params, "granted_seq")
        .ok()
        .flatten()
    else {
        return JsonRpcResponse::invalid_params(id, "expected granted_seq");
    };
    let released = engine.live.occupancy.release_marker(surface, sequence);
    JsonRpcResponse::success(id, json!({"released":released,"surface_id":surface}))
}

pub(crate) fn workspace_control(
    engine: &mut EngineMut<'_>,
    caller: &crate::ipc::caller::CallerContext,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    if !matches!(caller, crate::ipc::caller::CallerContext::Local { .. }) {
        return JsonRpcResponse::error(id, -32020, "local workspace owner required");
    }
    let workspace = match super::super::pipeline::params::require_u32(params, "workspace_id", &id) {
        Ok(w) => w,
        Err(e) => return e,
    };
    let (Some(seq), Some(shared)) = (
        super::super::pipeline::params::read_int::<u64>(params, "granted_seq")
            .ok()
            .flatten(),
        params["shared"].as_bool(),
    ) else {
        return JsonRpcResponse::invalid_params(id, "expected granted_seq and shared");
    };
    if !engine
        .live
        .occupancy
        .set_shared_structure(workspace, seq, shared)
    {
        return JsonRpcResponse::error(id, -32020, "workspace grant expired or unavailable");
    }
    JsonRpcResponse::success(
        id,
        json!({"workspace_id":workspace,"granted_seq":seq,"shared":shared}),
    )
}

/// Workspace markers follow the authenticated principal. Local claimed agent names are
/// telemetry only and cannot stand in for a plugin or a token-authenticated agent.
pub(crate) fn workspace_soft(
    engine: &mut EngineMut<'_>,
    caller: &crate::ipc::caller::CallerContext,
    id: serde_json::Value,
    params: &serde_json::Value,
    acquire: bool,
) -> JsonRpcResponse {
    use crate::ipc::caller::CallerContext;
    let workspace = match super::super::pipeline::params::require_u32(params, "workspace_id", &id) {
        Ok(w) => w,
        Err(err) => return err,
    };
    let principal = match caller {
        CallerContext::Local { .. } => "local".to_owned(),
        CallerContext::Plugin { plugin_id } => format!("plugin:{plugin_id}"),
        CallerContext::Agent { agent_id, .. } => format!("agent:{agent_id}"),
    };
    let result = if acquire {
        let Some(ws) = engine
            .core
            .local_workspaces()
            .iter()
            .find(|ws| ws.id == workspace)
        else {
            return JsonRpcResponse::invalid_params(id, "unknown local workspace");
        };
        let members = ws.all_surface_ids();
        engine
            .live
            .occupancy
            .occupy_workspace_soft(workspace, &members, &principal)
            .map(|seq| json!({"workspace_id":workspace,"tier":"soft","granted_seq":seq}))
    } else {
        let owner = (!matches!(caller, CallerContext::Local { .. })).then_some(principal.as_str());
        engine
            .live
            .occupancy
            .release_workspace_soft(workspace, owner)
            .map(|released| json!({"workspace_id":workspace,"released":released}))
    };
    match result {
        Ok(value) => JsonRpcResponse::success(id, value),
        Err(_) => {
            JsonRpcResponse::error(id, -32020, "workspace or one of its surfaces is occupied")
        }
    }
}

/// `attach.acquire` { surface_id, client_id } → 배타 lock 획득(동시 attach 거부).
pub(crate) fn handle_acquire(
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let client_id = match require_client_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    // 실재하는(또는 deferred) 터미널 surface 만 점유 대상. 없는 id 점유 방지.
    if !engine.runtime.terminals.contains(surface_id)
        && !engine.as_ref().is_surface_deferred(surface_id)
    {
        return JsonRpcResponse::invalid_params(
            id,
            format!("Surface {surface_id} not found or not attachable"),
        );
    }
    match engine.live.occupancy.acquire(surface_id, client_id) {
        Ok(lock) => JsonRpcResponse::success(
            id,
            json!({
                "attached": true,
                "surface_id": surface_id,
                "holder": lock.holder,
                "granted_seq": lock.granted_seq,
            }),
        ),
        Err(crate::core::attach::AttachError::AlreadyAttached { holder }) => {
            JsonRpcResponse::error(id, -32020, format!("already attached by client {holder}"))
        }
        Err(e) => JsonRpcResponse::error(id, -32020, format!("{e:?}")),
    }
}

/// `attach.release` { surface_id, client_id } → 정상 해제(holder 본인).
pub(crate) fn handle_release(
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let client_id = match require_client_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    match engine.live.occupancy.release(surface_id, client_id) {
        Ok(()) => {
            JsonRpcResponse::success(id, json!({ "released": true, "surface_id": surface_id }))
        }
        Err(e) => JsonRpcResponse::error(id, -32021, format!("{e:?}")),
    }
}

/// `attach.force_detach` { surface_id } → 점유 테두리의 강제 끊기 버튼과 같은 `force_detach`로 hard
/// 점유를 풀고 holder에게 `force_detached`를 보낸다. 대상이 workspace 점유의 멤버면 그 workspace 점유
/// 전체를 풀고 응답에 `workspace_id`를 싣는다. soft 점유는 건드리지 않는다. 점유가 없으면
/// `force_detached: false`다.
pub(crate) fn handle_force_detach(
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let detached = engine.force_detach(surface_id);
    let mut result = forced_detach_result(detached);
    result["surface_id"] = json!(surface_id);
    if let Some(workspace_id) = detached.and_then(|d| d.workspace_id) {
        result["workspace_id"] = json!(workspace_id);
    }
    JsonRpcResponse::success(id, result)
}

/// `attach.force_detach_workspace` { workspace_id } → 사이드바 확인 팝업과 같은 엔진 경로로
/// workspace 점유와 멤버 제한을 풀고 holder에게 `force_detached`를 보낸다.
pub(crate) fn handle_force_detach_workspace(
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let workspace_id =
        match super::super::pipeline::params::require_u32(params, "workspace_id", &id) {
            Ok(v) => v,
            Err(e) => return e,
        };
    let mut result = forced_detach_result(engine.force_detach_workspace(workspace_id));
    result["workspace_id"] = json!(workspace_id);
    JsonRpcResponse::success(id, result)
}

/// 두 메서드의 공통 응답. `notified`는 `force_detached` 통지를 holder 연결의 송신 큐에 넣었는지다.
/// 전달 보장은 아니다. 앞선 쓰기가 실패하거나 기한에 걸리면 통지는 쓰이지 않는다. 점유 해제는
/// 되돌리지 않으므로 오류가 아니라 이 필드로 알린다. 점유가 없거나(닫을 연결도 없다) 연결이 이미
/// 없거나 큐가 차면 false다. 큐가 찬 연결은 서버가 닫고, holder는 통지 없이 끊김만 보므로 연결
/// 끊김으로 보고 다시 붙을 수 있다.
fn forced_detach_result(
    detached: Option<crate::runtime::engine::engine_access::ForcedDetach>,
) -> serde_json::Value {
    json!({
        "force_detached": detached.is_some(),
        "holder": detached.map(|d| d.holder),
        "notified": detached.is_some_and(|d| d.notified),
    })
}

/// 대상 포트와 workspace 인자만 검사한다.
/// GUI App 층만 사용한다. 헤드리스에는 mirror 큐를 처리할 쪽이 없어 engine 처리기에 arm을 두지 않는다.
#[cfg(feature = "gui")]
pub(crate) fn into_gui_target(
    id: &serde_json::Value,
    params: &serde_json::Value,
) -> Result<(u16, u32), JsonRpcResponse> {
    let port = match params::opt_int::<u64>(params, "port", id)? {
        Some(v) if v <= u16::MAX as u64 => v as u16,
        _ => {
            return Err(JsonRpcResponse::invalid_params(
                id.clone(),
                "Missing/invalid 'port' parameter",
            ));
        }
    };
    let workspace = super::super::pipeline::params::require_u32(params, "workspace", id)?;
    Ok((port, workspace))
}

/// `attach.into_gui`의 선택 인자 `record`: 대상 포트의 연결 레코드 파일. 생략하면 연결할 때 같은
/// 사용자의 알려진 Tasty 홈에서 그 포트의 레코드를 찾는다. 값은 경로 유틸(`path_resolve::resolve_path`)로
/// 푼다. CLI는 절대 경로를 보내므로 그대로이고, 다른 IPC 호출자의 상대 경로는 이 호스트의 실행 폴더 기준이다.
/// 경로로 풀 수 없는 값(URL·NUL 등)은 빈 값과 같이 거절한다.
#[cfg(feature = "gui")]
pub(crate) fn into_gui_record(
    id: &serde_json::Value,
    params: &serde_json::Value,
) -> Result<Option<std::path::PathBuf>, JsonRpcResponse> {
    let resolved = match params.get(tasty_ipc::attach_record::PARAM) {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(serde_json::Value::String(path)) => tasty_utils::path_resolve::resolve_path(path).ok(),
        Some(_) => None,
    };
    match resolved {
        Some(path) => Ok(Some(path)),
        None => Err(JsonRpcResponse::invalid_params(
            id.clone(),
            "'record' must be a non-empty path string",
        )),
    }
}

/// `attach.into_gui`의 접수 응답.
#[cfg(feature = "gui")]
pub(crate) fn into_gui_queued(id: serde_json::Value, port: u16, workspace: u32) -> JsonRpcResponse {
    JsonRpcResponse::success(
        id,
        json!({ "queued": true, "port": port, "workspace": workspace }),
    )
}

/// surface와 workspace 점유 목록을 함께 반환한다.
pub(crate) fn handle_list(engine: &EngineRead<'_>, id: serde_json::Value) -> JsonRpcResponse {
    use tasty_ipc::stream::rpc::SurfaceLock;
    let occupancy = &engine.live.occupancy;
    let arr: Vec<_> = occupancy
        .locks_snapshot()
        .into_iter()
        .map(|(surface_id, l)| SurfaceLock {
            surface_id,
            holder: l.holder,
            granted_seq: l.granted_seq,
        })
        .collect();
    let workspaces: Vec<_> = occupancy
        .workspaces_snapshot()
        .into_iter()
        .map(|(ws, l)| {
            json!({
                "workspace_id": ws,
                "shared": !engine.live.occupancy.blocks_structure(ws),
                "holder": l.holder,
                "granted_seq": l.granted_seq,
            })
        })
        .collect();
    let markers: Vec<_> = engine
        .live
        .occupancy
        .surface_markers()
        .map(|(surface, seq)| json!({"surface_id":surface,"granted_seq":seq}))
        .collect();
    let soft: Vec<_>=engine.live.occupancy.soft_workspace_grants().map(|(workspace,owner,seq)|json!({"workspace_id":workspace,"owner":owner,"granted_seq":seq})).collect();
    JsonRpcResponse::success(
        id,
        json!({ "attached": arr, "workspaces": workspaces, "soft_workspaces":soft,"soft_surfaces":markers }),
    )
}

#[cfg(all(test, feature = "gui"))]
mod record_param_tests {
    use super::into_gui_record;
    use tasty_utils::local_path::LocalPathExt as _;
    use tasty_utils::path_resolve::{LaunchDir, pop_launch_dir_override, push_launch_dir_override};

    /// Given 이 호스트의 실행 폴더 `D`, When `record`가 상대 경로·절대 경로·URL이면, Then 상대는 `D` 기준,
    /// 절대는 그대로이고 URL은 빈 값과 같이 거절한다(경로 유틸로 푼다).
    #[test]
    fn the_record_argument_is_resolved_through_the_path_utility() {
        let dir = tempfile::tempdir().unwrap();
        let launch = dir.path().join_local("launch");
        push_launch_dir_override(LaunchDir::Known(launch.clone()));
        let id = serde_json::json!(1);
        let relative = into_gui_record(&id, &serde_json::json!({ "record": "sub/r.json" }));
        let absolute_path = launch.join_local("abs.json");
        let absolute = into_gui_record(
            &id,
            &serde_json::json!({ "record": absolute_path.to_str().unwrap() }),
        );
        let url = into_gui_record(&id, &serde_json::json!({ "record": "file:///r.json" }));
        pop_launch_dir_override();
        assert_eq!(
            relative.ok().flatten(),
            Some(launch.join_local("sub").join_local("r.json"))
        );
        assert_eq!(absolute.ok().flatten(), Some(absolute_path));
        assert!(url.is_err());
    }
}

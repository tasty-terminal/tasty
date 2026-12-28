use serde_json::json;

use super::super::pipeline::params;
use crate::runtime::engine::engine_access::EngineRef;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_ipc::stream::InheritCwd;

/// create/update params 의 `category` 를 카테고리 id 로 해석한다.
/// - 필드 없음 → `Ok(None)` (호출자가 normal 기본값 유지).
/// - 숫자(id) 또는 문자열(이름/id 토큰) → 존재하면 `Ok(Some(id))`.
/// - 주어졌으나 해석 불가 → `Err(메시지)`.
pub(crate) fn resolve_category_param(
    engine: &crate::core::CoreState,
    params: &serde_json::Value,
) -> Result<Option<tasty_model::WorkspaceCategoryId>, String> {
    let Some(token) = params::read_id_or_name(params, "category")? else {
        return Ok(None);
    };
    match engine.resolve_category(&token) {
        Some(id) => Ok(Some(id)),
        None => Err(format!("unknown category: {token}")),
    }
}

/// 저장된 원격 행의 연결 대상. 로컬 workspace와 에이전트 mirror는 null이다.
pub(crate) fn remote_row_to_json(
    binding: &Option<tasty_model::RemoteBinding>,
) -> serde_json::Value {
    match binding {
        Some(binding) => json!({
            "profile": binding.profile,
            "remote_workspace": binding.remote_workspace,
        }),
        None => serde_json::Value::Null,
    }
}

/// 저장된 원격 행의 연결 상태. 저장된 행이 아니면 null이다.
fn remote_state(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    ws: &tasty_model::Workspace,
) -> serde_json::Value {
    if ws.remote_row.is_none() {
        return serde_json::Value::Null;
    }
    // 헤드리스는 원격 행을 연결하지 않아 상태가 실리지 않는다.
    match engine.remote.client.row_states.get(&ws.id) {
        Some(state) => json!(state),
        None => json!("not_connected"),
    }
}

pub fn handle_workspace_list(
    window: &dyn crate::ipc::window_port::IpcWindow,
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    id: serde_json::Value,
) -> JsonRpcResponse {
    let workspaces: Vec<_> = engine
        .workspaces()
        .into_iter()
        .enumerate()
        .map(|(i, ws)| {
            let sids = ws.all_surface_ids();
            tasty_ipc::stream::rpc::WorkspaceRow {
                id: ws.id,
                name: ws.name.clone(),
                subtitle: Some(ws.subtitle.clone()),
                description: Some(ws.description.clone()),
                active: i == window.active_workspace_index(engine),
                pane_count: ws.pane_layout().all_pane_ids().len(),
                busy_count: engine.read().busy_count(&sids),
                remote_row: remote_row_to_json(&ws.remote_row),
                remote_state: remote_state(engine, ws),
                mirror: ws.mirror,
                category: ws.category,
                category_name: engine.category_name(ws.category).map(str::to_owned),
            }
        })
        .collect();
    JsonRpcResponse::success(id, json!(workspaces))
}

/// workspace 줄의 배열을 담은 응답에서 이 호스트의 workflow workspace 줄에 `workflow: true` 를 싣는다.
/// 다른 줄에는 그 칸이 없다.
pub(crate) fn mark_workflow_workspace(
    mut response: JsonRpcResponse,
    workflow: Option<u32>,
) -> JsonRpcResponse {
    let rows = response.result.as_mut().and_then(|r| r.as_array_mut());
    if let (Some(rows), Some(workflow)) = (rows, workflow) {
        for row in rows {
            if row.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(workflow)) {
                row["workflow"] = json!(true);
            }
        }
    }
    response
}

/// `workspace.overview`의 워크스페이스 행을 engine 하나에서 한 번 읽어 만든다. 서피스의 kind·title은 attach
/// 트리(`build_workspace_tree_surfaces`)와 같은 surface 객체의 `kind`·`display_name`이고, 객체가 없으면
/// 그 함수처럼 `unknown`과 kind로 채운다. 점유는 `attach.list`와 같은 hard 점유 장부에서 읽는다.
pub(crate) fn overview_workspaces(
    engine: &EngineRef<'_>,
) -> Vec<tasty_ipc::workspace_overview::OverviewWorkspace> {
    use tasty_ipc::workspace_overview::{OverviewSurface, OverviewWorkspace};
    let read = engine.read();
    let occupancy = &engine.live.occupancy;
    engine
        .workspaces()
        .into_iter()
        .map(|ws| {
            let sids = ws.all_surface_ids();
            let surfaces = sids
                .iter()
                .map(|&sid| {
                    let object = engine.surface_object(sid);
                    let kind = object.map_or("unknown", |surface| surface.kind());
                    let lock = occupancy.surface_lock(sid);
                    OverviewSurface {
                        id: sid,
                        kind: kind.to_string(),
                        title: object.map_or_else(|| kind.to_string(), |s| s.display_name()),
                        busy: read.is_surface_busy(sid),
                        holder: lock.map(|l| l.holder),
                        granted_seq: lock.map(|l| l.granted_seq),
                    }
                })
                .collect();
            OverviewWorkspace {
                id: ws.id,
                name: ws.name.clone(),
                subtitle: ws.subtitle.clone(),
                description: Some(ws.description.clone()),
                pane_count: Some(ws.pane_layout().all_pane_ids().len() as u32),
                busy_count: read.busy_count(&sids),
                mirror: ws.mirror,
                ws_holder: occupancy.workspace_holder(ws.id),
                ws_yields: occupancy.workspace_yields(ws.id),
                surfaces,
            }
        })
        .collect()
}

/// 모은 워크스페이스 행과 이 빌드의 capability 이름으로 `workspace.overview` 응답을 만든다.
/// GUI는 모든 engine의 행을 한 번에 모아 넘긴다.
pub(crate) fn overview_response(
    id: serde_json::Value,
    workspaces: Vec<tasty_ipc::workspace_overview::OverviewWorkspace>,
) -> JsonRpcResponse {
    let capabilities = super::super::host_capabilities()
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect();
    let overview = tasty_ipc::workspace_overview::WorkspaceOverview {
        version: Some(env!("CARGO_PKG_VERSION").into()),
        workspaces,
        capabilities,
    };
    match serde_json::to_value(&overview) {
        Ok(value) => JsonRpcResponse::success(id, value),
        Err(e) => JsonRpcResponse::internal_error(id, format!("workspace.overview: {e}")),
    }
}

/// 명시한 상속 원본 surface의 cwd를 이 engine에서 찾는다. 이 engine에 그 surface가 없으면 None이다.
/// 있으면 `Some(cwd)`이고, cwd는 로컬 상속과 같은 [`EngineRef::local_surface_cwd`]다. 터미널은 셸 위치,
/// 비터미널은 `source_cwd`(explorer root, 파일의 부모 폴더 등)이고 모르면 `Some(None)`이다.
pub(crate) fn named_source_cwd(
    engine: &EngineRef<'_>,
    surface: u32,
) -> Option<Option<std::path::PathBuf>> {
    engine.find_surface_by_id(surface)?;
    Some(engine.local_surface_cwd(surface))
}

/// 명시 원본을 여러 engine(창·parked·임시)에서 찾는다. 창마다 engine이 따로라 요청을 처리하는 engine에
/// 원본이 없을 수 있다. 어디에도 없으면 None이다. 헤드리스는 engine이 하나라 쓰지 않는다.
#[cfg(any(feature = "gui", test))]
pub(crate) fn named_source_in<'a>(
    engines: impl IntoIterator<Item = EngineRef<'a>>,
    surface: u32,
) -> Option<Option<std::path::PathBuf>> {
    engines
        .into_iter()
        .find_map(|engine| named_source_cwd(&engine, surface))
}

/// 첫 surface 생성의 cwd를 정한다. 명시값은 kind와 관계없이 create에 넘긴다(explorer는 시작 폴더로 쓴다).
/// 명시값이 없을 때 상속하는 것은 terminal뿐이다. 원격 mirror의 경로는 로컬 workspace에 상속하지 않는다.
/// 잘못된 surface_id는 포커스 대상으로 대체하지 않고 거절한다. `named`는 `inherit_cwd`가 지목한 원본을
/// 모든 engine에서 찾은 결과다([`named_source_in`]).
pub(crate) fn resolve_create_cwd(
    params: &serde_json::Value,
    kind: &str,
    focused_surface: Option<u32>,
    engine: &EngineRef<'_>,
    named: &dyn Fn(u32) -> Option<Option<std::path::PathBuf>>,
    id: &serde_json::Value,
) -> Result<Option<std::path::PathBuf>, JsonRpcResponse> {
    let explicit_cwd = params
        .get("cwd")
        .and_then(|v| v.as_str())
        .map(std::path::PathBuf::from);
    if let Some(p) = &explicit_cwd
        && tasty_utils::path_probe::is_dir(p) == Some(false)
    {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            format!("cwd does not exist: {}", p.display()),
        ));
    }
    let named_surface = params::opt_int::<u32>(params, "surface_id", id)?;
    let source = named_inherit_source(params, named, id)?;
    Ok(match explicit_cwd {
        Some(cwd) => Some(cwd),
        None if kind == "terminal" => match source {
            None if engine.runtime.settings.general.inherit_cwd => named_surface
                .or(focused_surface)
                .and_then(|surface| engine.local_surface_cwd(surface)),
            None => None,
            Some(Named::Cwd(cwd)) => cwd,
            Some(Named::NoInherit) => None,
        },
        None => None,
    })
}

/// `inherit_cwd`가 정한 원본.
enum Named {
    /// 지목한 원본의 cwd([`named_source_cwd`]). cwd를 모르면 None이다.
    Cwd(Option<std::path::PathBuf>),
    NoInherit,
}

/// `inherit_cwd` 인자. 원격 client 가 자기 포커스로 고른 이 인스턴스의 surface(`{"surface": N}`) 또는 상속 안 함
/// (`"none"`)이다. 생략하면 None 이고 기존 규칙(`surface_id` 또는 창의 포커스, 이 인스턴스의 설정)을 쓴다.
/// 원본을 고른 요청자는 이미 자기 설정으로 판단했으므로 이 인스턴스의 `inherit_cwd` 설정으로 막지 않는다.
/// 원본은 어느 창(parked 포함)의 engine에든 있어야 한다. 없으면 포커스로 대체하지 않고 거절한다.
/// 원본의 cwd는 로컬 상속과 같은 규칙으로 읽는다(비터미널은 `source_cwd`). 모르는 값은 거절한다.
fn named_inherit_source(
    params: &serde_json::Value,
    named: &dyn Fn(u32) -> Option<Option<std::path::PathBuf>>,
    id: &serde_json::Value,
) -> Result<Option<Named>, JsonRpcResponse> {
    let Some(value) = params.get("inherit_cwd").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let refuse = |message: String| Err(JsonRpcResponse::invalid_params(id.clone(), message));
    match serde_json::from_value::<InheritCwd>(value.clone()) {
        Ok(InheritCwd::NoInherit) => Ok(Some(Named::NoInherit)),
        Ok(InheritCwd::Surface(surface)) => match named(surface) {
            Some(cwd) => Ok(Some(Named::Cwd(cwd))),
            None => refuse(tasty_utils::target::unowned_target_message(
                "surface",
                u64::from(surface),
                "workspace.create.inherit_cwd",
            )),
        },
        Ok(InheritCwd::Unknown(_)) | Err(_) => {
            refuse(format!("unsupported inherit_cwd value {value}"))
        }
    }
}

pub(crate) fn last_workspace_refusal() -> &'static str {
    if cfg!(feature = "gui") {
        "Refusing to close the last workspace — closing the window instead is a separate \
         decision; use 'window.close' explicitly if that is what you want"
    } else {
        "Refusing to close the last workspace — the last workspace of a headless instance \
         cannot be closed (there is no window to close instead)"
    }
}

#[cfg(test)]
#[path = "tests/workspace_overview_tests.rs"]
mod overview_tests;

#[cfg(test)]
mod workflow_mark_tests {
    use super::*;

    #[test]
    fn only_the_workflow_workspace_row_is_marked() {
        let rows = json!([{"id": 3, "name": "a"}, {"id": 7, "name": "Workflow"}]);
        let marked =
            mark_workflow_workspace(JsonRpcResponse::success(json!(1), rows.clone()), Some(7));
        assert_eq!(
            marked.result,
            Some(json!([{"id": 3, "name": "a"}, {"id": 7, "name": "Workflow", "workflow": true}]))
        );
        let unmarked =
            mark_workflow_workspace(JsonRpcResponse::success(json!(1), rows.clone()), None);
        assert_eq!(unmarked.result, Some(rows));
    }
}

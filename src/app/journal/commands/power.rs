//! A stopped slot owns an immutable capture. Conversion retires the current
//! resource only after the replacement has been prepared and committed.
use super::*;
use crate::core::layout_persistence::import::surface_data::SurfaceData;
use crate::runtime::surfaces::surface_capture::{capture_selected, decode_power};
use base64::Engine;
use serde_json::{Value, json};
use tasty_terminal::HistorySnapshot;

fn bad(reason: impl Into<String>) -> JsonRpcResponse {
    JsonRpcResponse::invalid_params(Value::Null, reason.into())
}
pub(super) fn resolve(
    request: &JsonRpcRequest,
    session: &EngineSession,
) -> Result<(create::Request, Option<HistorySnapshot>), JsonRpcResponse> {
    let id = crate::ipc::handler::pipeline::params::require_u32(
        &request.params,
        "surface_id",
        &Value::Null,
    )?;
    let core = &session.core_state;
    let (index, _) = core
        .find_workspace_index_for_surface(id)
        .ok_or_else(|| bad("unknown surface"))?;
    if core.workspace_at(index).is_none_or(|ws| ws.mirror)
        || session.live.occupancy.occupancy_of(id).is_some()
    {
        return Err(bad("local unoccupied surface required"));
    }
    let ((kind, cwd, restore), history) = match request.params["state"].as_str() {
        Some("off") => stop(session, id)?,
        Some("on") => (start(session, id)?, None),
        _ => return Err(bad("state must be on or off")),
    };
    let spec = create_spec::Spec {
        destination: create_spec::Destination::Convert {
            surface: id,
            respawn: true,
        },
        kind,
        cwd,
        params: json!({}),
    };
    let mut result = create::Request::from_spec(spec, session)?;
    result
        .input
        .as_mut()
        .ok_or_else(|| bad("missing preparation"))?
        .restore = Some(restore);
    Ok((result, history))
}

type Recipe = (String, Option<std::path::PathBuf>, Value);

/// terminal 내용은 자료에 넣지 않고 따로 돌려준다. 저장 worker가 `add_power_history`로 붙인다.
fn stop(
    session: &EngineSession,
    id: u32,
) -> Result<(Recipe, Option<HistorySnapshot>), JsonRpcResponse> {
    let owner = session
        .surface_object(id)
        .ok_or_else(|| bad("surface is not ready"))?;
    let kind = owner.kind();
    let mut history = None;
    let data = match kind {
        "terminal" => {
            let mut captures = capture_selected(
                session,
                Some(&[id].into()),
                session.runtime.settings.general.restore_surface_content,
            )
            .map_err(bad)?;
            let mut capture = captures
                .pop()
                .ok_or_else(|| bad("terminal has no active process"))?;
            history = capture.history.take();
            SurfaceData::decode(&capture.bytes).map_err(|e| bad(e.to_string()))?
        }
        _ => {
            let def = session
                .runtime
                .surface_registry
                .get_live(kind)
                .ok_or_else(|| bad("kind unavailable"))?;
            let data = (def.snapshot)(owner).ok_or_else(|| bad("surface cannot be restored"))?;
            if kind != "explorer" && !def.capabilities.mirror_content {
                return Err(bad("surface kind cannot be stopped"));
            }
            if kind != "explorer" && data["file"].as_str().is_none_or(str::is_empty) {
                return Err(bad("missing document path"));
            }
            SurfaceData::Generic {
                data,
                cwd: crate::runtime::surfaces::surface_capture::saved_cwd(owner),
            }
        }
    };
    let cwd: Option<std::path::PathBuf> = match &data {
        SurfaceData::Terminal { cwd, .. } | SurfaceData::Generic { cwd, .. } => {
            cwd.clone().map(Into::into)
        }
    };
    let cwd = cwd.or_else(|| owner.source_cwd());
    let payload = base64::engine::general_purpose::STANDARD
        .encode(data.encode().map_err(|e| bad(e.to_string()))?);
    Ok((
        (
            "empty".into(),
            cwd,
            json!({"power_v1":{"kind":kind,"payload":payload}}),
        ),
        history,
    ))
}

fn start(session: &EngineSession, id: u32) -> Result<Recipe, JsonRpcResponse> {
    let saved = session
        .surface_object(id)
        .and_then(|s| s.as_any().downcast_ref::<tasty_model::EmptySurface>())
        .and_then(|e| e.powered_off.as_ref())
        .ok_or_else(|| bad("surface is not powered off"))?;
    let kind = saved["kind"]
        .as_str()
        .ok_or_else(|| bad("missing original kind"))?;
    let data = decode_power(&saved["payload"]).map_err(bad)?;
    match (kind, data) {
        (
            "terminal",
            SurfaceData::Terminal {
                cwd,
                restore_command: None,
                scrollback_ref: None,
                ..
            },
        ) => Ok((
            kind.into(),
            cwd.map(Into::into),
            json!({"power_terminal":saved["payload"]}),
        )),
        (_, SurfaceData::Generic { data, cwd }) => {
            let def = session
                .runtime
                .surface_registry
                .get_live(kind)
                .ok_or_else(|| bad("kind unavailable"))?;
            if kind != "explorer" && !def.capabilities.mirror_content {
                return Err(bad("surface kind cannot be stopped"));
            }
            if kind != "explorer"
                && data["file"].as_str().is_none_or(|file| {
                    let file = std::path::Path::new(file);
                    tasty_utils::path_probe::ask(file, std::path::Path::is_file) == Some(false)
                })
            {
                return Err(bad("document unavailable"));
            }
            if kind == "explorer"
                && data["tabs"].as_array().is_none_or(|tabs| {
                    tabs.is_empty()
                        || tabs.iter().any(|t| {
                            t["cwd"].as_str().is_none_or(str::is_empty)
                                || t["root"].as_str().is_none_or(str::is_empty)
                        })
                })
            {
                return Err(bad("invalid explorer tabs"));
            }
            Ok((kind.into(), cwd.map(Into::into), data))
        }
        _ => Err(bad("invalid power snapshot")),
    }
}

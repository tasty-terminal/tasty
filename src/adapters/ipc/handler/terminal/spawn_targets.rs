//! Parent-scoped restrictions, independent of occupancy. A vanished target
//! never converts an empty effective set to unrestricted access.
use super::*;

pub(crate) fn handle_spawn_targets(
    core: &crate::app::services::AppServices,
    engine: &mut EngineMut<'_>,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let bad = |s: &str| JsonRpcResponse::invalid_params(id.clone(), s.to_owned());
    let surface = match require_u32(params, "surface", &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let Some((index, _)) = engine.find_workspace_index_for_surface(surface) else {
        return bad("parent surface not open in this window");
    };
    let Some(ws) = engine.workspace_at(index) else {
        return bad("parent workspace missing");
    };
    if ws.mirror || engine.live.occupancy.is_hard_occupied(surface) {
        return bad("cannot change the spawn targets of a mirror or hard-occupied surface");
    }
    let visible = |n: &u32| engine.find_workspace_index_for_id(*n).is_some();
    let targets = match (params.get("workspaces"), params.get("clear")) {
        (None, None) => {
            let mut targets = match engine.runtime.child_terminals.spawn_targets(surface) {
                Ok(v) => v,
                Err(e) => return JsonRpcResponse::internal_error(id, e),
            };
            if let Some(ids) = &mut targets {
                ids.retain(visible);
            }
            return JsonRpcResponse::success(id, json!({"surface":surface,"workspaces":targets}));
        }
        (None, Some(Value::Bool(true))) => None,
        (Some(Value::Array(list)), None) if !list.is_empty() => {
            let mut ids = Vec::new();
            for item in list {
                let Some(n) = item
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(visible)
                else {
                    return bad("every spawn target must be a live workspace ID in this window");
                };
                ids.push(n);
            }
            ids.sort_unstable();
            ids.dedup();
            Some(ids)
        }
        _ => return bad("provide a nonempty array of workspace IDs, clear:true, or neither"),
    };
    let result = json!({"surface":surface,"workspaces":targets});
    match engine
        .runtime
        .child_terminals
        .set_spawn_targets(surface, targets)
    {
        Ok(receipt) => finish_mutation(core, id, receipt, result),
        Err(reason) => JsonRpcResponse::internal_error(id, reason),
    }
}

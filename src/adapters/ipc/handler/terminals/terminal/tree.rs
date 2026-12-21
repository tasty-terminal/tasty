//! `terminal.tree`: 기준 surface 또는 External 부모 키에서 본 child 트리.
//! 보이는 노드는 `runtime::child_graph::visible` 이 정하고 여기서는 응답 필드만 채운다.
//! 응답 형식은 docs/features/child-terminal/index.md 의 "트리 조회" 절에 있다.

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use serde_json::{Map, Value, json};
use tasty_ipc::protocol::JsonRpcResponse;

use super::super::super::pipeline::params::optional_parent;
use super::{liveness_fields, remote_child_fields};
use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::terminals::child_graph::{self, ChildGraph, Diagnostic, Node, NodeId};
use crate::runtime::terminals::child_terminal::ParentKey;

/// `open_surfaces` 는 라우터가 붙인 모든 창·parked 세션의 열린 surface 다. 없으면(헤드리스) 이 engine 의
/// 것을 쓴다. 다른 창에 열린 노드는 이 engine 이 관측하지 못하므로 상태 필드를 싣지 않는다.
pub(crate) fn handle_tree(
    engine: &mut EngineMut<'_>,
    id: Value,
    params: &Value,
    open_surfaces: Option<&HashSet<u32>>,
) -> JsonRpcResponse {
    // 인자 검사와 열린 기준 검사는 reconcile 앞에 둔다. 거절한 요청이 받은 창의 registry를 정리·저장하지 않게 한다.
    // 라우터는 찾지 못한 `workspace`를 포커스 창으로 보낸다. 그 창의 사본으로 답하지 않는다.
    match super::named_workspace_missing_here(&engine.as_ref(), params, &id) {
        Ok(None) => {}
        Ok(Some(target)) => {
            return JsonRpcResponse::invalid_params(
                id,
                format!(
                    "workspace '{target}' is not open in the window that received this request; \
                     check the name with `tasty list workspaces`"
                ),
            );
        }
        Err(error) => return error,
    }
    let base = match base_of(params, &id) {
        Ok(base) => base,
        Err(error) => return error,
    };
    let full_tree = match full_tree(params, &id) {
        Ok(value) => value,
        Err(error) => return error,
    };
    // 열린 surface는 workspace 트리(와 라우터가 붙인 모든 창의 목록)에서 나오고 registry를 보지 않으므로
    // reconcile 앞에서 계산해도 같다.
    let own = engine.live_surface_ids();
    let live = open_surfaces.unwrap_or(&own);
    if let NodeId::Local(surface) = base
        && !live.contains(&surface)
    {
        return JsonRpcResponse::invalid_params(id, format!("Surface {surface} not found"));
    }
    engine.reconcile_child_terminals();
    let relations = engine.runtime.child_terminals.relations();
    let graph = child_graph::visible(&relations, live, base, full_tree);
    JsonRpcResponse::success(id, response(engine, &own, &graph, full_tree))
}

/// Local-only callers keep the existing response shape. A mirror lookup waits on the attach pump.
pub(crate) fn route_tree(
    #[cfg_attr(
        not(feature = "gui"),
        expect(unused_variables, reason = "headless trees have no mirror client")
    )]
    core: &crate::app::services::AppServices,
    engine: &mut EngineMut<'_>,
    id: Value,
    params: &Value,
    live: Option<&HashSet<u32>>,
) -> JsonRpcResponse {
    let response = handle_tree(engine, id.clone(), params, live);
    #[cfg(feature = "gui")]
    if let Some(tree) = &response.result {
        let holders = tree["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                let sid = u32::try_from(n["id"].as_u64()?).ok()?;
                Some((sid, engine.live.occupancy.holder(sid)?))
            })
            .collect();
        let tree = tree.clone();
        let full = tree["full_tree"].as_bool() == Some(true);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(45);
        (engine.runtime.waker)();
        return core.reply_with_file(
            id.clone(),
            move || {
                let (data, pending) =
                    crate::remote::graph_hop::projection::expand(&tree, &holders, full);
                (!pending || std::time::Instant::now() >= until).then_some(data)
            },
            move |_, data| JsonRpcResponse::success(id, data),
        );
    }
    response
}

fn base_of(params: &Value, id: &Value) -> Result<NodeId, JsonRpcResponse> {
    let key = optional_parent(params, "surface", id)?.ok_or_else(|| {
        JsonRpcResponse::invalid_params(
            id.clone(),
            "missing 'surface' or 'parent_external' (the base of the tree)",
        )
    })?;
    NodeId::of_key(&key).map_err(|key| {
        JsonRpcResponse::invalid_params(
            id.clone(),
            format!("'parent_external' {key} is an attach key without an origin number"),
        )
    })
}

fn full_tree(params: &Value, id: &Value) -> Result<bool, JsonRpcResponse> {
    match params.get("full_tree") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(JsonRpcResponse::invalid_params(
            id.clone(),
            "'full_tree' must be a boolean",
        )),
    }
}

fn response(engine: &EngineMut<'_>, own: &HashSet<u32>, graph: &ChildGraph, full: bool) -> Value {
    let nodes: Vec<Value> = graph
        .nodes
        .iter()
        .map(|node| node_value(engine, own, node))
        .collect();
    let diagnostics: Vec<Value> = graph.diagnostics.iter().map(diagnostic_value).collect();
    json!({
        "base": id_value(&graph.base),
        "full_tree": full,
        "nodes": nodes,
        "diagnostics": diagnostics,
    })
}

/// 자식 항목이 있는 노드는 `terminal.children` 항목과 같은 필드를 싣는다.
fn node_value(engine: &EngineMut<'_>, own: &HashSet<u32>, node: &Node) -> Value {
    let mut item = Map::new();
    if let (NodeId::Local(surface), Some(entry)) = (&node.id, &node.entry) {
        if own.contains(surface) {
            item = liveness_fields(engine.child_liveness_with_live(*surface, own));
        }
        item.insert("index".into(), json!(entry.index));
        item.insert("role".into(), json!(entry.role));
        item.insert("nickname".into(), json!(entry.nickname));
        item.insert("cwd".into(), json!(entry.cwd));
        item.insert(
            "last_report_at".into(),
            json!(
                engine
                    .runtime
                    .child_terminals
                    .last_state_report_at(*surface)
            ),
        );
        remote_child_fields(*surface, &mut item);
    }
    let kind = match &node.id {
        NodeId::Local(_) => "surface",
        NodeId::External(_) => "external",
        NodeId::RemoteFrontier { origin, .. } => {
            item.insert("origin".into(), json!(origin));
            "remote"
        }
    };
    item.insert("id".into(), id_value(&node.id));
    item.insert("kind".into(), json!(kind));
    item.insert(
        "parent".into(),
        node.parent.as_ref().map_or(Value::Null, id_value),
    );
    Value::Object(item)
}

fn id_value(id: &NodeId) -> Value {
    match id {
        NodeId::Local(surface) => json!(surface),
        NodeId::External(key) | NodeId::RemoteFrontier { key, .. } => json!(key),
    }
}

fn diagnostic_value(diagnostic: &Diagnostic) -> Value {
    match diagnostic {
        Diagnostic::Cycle { child, parent } => {
            json!({ "kind": "cycle", "child": child, "parent": parent })
        }
        Diagnostic::ParentClosed { child, parent } => {
            json!({ "kind": "parent_closed", "child": child, "parent": parent })
        }
        Diagnostic::MalformedParent { child, parent } => {
            json!({ "kind": "malformed_parent", "child": child, "parent": parent })
        }
        Diagnostic::RegistryMismatch { child, parent } => {
            let parent = match parent {
                ParentKey::Surface(surface) => json!(surface),
                ParentKey::External(key) => json!(key),
            };
            json!({ "kind": "registry_mismatch", "child": child, "parent": parent })
        }
    }
}

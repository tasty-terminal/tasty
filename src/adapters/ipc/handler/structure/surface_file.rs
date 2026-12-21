//! 명시한 종류와 일치하는 파일 화면을 찾는다.

use crate::runtime::engine::engine_access::EngineRef;
use serde_json::{Value, json};

use tasty_ipc::protocol::JsonRpcResponse;

pub(crate) fn kind<'a>(params: &'a Value, id: &Value) -> Result<&'a str, JsonRpcResponse> {
    params
        .get("kind")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            JsonRpcResponse::invalid_params(id.clone(), "Missing required 'kind' parameter")
        })
}

pub fn handle_list(engine: &EngineRef<'_>, id: Value, kind: &str) -> JsonRpcResponse {
    let mut entries: Vec<Value> = Vec::new();
    for workspace in &engine.workspaces() {
        for pid in workspace.pane_layout().all_pane_ids() {
            if let Some(pane) = workspace.pane_layout().find_pane(pid) {
                for tab in &pane.tabs {
                    collect_files(engine, kind, tab.layout(), &mut entries);
                }
            }
        }
    }
    JsonRpcResponse::success(id, json!({ "entries": entries }))
}

fn collect_files(
    engine: &EngineRef<'_>,
    kind: &str,
    layout: &crate::model::SurfaceLayout,
    out: &mut Vec<Value>,
) {
    match layout {
        crate::model::SurfaceLayout::Leaf(surface) => {
            let Some(item) = engine
                .find_surface_by_id(surface.id)
                .filter(|item| item.kind() == kind)
            else {
                return;
            };
            let path = if let Some(mesh) =
                item.as_any()
                    .downcast_ref::<crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface>()
            {
                mesh.file.clone()
            } else {
                item.attach_content_info()
                    .and_then(|(_, _, path)| path)
                    .map(|p| p.to_string_lossy().into_owned())
            };
            if let Some(path) = path {
                out.push(json!({"surface_id":surface.id,"path":path}));
            }
        }
        crate::model::SurfaceLayout::Split { first, second, .. } => {
            collect_files(engine, kind, first, out);
            collect_files(engine, kind, second, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_finds_file_surfaces_without_executing_a_conversion() {
        use tasty_core::{DomainEvent as E, SurfaceSpec};
        let (_, mut owner) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(vec![
                E::CategoryCreated {
                    id: 0,
                    name: "normal".into(),
                    index: 0,
                },
                E::WorkspaceCreated {
                    id: 1,
                    name: "workspace".into(),
                    category: 0,
                    index: 0,
                    pane: 1,
                },
                E::TabCreated {
                    id: 1,
                    pane: 1,
                    index: 0,
                    name: "drawing".into(),
                    surface: SurfaceSpec {
                        id: 1,
                        kind: "drawing".into(),
                        data: None,
                    },
                },
            ]));
        owner.install_surface_object(
            1,
            Box::new(
                crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface::new(
                    1,
                    "drawing",
                    "org.example.drawing".into(),
                    "drawing".into(),
                    Some("/image.png".into()),
                ),
            ),
        );
        assert!(kind(&json!({}), &json!(1)).is_err());
        assert_eq!(
            handle_list(&owner.as_ref(), json!(1), "other").result,
            Some(json!({"entries":[]}))
        );
        let response = handle_list(&owner.as_ref(), json!(1), "drawing");
        assert_eq!(
            response.result,
            Some(json!({"entries":[{"surface_id":1,"path":"/image.png"}]}))
        );
    }
}

//! attach 점유를 터미널 출력·입력, mesh·문서 조회, 구조 변경과 파일 전송에 연결한다.
//! GUI와 헤드리스 메인 루프가 StreamHub의 수신 결과를 이 모듈에 전달한다.
mod attach_resize;
mod bulk;
mod client_release;
mod content_queries;
#[cfg(test)]
mod host_work_tests;
#[cfg(test)]
mod stream_contract;

pub(crate) use bulk::{
    append_bulk_transfer, begin_bulk_transfer, finalize_bulk_transfer, reject_bulk_transfer,
    resolve_bulk_transfer_dir,
};
pub(crate) use tasty_attach_host::router::reject_attach;

use tasty_utils::local_path::LocalPathExt as _;

use super::transfer_spool::Spool;
use crate::runtime::engine::engine_access::EngineMut;

use crate::runtime::engine::engine_access::EngineRef;
use std::collections::HashMap;

use crate::core::attach::{AttachClientId, AttachError};
use tasty_ipc::stream::{StreamControl, StreamFrame, StreamTag};
use tasty_ipc::stream_hub::{PushResult, StreamHub};
use tasty_model::{AttachSurfaceClass, SurfaceId};

#[cfg(feature = "gui")]
pub(crate) use attach_resize::answer_resize_on_engines;
#[cfg(not(feature = "gui"))]
pub(crate) use attach_resize::finish_resize_request;
#[cfg(feature = "gui")]
pub(crate) use content_queries::notify_markdown_changed;
pub(crate) use content_queries::{
    handle_git_query_request, handle_list_dir_request, handle_markdown_content_request,
    push_git_query_result, push_list_dir_result,
};

impl EngineMut<'_> {
    pub(crate) fn refresh_attach_presentation(
        &mut self,
        presentation: &dyn tasty_model::StructurePresentation,
    ) {
        self.remote.presentation = tasty_model::StructurePresentationSnapshot::capture(
            self.workspaces(),
            self.categories(),
            presentation,
        );
    }

    /// mesh surface는 PTY snapshot·tap 없이 점유와 attached 통지만 처리한다.
    /// 실제 구독은 후속 MeshContext 요청을 받은 App 계층에서 시작한다.
    fn attach_mesh_surface_for_stream(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
        hub: &StreamHub,
    ) {
        match self.live.occupancy.acquire(surface_id, client_id) {
            Ok(_) => {}
            Err(AttachError::SoftOccupied) => {
                reject_attach(hub, client_id, "already_attached", None);
                return;
            }
            Err(AttachError::AlreadyAttached { holder }) => {
                reject_attach(hub, client_id, "already_attached", Some(holder));
                return;
            }
            Err(_) => {
                reject_attach(hub, client_id, "lock_error", None);
                return;
            }
        }
        let attached = serde_json::json!({
            "event": "attached",
            "surface_id": surface_id,
            "kind": "mesh",
        });
        let attached_frame = StreamFrame::new(
            StreamTag::Control,
            serde_json::to_vec(&attached).unwrap_or_default(),
        );
        let _ = hub.push(client_id, attached_frame); // 손실·끊김 처리는 허브에 맡기고 여기서는 재전송하지 않는다.
        tracing::debug!("attach: mesh surface {surface_id} -> client {client_id}");
    }

    /// 점유 client의 mesh 구독·geometry·theme·focus 요청을 반영한다. 점유가 다르면 false다.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_attached_mesh_context(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
        width_px: u32,
        height_px: u32,
        pixels_per_point: f32,
        theme: Option<tasty_plugin_protocol::protocol::ThemeWire>,
        focused: bool,
        ime_cursor: bool,
        mesh_edit_relay: bool,
    ) -> bool {
        let Some(grant) = self.as_ref().attached_mesh_grant(surface_id, client_id) else {
            return false;
        };
        let Some(binding) = self
            .remote
            .notifier()
            .and_then(|hub| hub.client_binding(client_id))
        else {
            return false;
        };
        let Some(descriptor) = self.core.find_surface_by_id(surface_id) else {
            return false;
        };
        let activation = descriptor.activation_generation;
        self.remote.host.mesh_mirror.upsert(
            surface_id,
            client_id,
            grant,
            binding,
            activation,
            width_px,
            height_px,
            pixels_per_point,
            theme,
            focused,
        );
        self.remote
            .host
            .mesh_mirror
            .set_features(surface_id, ime_cursor, mesh_edit_relay);
        true
    }

    /// 점유를 확인한 뒤 전체 texture 재전송을 요청한다.
    pub fn apply_attached_mesh_full_resend(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
    ) -> bool {
        let Some(hub) = self.remote.notifier() else {
            return false;
        };
        if !self
            .as_ref()
            .attached_mesh_context_is_current(surface_id, &hub)
            || self
                .remote
                .host
                .mesh_mirror
                .get(surface_id)
                .is_none_or(|ctx| ctx.client_id != client_id)
        {
            return false;
        }
        self.remote.host.mesh_mirror.request_full_resend(surface_id)
    }

    /// 점유를 확인한 뒤 mesh mirror에서 온 입력을 쌓는다.
    pub fn apply_attached_mesh_input(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
        mut input: tasty_plugin_protocol::protocol::RawInputWire,
        mgr: Option<&mut crate::plugin::PluginManager>,
    ) -> bool {
        let Some(hub) = self.remote.notifier() else {
            return false;
        };
        if !self
            .as_ref()
            .attached_mesh_context_is_current(surface_id, &hub)
            || self
                .remote
                .host
                .mesh_mirror
                .get(surface_id)
                .is_none_or(|ctx| ctx.client_id != client_id)
        {
            return false;
        }
        self.remote
            .host
            .mesh_mirror
            .bind_edits(surface_id, mgr, &mut input.events);
        if self.remote.host.mesh_mirror.push_input(surface_id, input) {
            true
        } else {
            if let Some(ctx) = self.remote.host.mesh_mirror.get(surface_id) {
                hub.unregister_bound(client_id, &ctx.binding);
            }
            self.remote.host.mesh_mirror.remove(surface_id);
            false
        }
    }

    /// mirror에서 사용자가 읽은 attention을 지운다. 해당 workspace의 holder만 요청할 수 있다.
    /// 반환값은 대상과 점유가 맞았는지이며, 실제로 지운 레코드가 있었는지는 구별하지 않는다.
    pub fn apply_attached_attention_clear(
        &mut self,
        client_id: AttachClientId,
        remote_surface_id: u32,
    ) -> bool {
        let Some(ws) = self.live.occupancy.workspace_of_surface(remote_surface_id) else {
            return false;
        };
        if self.live.occupancy.workspace_holder(ws) != Some(client_id) {
            return false;
        }
        // 서버 surface에는 mirror의 해제 forward를 다시 쌓지 않는다.
        self.clear_attention(remote_surface_id);
        true
    }

    /// busy 폴링의 변화분을 attach client에 보낸다. Terminal tap 대신 기존 폴링 타이머를 사용한다.
    pub fn forward_busy_activity(&mut self, hub: &StreamHub) {
        for (client_id, surface_id, busy) in self.busy_activity_forwards() {
            let msg = StreamControl::Activity { surface_id, busy };
            let frame = StreamFrame::new(
                StreamTag::Control,
                serde_json::to_vec(&msg).unwrap_or_default(),
            );
            let _ = hub.push(client_id, frame); // 송신 실패에도 변화분 캐시는 갱신돼 같은 값은 다시 보내지 않는다.
        }
    }

    /// surface 소유 인스턴스의 attention 변화분을 mirror에 보낸다.
    /// mirror만으로는 서버 훅의 NeedsInput 등을 계산할 수 없다.
    pub fn forward_attention(&mut self, hub: &StreamHub) {
        for (client_id, surface_id, kind) in self.attention_forwards() {
            let msg = StreamControl::Attention {
                surface_id,
                kind: kind.map(|k| k.to_wire()),
            };
            let frame = StreamFrame::new(
                StreamTag::Control,
                serde_json::to_vec(&msg).unwrap_or_default(),
            );
            let _ = hub.push(client_id, frame); // 송신 실패에도 변화분 캐시는 갱신돼 같은 값은 다시 보내지 않는다.
        }
    }
}

/// file_name의 마지막 경로 요소를 dir 아래에 저장한다. 이름이 없으면 fallback_name을 쓴다.
/// 기존 파일을 덮어쓸 수 있으며 원자적 저장이나 symlink 검증은 하지 않는다.
/// 반환 경로가 절대경로인지는 전달한 dir에 달려 있다.
fn save_bulk_file(
    dir: &std::path::Path,
    file_name: &str,
    fallback_name: &str,
    bytes: Spool,
) -> Result<String, String> {
    let safe_name = std::path::Path::new(file_name)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| fallback_name.to_string());
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join_local(safe_name);
    bytes.save_to(&path)?;
    Ok(path.to_string_lossy().to_string())
}

impl tasty_attach_host::model::HostModel for EngineRef<'_> {
    type Classification = AttachSurfaceClass;
    fn owns(&self, target: tasty_attach_host::router::Target) -> bool {
        use tasty_attach_host::router::Target;
        match target {
            Target::Surface(surface) => self.core.has_surface(surface),
            Target::Workspace(workspace) => self.core.has_workspace(workspace),
        }
    }
    fn workspace_descriptor(
        &self,
        idx: usize,
        workspace_id: u32,
        class: &AttachSurfaceClass,
    ) -> tasty_ipc::stream::AttachedWorkspaceDescriptor {
        let (tree, surfaces) = self.build_workspace_tree_surfaces(idx, class);
        tasty_ipc::stream::AttachedWorkspaceDescriptor {
            workspace_id,
            name: self
                .core
                .workspace_at(idx)
                .expect("workspace index is valid")
                .name
                .clone(),
            tree,
            surfaces,
            stream_capabilities: descriptor_capabilities()
                .into_iter()
                .map(String::from)
                .collect(),
            pty_input: tasty_ipc::stream::local_pty_input().to_string(),
            // client는 이 값으로 원격 경로를 잇고 나눈다. 클라이언트 OS가 아니다.
            path_syntax: Some(
                tasty_utils::host_path::PathSyntax::local()
                    .wire()
                    .to_string(),
            ),
        }
    }
}

impl EngineRef<'_> {
    /// 초기 attach와 StructuralDelta가 공유하는 트리·surface 정보다.
    pub(crate) fn build_workspace_tree_surfaces(
        &self,
        idx: usize,
        class: &AttachSurfaceClass,
    ) -> (serde_json::Value, Vec<serde_json::Value>) {
        let ws = self
            .core
            .workspace_at(idx)
            .expect("workspace index is valid");
        let mut kinds: HashMap<u32, &'static str> = HashMap::new();
        let mut display_names: HashMap<u32, String> = HashMap::new();
        for id in ws.all_surface_ids() {
            if let Some(surface) = self.surface_object(id) {
                kinds.insert(id, surface.kind());
                display_names.insert(id, surface.display_name());
            }
        }
        let (mesh_whitelisted, mesh_rejected) =
            mesh_mirror_candidates(&self.runtime.surface_registry, class);
        let (content_whitelisted, content_rejected) =
            content_mirror_candidates(&self.runtime.surface_registry, class);

        let mut surfaces = Vec::new();
        for &sid in &class.terminals {
            let (cols, rows) = self
                .runtime
                .terminals
                .get(sid)
                .map(|t| (t.cols(), t.rows()))
                .unwrap_or((80, 24));
            surfaces.push(serde_json::json!({
                "remote_id": sid,
                "role": "terminal",
                "cols": cols,
                "rows": rows,
            }));
        }
        for (sid, kind, plugin_id) in &mesh_whitelisted {
            let display_name = display_names
                .get(sid)
                .cloned()
                .unwrap_or_else(|| kind.to_string());
            surfaces.push(serde_json::json!({
                "remote_id": sid,
                "role": "mesh",
                "kind": kind,
                "plugin_id": plugin_id,
                "display_name": display_name,
                // 소유 plugin의 선언. client는 이 값으로 포커스를 바탕과 띠 중 어느 쪽으로 보일지 정한다.
                "bed_focus": self.runtime.surface_registry.owner_capabilities(kind, plugin_id).bed_focus,
            }));
        }
        // Older peers only read root. A live grant also advertises navigation support.
        for (sid, root) in &class.explorers {
            let mut descriptor = serde_json::json!({
                "remote_id": sid,
                "role": "explorer",
                "root": root.to_string_lossy(),
            });
            if let Some(nav) = crate::remote::explorer_navigation::descriptor(self, *sid) {
                descriptor["explorer_navigation"] = serde_json::json!(nav);
            }
            surfaces.push(descriptor);
        }
        // 파일 내용은 별도 요청으로 받는다. file은 표시용 서버 경로이며 client의 로컬 파일 경로가 아니다.
        for (sid, kind, file) in &content_whitelisted {
            let display_name = display_names
                .get(sid)
                .cloned()
                .unwrap_or_else(|| kind.to_string());
            surfaces.push(serde_json::json!({
                "remote_id": sid,
                "role": crate::remote::mirror_role::CONTENT,
                "kind": kind,
                "file": file.as_ref().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
                "display_name": display_name,
            }));
        }
        for &sid in class
            .non_terminals
            .iter()
            .chain(mesh_rejected.iter())
            .chain(content_rejected.iter())
        {
            let kind = kinds.get(&sid).copied().unwrap_or("unknown");
            let mut desc = serde_json::json!({"remote_id":sid,"role":"placeholder","kind":kind});
            if matches!(kind, "workflow_graph" | "child_graph")
                && let Some(surface) = self.surface_object(sid)
            {
                desc["graph"] = surface.to_tree_json();
            }
            surfaces.push(desc);
        }
        self.project_html_entry_roles(ws.id, &mut surfaces);
        (
            ws.to_attach_tree_json(&self.observed_presentation(&self.remote.presentation)),
            surfaces,
        )
    }
}

/// model 크레이트는 앱의 등록부를 참조할 수 없어 여기서 mesh 후보를 다시 확인한다.
/// 그 kind가 같은 plugin 소유의 egui-mesh로 등록돼 있어야 한다. plugin ID 목록은 보지 않는다.
/// 반환값의 rejected는 비터미널 목록과 합쳐 placeholder로 처리해야 한다.
pub(crate) fn mesh_mirror_candidates<'a>(
    registry: &crate::runtime::surfaces::surface_registry::SurfaceKindRegistry,
    class: &'a AttachSurfaceClass,
) -> (Vec<(SurfaceId, &'a str, &'a str)>, Vec<SurfaceId>) {
    let mut whitelisted = Vec::new();
    let mut rejected = Vec::new();
    for (sid, kind, plugin_id) in &class.mesh_candidates {
        if crate::runtime::surfaces::surface_registry::egui_mesh::is_registered_egui_mesh_kind(
            registry, kind, plugin_id,
        ) {
            whitelisted.push((*sid, kind.as_str(), plugin_id.as_str()));
        } else {
            rejected.push(*sid);
        }
    }
    (whitelisted, rejected)
}

/// (허용한 (surface_id, kind, file) 목록, placeholder로 보낼 ID 목록).
type ContentMirrorSplit<'a> = (
    Vec<(SurfaceId, &'a str, Option<&'a std::path::Path>)>,
    Vec<SurfaceId>,
);

/// model이 수집한 content 후보 중 소유 plugin이 `mirror_content`를 선언한 kind만 원문으로 보낸다.
/// 다른 webview 계열 kind의 URL을 파일 경로로 취급하지 않는다. 거절된 ID는 placeholder로 처리한다.
pub(crate) fn content_mirror_candidates<'a>(
    registry: &crate::runtime::surfaces::surface_registry::SurfaceKindRegistry,
    class: &'a AttachSurfaceClass,
) -> ContentMirrorSplit<'a> {
    let mut whitelisted = Vec::new();
    let mut rejected = Vec::new();
    for (sid, kind, plugin_id, file) in &class.content_candidates {
        if registry.owner_capabilities(kind, plugin_id).mirror_content {
            whitelisted.push((*sid, kind.as_str(), file.as_deref()));
        } else {
            rejected.push(*sid);
        }
    }
    (whitelisted, rejected)
}

#[cfg(test)]
mod content_mirror_candidate_tests {
    use super::content_mirror_candidates;
    use crate::runtime::surfaces::surface_registry::SurfaceKindRegistry;
    use std::path::PathBuf;
    use tasty_model::AttachSurfaceClass;

    /// (plugin, kind, 선언) 목록을 remote kind로 등록한 등록부.
    fn registry(kinds: &[(&str, &str, serde_json::Value)]) -> SurfaceKindRegistry {
        let reg = SurfaceKindRegistry::new();
        for (plugin, kind, extra) in kinds {
            let mut decl = serde_json::json!({
                "kind": kind,
                "display_name_i18n_key": "surface.kind.markdown",
                "rendering": "webview",
            });
            decl.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let (sender, _receiver) = std::sync::mpsc::channel();
            crate::plugin_bridge::remote_kind::register_remote_kind(
                &reg,
                plugin,
                &serde_json::from_value(decl).unwrap(),
                sender,
            );
        }
        reg
    }

    #[test]
    fn content_mirror_candidates_follow_the_owner_declaration() {
        let none = serde_json::json!({});
        let reg = registry(&[
            (
                "com.tasty.markdown",
                "markdown",
                serde_json::json!({"mirror_content": true}),
            ),
            ("com.tasty.html", "html", none.clone()),
            (
                "com.example.notes",
                "notes",
                serde_json::json!({"mirror_content": true}),
            ),
        ]);
        let class = AttachSurfaceClass {
            content_candidates: vec![
                (
                    10,
                    "markdown".into(),
                    "com.tasty.markdown".into(),
                    Some(PathBuf::from("/proj/README.md")),
                ),
                (11, "html".into(), "com.tasty.html".into(), None),
                (
                    12,
                    "markdown".into(),
                    "com.thirdparty.markdown".into(),
                    Some(PathBuf::from("/x.md")),
                ),
                (
                    13,
                    "notes".into(),
                    "com.example.notes".into(),
                    Some(PathBuf::from("/n.txt")),
                ),
                (14, "unregistered".into(), "com.example.x".into(), None),
            ],
            ..Default::default()
        };
        let (whitelisted, rejected) = content_mirror_candidates(&reg, &class);
        assert_eq!(
            whitelisted,
            vec![
                (
                    10,
                    "markdown",
                    Some(std::path::Path::new("/proj/README.md"))
                ),
                (13, "notes", Some(std::path::Path::new("/n.txt"))),
            ]
        );
        assert_eq!(rejected, vec![11, 12, 14]);
    }

    #[test]
    fn a_markdown_surface_without_a_file_is_still_a_candidate() {
        let reg = registry(&[(
            "com.tasty.markdown",
            "markdown",
            serde_json::json!({"mirror_content": true}),
        )]);
        let class = AttachSurfaceClass {
            content_candidates: vec![(7, "markdown".into(), "com.tasty.markdown".into(), None)],
            ..Default::default()
        };
        let (whitelisted, rejected) = content_mirror_candidates(&reg, &class);
        assert_eq!(whitelisted, vec![(7, "markdown", None)]);
        assert!(rejected.is_empty());
    }
}

#[cfg(test)]
mod mesh_mirror_candidate_tests {
    use super::mesh_mirror_candidates;
    use crate::runtime::surfaces::surface_registry::SurfaceKindRegistry;
    use crate::runtime::surfaces::surface_registry::egui_mesh::register_egui_mesh_kind;
    use tasty_model::AttachSurfaceClass;
    use tasty_plugin_manifest::{HOST_API_VERSION, SurfaceKindDecl};

    fn decl(kind: &str) -> SurfaceKindDecl {
        serde_json::from_value(serde_json::json!({
            "kind": kind,
            "display_name_i18n_key": "surface.kind.markdown",
            "rendering": "egui-mesh",
        }))
        .unwrap()
    }

    #[test]
    fn mesh_mirror_candidates_follow_registration() {
        let reg = SurfaceKindRegistry::new();
        for (plugin, kind) in [
            ("com.tasty.image", "image"),
            ("com.example.demo", "demo"),
            ("com.example.widget", "widget"),
        ] {
            assert!(register_egui_mesh_kind(
                &reg,
                plugin,
                &decl(kind),
                HOST_API_VERSION
            ));
        }
        let class = AttachSurfaceClass {
            terminals: vec![1],
            non_terminals: vec![2],
            explorers: vec![],
            mesh_candidates: vec![
                (10, "image".to_string(), "com.tasty.image".to_string()),
                (11, "demo".to_string(), "com.example.demo".to_string()),
                (12, "widget".to_string(), "com.example.widget".to_string()),
                // 등록부에 없는 kind와 등록 소유자가 다른 후보는 mirror하지 않는다.
                (13, "markdown".to_string(), "com.tasty.markdown".to_string()),
                (14, "widget".to_string(), "com.example.other".to_string()),
            ],
            content_candidates: vec![],
        };
        let (whitelisted, rejected) = mesh_mirror_candidates(&reg, &class);
        let mut whitelisted_ids: Vec<u32> = whitelisted.iter().map(|(sid, _, _)| *sid).collect();
        whitelisted_ids.sort_unstable();
        let mut rejected_ids = rejected;
        rejected_ids.sort_unstable();
        assert_eq!(whitelisted_ids, vec![10, 11, 12]);
        assert_eq!(rejected_ids, vec![13, 14]);
    }
}

#[cfg(test)]
mod mesh_descriptor_display_name_tests {
    use crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface;

    pub(super) fn engine_with_mesh_surface(
        kind: &'static str,
        plugin_id: &str,
        display_name: &str,
    ) -> (crate::runtime::engine::engine_session::EngineSession, usize) {
        let term_waker: tasty_terminal::Waker = std::sync::Arc::new(|| {});
        let mut engine_session =
            crate::runtime::engine::engine_session::EngineSession::new(80, 24, term_waker).unwrap();
        let mut engine = engine_session.borrow_mut();
        let decl: tasty_plugin_manifest::SurfaceKindDecl =
            serde_json::from_value(serde_json::json!({
                "kind": kind,
                "display_name_i18n_key": "surface.kind.markdown",
                "rendering": "egui-mesh",
                "bed_focus": kind == "image",
            }))
            .unwrap();
        assert!(
            crate::runtime::surfaces::surface_registry::egui_mesh::register_egui_mesh_kind(
                &engine.runtime.surface_registry,
                plugin_id,
                &decl,
                tasty_plugin_manifest::HOST_API_VERSION,
            )
        );
        let surface: Box<dyn tasty_model::Surface> = Box::new(EguiMeshSurface::new(
            100,
            kind,
            plugin_id.to_string(),
            display_name.to_string(),
            Some("/docs/README.md".to_string()),
        ));
        let descriptor = tasty_model::SurfaceDescriptor::new(100, kind);
        let pane = tasty_model::Pane::new_with_surface(1, 1, display_name.to_string(), descriptor);
        let mut ws = tasty_model::Workspace::new_with_pane(1, "ws".to_string(), pane);
        ws.mirror = true;
        engine.push_mirror_workspace(ws);
        engine.install_surface_object(100, surface);
        let idx = engine.workspaces().len() - 1;
        (engine_session, idx)
    }

    #[test]
    fn a_withdrawn_owner_keeps_the_leaf_but_cannot_accept_mesh_input() {
        let (mut session, _) = engine_with_mesh_surface("image", "org.example.image", "x");
        let engine = session.borrow_mut();
        let grant = engine
            .live
            .occupancy
            .acquire_workspace(1, &[], &[100], 17)
            .unwrap();
        assert_eq!(
            engine.as_ref().attached_mesh_grant(100, 17),
            Some(grant.granted_seq)
        );
        engine
            .runtime
            .surface_registry
            .withdraw_plugin("org.example.image");
        assert_eq!(engine.as_ref().attached_mesh_grant(100, 17), None);
        let class = engine.classify_attach_surfaces(1);
        assert_eq!(class.non_terminals, [100]);
        assert!(engine.surface_object(100).is_some());
        assert_eq!(engine.live.occupancy.workspace_holder(1), Some(17));
    }

    #[test]
    fn image_mesh_descriptor_carries_real_display_name() {
        let (mut engine_session, idx) =
            engine_with_mesh_surface("image", "com.tasty.image", "screenshot.png");
        let engine = engine_session.borrow_mut();
        let class = engine.classify_attach_surfaces(
            engine
                .workspace_at(idx)
                .expect("workspace index is valid")
                .id,
        );
        let (_tree, surfaces) = engine.build_workspace_tree_surfaces(idx, &class);
        let mesh = surfaces
            .iter()
            .find(|s| s.get("role").and_then(|v| v.as_str()) == Some("mesh"))
            .expect("mesh surface descriptor 가 있어야 한다");
        assert_eq!(
            mesh.get("display_name").and_then(|v| v.as_str()),
            Some("screenshot.png"),
            "mesh 디스크립터의 display_name 은 실제 파일명이어야 한다 — kind 문자열(\"image\")로 대체되면 안 됨"
        );
    }

    #[test]
    fn image_and_custom_mesh_descriptors_also_carry_display_name() {
        for (kind, plugin_id, name) in [
            ("image", "com.tasty.image", "screenshot.png"),
            ("demo", "com.example.demo", "Demo"),
            ("widget", "com.example.widget", "Widget"),
        ] {
            let (mut engine_session, idx) = engine_with_mesh_surface(kind, plugin_id, name);
            let engine = engine_session.borrow_mut();
            let class = engine.classify_attach_surfaces(
                engine
                    .workspace_at(idx)
                    .expect("workspace index is valid")
                    .id,
            );
            let (_tree, surfaces) = engine.build_workspace_tree_surfaces(idx, &class);
            let mesh = surfaces
                .iter()
                .find(|s| s.get("role").and_then(|v| v.as_str()) == Some("mesh"))
                .unwrap_or_else(|| panic!("{kind} mesh surface descriptor 가 있어야 한다"));
            assert_eq!(
                mesh.get("display_name").and_then(|v| v.as_str()),
                Some(name),
                "{kind} mesh 디스크립터도 display_name 을 실어야 한다"
            );
        }
    }

    /// 서버는 소유 plugin이 선언한 `bed_focus`를 싣는다. client는 미지 kind를 `mesh`로 접어 자기
    /// 레지스트리로 이 값을 알 수 없다.
    #[test]
    fn mesh_descriptors_carry_the_owner_bed_focus() {
        for (kind, plugin_id, want) in [
            ("image", "com.tasty.image", true),
            ("demo", "com.example.demo", false),
            ("widget", "com.example.widget", false),
        ] {
            let (mut engine_session, idx) = engine_with_mesh_surface(kind, plugin_id, "x");
            let engine = engine_session.borrow_mut();
            let id = engine.workspace_at(idx).expect("workspace").id;
            let class = engine.classify_attach_surfaces(id);
            let (_tree, surfaces) = engine.build_workspace_tree_surfaces(idx, &class);
            let mesh = surfaces
                .iter()
                .find(|s| s.get("role").and_then(|v| v.as_str()) == Some("mesh"))
                .unwrap_or_else(|| panic!("{kind} mesh descriptor"));
            assert_eq!(
                mesh.get("bed_focus").and_then(|v| v.as_bool()),
                Some(want),
                "{kind}"
            );
        }
    }
}

impl crate::runtime::engine::engine_access::EngineMut<'_> {
    /// surface를 점유하고 화면 snapshot과 이후 출력을 보낸다. 거절하면 attach_error와 Detach를 보낸다.
    /// hub는 연결을 등록한 허브여야 한다. forwarder는 채널 EOF 또는 다음 push의 끊김 결과로 종료한다.
    pub fn attach_surface_for_stream(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
        hub: &StreamHub,
    ) {
        if !self.runtime.terminals.contains(surface_id)
            && !self.as_ref().is_surface_deferred(surface_id)
        {
            if let Some((kind, plugin_id)) = self.as_ref().find_mesh_surface_info(surface_id)
                && crate::runtime::surfaces::surface_registry::egui_mesh::is_registered_egui_mesh_kind(
                    &self.runtime.surface_registry,
                    &kind,
                    &plugin_id,
                )
            {
                self.attach_mesh_surface_for_stream(surface_id, client_id, hub);
                return;
            }
            reject_attach(hub, client_id, "not_found", None);
            return;
        }

        match self.live.occupancy.acquire(surface_id, client_id) {
            Ok(_) => {}
            Err(AttachError::SoftOccupied) => {
                reject_attach(hub, client_id, "already_attached", None);
                return;
            }
            Err(AttachError::AlreadyAttached { holder }) => {
                reject_attach(hub, client_id, "already_attached", Some(holder));
                return;
            }
            Err(_) => {
                reject_attach(hub, client_id, "lock_error", None);
                return;
            }
        }

        if !self.runtime.terminals.contains(surface_id) {
            if let Err(error) = self.live.occupancy.release(surface_id, client_id)
                && !matches!(error, AttachError::NotAttached)
            {
                tracing::warn!(
                    ?error,
                    surface_id,
                    client_id,
                    "could not release a failed attach"
                );
            }
            reject_attach(hub, client_id, "spawn_failed", None);
            return;
        }
        self.subscribe_terminal(surface_id, client_id, hub, false, true);

        tracing::debug!("attach: surface {surface_id} -> client {client_id}");
    }

    /// 점유한 surface의 PTY로 입력을 보낸다. 서버 로컬 입력 차단은 우회한다.
    /// 해당 점유나 터미널이 없으면 false다.
    pub fn feed_attached_input(&mut self, client_id: AttachClientId, bytes: &[u8]) -> bool {
        tasty_attach_host::terminal::write_input(
            &mut self.runtime.terminals,
            &self.live.occupancy,
            client_id,
            None,
            bytes,
        )
    }

    /// workspace의 모든 멤버를 점유하고 트리·surface 정보를 보낸다.
    /// 터미널에는 surface ID를 붙인 snapshot·출력·resize 전송을 등록한다.
    /// mesh·explorer·markdown은 각 role로, 지원하지 않는 종류는 placeholder로 보낸다.
    pub fn attach_workspace_for_stream(
        &mut self,
        workspace_id: u32,
        client_id: AttachClientId,
        hub: &StreamHub,
    ) -> bool {
        let Some(idx) = self.find_workspace_index_for_id(workspace_id) else {
            reject_attach(hub, client_id, "workspace_not_found", None);
            return false;
        };
        let class = self
            .classify_attach_surfaces(self.workspace_at(idx).expect("workspace index is valid").id);
        // 화면을 복제할 수 없는 멤버도 workspace 점유에 포함한다.
        let members: Vec<SurfaceId> = class
            .terminals
            .iter()
            .chain(class.non_terminals.iter())
            .chain(class.explorers.iter().map(|(sid, _)| sid))
            .chain(class.mesh_candidates.iter().map(|(sid, _, _)| sid))
            .chain(class.content_candidates.iter().map(|(sid, _, _, _)| sid))
            .copied()
            .collect();

        match self.live.occupancy.acquire_workspace(
            workspace_id,
            &class.terminals,
            &members,
            client_id,
        ) {
            Ok(_) => {}
            Err(AttachError::SoftOccupied) => {
                reject_attach(hub, client_id, "already_attached", None);
                return false;
            }
            Err(AttachError::AlreadyAttached { holder }) => {
                reject_attach(hub, client_id, "already_attached", Some(holder));
                return false;
            }
            Err(_) => {
                reject_attach(hub, client_id, "lock_error", None);
                return false;
            }
        }

        let descriptor = self.build_workspace_descriptor(idx, workspace_id, &class);
        let descriptor_frame = StreamFrame::new(
            StreamTag::Control,
            serde_json::to_vec(&descriptor).unwrap_or_default(),
        );
        if hub.push(client_id, descriptor_frame) != PushResult::Sent {
            return false;
        }
        let snapshot =
            serde_json::to_vec(&(&descriptor["tree"], &descriptor["surfaces"])).unwrap_or_default();
        self.remote
            .record_structure_sent(workspace_id, client_id, snapshot);

        for &sid in &class.terminals {
            self.tap_surface_for_stream(sid, client_id, hub);
        }

        let (mesh_whitelisted, _mesh_rejected) =
            mesh_mirror_candidates(&self.runtime.surface_registry, &class);
        let (content_whitelisted, content_rejected) =
            content_mirror_candidates(&self.runtime.surface_registry, &class);
        tracing::debug!(
            "attach: workspace {workspace_id} -> client {client_id} ({} terminals, {} mesh, {} content, {} placeholders)",
            class.terminals.len(),
            mesh_whitelisted.len(),
            content_whitelisted.len(),
            class.non_terminals.len()
                + (class.mesh_candidates.len() - mesh_whitelisted.len())
                + content_rejected.len(),
        );
        true
    }

    /// workspace 연결에 터미널 snapshot과 출력·resize tap을 등록한다.
    /// snapshot과 tap은 한 번의 잠금으로 걸어 그 사이 출력이 빠지지 않게 한다.
    /// Engine 소유 subscription은 원 grant·terminal generation·hub registration이 바뀌면 폐기한다.
    pub(crate) fn tap_surface_for_stream(
        &mut self,
        sid: SurfaceId,
        client_id: AttachClientId,
        hub: &StreamHub,
    ) {
        self.subscribe_terminal(sid, client_id, hub, true, false);
    }

    /// 해당 workspace를 점유한 client의 입력만 지정 터미널로 보낸다.
    pub fn feed_attached_workspace_input(
        &mut self,
        client_id: AttachClientId,
        remote_surface_id: u32,
        bytes: &[u8],
    ) -> bool {
        tasty_attach_host::terminal::write_input(
            &mut self.runtime.terminals,
            &self.live.occupancy,
            client_id,
            Some(remote_surface_id),
            bytes,
        )
    }

    /// 서버가 알아낸 cwd의 변화분을 mirror에 보낸다. mirror에는 조회할 로컬 PTY가 없다.
    pub fn forward_surface_cwd(&mut self, hub: &StreamHub) {
        for (client_id, surface_id, cwd) in self.surface_cwd_forwards() {
            let msg = StreamControl::Cwd { surface_id, cwd };
            let frame = StreamFrame::new(
                StreamTag::Control,
                serde_json::to_vec(&msg).unwrap_or_default(),
            );
            let _ = hub.push(client_id, frame); // 송신 실패에도 변화분 캐시는 갱신돼 같은 값은 다시 보내지 않는다.
        }
    }
}

impl crate::runtime::engine::engine_access::EngineMut<'_> {
    /// 서버가 관측한 전경 이름의 변화분을 mirror에 보낸다. mirror에는 조회할 로컬 PTY가 없다.
    pub fn forward_surface_foreground(&mut self, hub: &StreamHub) {
        for (client_id, surface_id, name) in self.surface_foreground_forwards() {
            let msg = StreamControl::Foreground { surface_id, name };
            let frame = StreamFrame::new(
                StreamTag::Control,
                serde_json::to_vec(&msg).unwrap_or_default(),
            );
            let _ = hub.push(client_id, frame); // 송신 실패에도 변화분 캐시는 갱신돼 같은 값은 다시 보내지 않는다.
        }
    }
}

impl crate::runtime::engine::engine_access::EngineMut<'_> {
    fn build_workspace_descriptor(
        &self,
        idx: usize,
        workspace_id: u32,
        class: &AttachSurfaceClass,
    ) -> serde_json::Value {
        serde_json::to_value(tasty_attach_host::model::HostModel::workspace_descriptor(
            &self.as_ref(),
            idx,
            workspace_id,
            class,
        ))
        .expect("descriptor fields are plain JSON values")
    }

    /// 초기 attach와 StructuralDelta가 공유하는 트리·surface 정보다.
    pub(crate) fn build_workspace_tree_surfaces(
        &self,
        idx: usize,
        class: &AttachSurfaceClass,
    ) -> (serde_json::Value, Vec<serde_json::Value>) {
        self.as_ref().build_workspace_tree_surfaces(idx, class)
    }
}

impl EngineRef<'_> {
    fn attached_mesh_grant(&self, surface: u32, client: u32) -> Option<u64> {
        // A workspace grant covers placeholders too. A client cannot turn
        // one into a mesh input target by sending a context directly.
        let object = self.surface_object(surface)?;
        let (kind, owner) = object.attach_mesh_info()?;
        if !crate::runtime::surfaces::surface_registry::egui_mesh::is_registered_egui_mesh_kind(
            &self.runtime.surface_registry,
            kind,
            owner,
        ) {
            return None;
        }
        let direct = self
            .live
            .occupancy
            .locks_snapshot()
            .into_iter()
            .find(|(id, _)| *id == surface)
            .map(|(_, grant)| grant);
        let grant = direct.or_else(|| {
            let workspace = self.live.occupancy.workspace_of_surface(surface)?;
            self.live
                .occupancy
                .workspaces_snapshot()
                .into_iter()
                .find(|(id, _)| *id == workspace)
                .map(|(_, grant)| grant)
        })?;
        (grant.holder == client && grant.ready).then_some(grant.granted_seq)
    }
    pub(crate) fn attached_mesh_context_is_current(&self, surface: u32, hub: &StreamHub) -> bool {
        self.remote
            .host
            .mesh_mirror
            .get(surface)
            .is_some_and(|ctx| {
                self.attached_mesh_grant(surface, ctx.client_id) == Some(ctx.grant)
                    && hub.matches_client_binding(ctx.client_id, &ctx.binding)
                    && self
                        .core
                        .find_surface_by_id(surface)
                        .is_some_and(|descriptor| {
                            descriptor.activation_generation == ctx.activation
                        })
            })
    }
}

mod descriptor;
use descriptor::descriptor_capabilities;

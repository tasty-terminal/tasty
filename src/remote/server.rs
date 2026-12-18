//! attach 점유를 터미널 출력·입력, mesh·문서 조회, 구조 변경과 파일 전송에 연결한다.
//! GUI와 헤드리스 메인 루프가 StreamHub의 수신 결과를 이 모듈에 전달한다.
mod attach_resize;
mod content_queries;
#[cfg(test)]
mod stream_contract;

pub(crate) use tasty_attach_host::router::reject_attach;

use tasty_utils::local_path::LocalPathExt as _;

use super::transfer_spool::{Spool, TransferOwner};
use crate::runtime::engine_access::EngineMut;

use crate::runtime::engine_access::EngineRef;
use std::collections::HashMap;

use crate::core::attach::{AttachClientId, AttachError};
use crate::model::{AttachSurfaceClass, SurfaceId, WorkspaceId};
use tasty_ipc::stream::{StreamControl, StreamFrame, StreamTag};
use tasty_ipc::stream_hub::{PushResult, StreamHub};

#[cfg(feature = "gui")]
pub(crate) use attach_resize::answer_resize_on_engines;
#[cfg(not(feature = "gui"))]
pub(crate) use attach_resize::finish_resize_request;
#[cfg(feature = "gui")]
pub(crate) use content_queries::notify_markdown_changed;
pub(crate) use content_queries::{
    handle_git_query_request, handle_list_dir_request, handle_markdown_content_request,
};

impl EngineMut<'_> {
    pub(crate) fn refresh_attach_presentation(
        &mut self,
        presentation: &dyn crate::model::StructurePresentation,
    ) {
        self.remote.presentation = crate::model::StructurePresentationSnapshot::capture(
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

/// 업로드 버퍼를 회수하고 이 engine의 workspace를 하나라도 점유한 client인지 확인한다.
/// 허용되면 캡처를 저장하고 서버 클립보드에 경로를 쓴 뒤 capture_result로 회신한다.
/// 헤드리스 서버는 이미지 클립보드가 없어 이 자리에서 저장까지 끝낸다. GUI 서버는 같은
/// 단계를 나눠 저장·디코딩·클립보드 게시를 App 의 이미지 worker 에서 실행한다.
#[cfg(not(feature = "gui"))]
pub(crate) fn finalize_capture_upload(
    engine: &mut EngineMut<'_>,
    core: &crate::app::services::AppServices,
    hub: &StreamHub,
    client_id: u32,
    upload_id: u64,
    file_name: &str,
) {
    let result = admit_capture_upload(engine, hub, client_id, upload_id)
        .and_then(|(_, bytes)| prepare_capture(capture_dir(), file_name, bytes))
        .map(|prepared| publish_capture(core.clipboard_arc().as_ref(), prepared));
    push_capture_result(hub, client_id, upload_id, result);
}

/// 업로드 버퍼를 회수하고, 요청한 client 가 workspace 를 점유하며 업로드를 시작한 연결·grant 가
/// 아직 유효한지 확인한다. 회수한 버퍼는 저장하지 않으면 drop 때 지워진다.
pub(crate) fn admit_capture_upload(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
    client_id: u32,
    upload_id: u64,
) -> Result<(TransferOwner, Spool), String> {
    let bytes = engine
        .remote
        .host
        .capture_uploads
        .take(client_id, upload_id);
    let is_holder = engine.live.occupancy.client_holds_workspace(client_id);
    match (is_holder, bytes) {
        (false, _) => Err("client does not hold a workspace attach".to_string()),
        (true, None) => Err("no uploaded bytes for this upload_id".to_string()),
        (true, Some((owner, bytes))) if owner.current(&engine.as_ref(), hub, client_id) => {
            Ok((owner, bytes))
        }
        (true, Some(_)) => Err("capture origin grant or registration retired".into()),
    }
}

/// capture_result 를 보낸다.
pub(crate) fn push_capture_result(
    hub: &StreamHub,
    client_id: u32,
    upload_id: u64,
    result: Result<SavedCapture, String>,
) {
    let payload = capture_result_payload(upload_id, result);
    let frame = StreamFrame::new(
        StreamTag::Control,
        serde_json::to_vec(&payload).unwrap_or_default(),
    );
    let _ = hub.push(client_id, frame); // 손실·끊김 처리는 허브에 맡기고 여기서는 재전송하지 않는다.
}

/// 저장한 캡처와 클립보드 게시 결과.
pub(crate) struct SavedCapture {
    pub(crate) path: String,
    copy: crate::ports::clipboard::CaptureCopy,
}

/// `capture_result` 회신. `ok` 는 경로 텍스트를 클립보드에 쓴 것을 뜻한다(옛 클라이언트와 같은 의미).
/// 이미지 게시 여부는 `image`(그리고 실패 사유 `image_reason`)로 따로 싣는다. 옛 서버는 `image` 를
/// 싣지 않으므로 클라이언트는 그 응답을 이미지까지 복사한 성공으로 읽지 않는다. 저장은 됐지만
/// 클립보드에 쓰지 못했으면 `ok:false` 와 함께 저장 `path` 를 싣는다.
fn capture_result_payload(
    upload_id: u64,
    result: Result<SavedCapture, String>,
) -> serde_json::Value {
    use crate::ports::clipboard::CaptureCopy;
    let (path, image, image_reason, reason) = match result {
        Ok(SavedCapture {
            path,
            copy: CaptureCopy::TextAndImage,
        }) => (Some(path), Some(true), None, None),
        Ok(SavedCapture {
            path,
            copy: CaptureCopy::TextOnly { image_error },
        }) => (Some(path), Some(false), Some(image_error), None),
        Ok(SavedCapture {
            path,
            copy: CaptureCopy::Failed { error },
        }) => (Some(path), None, None, Some(error)),
        Err(reason) => (None, None, None, Some(reason)),
    };
    tasty_ipc::stream::outbound::ServerReply::CaptureResult {
        upload_id,
        ok: reason.is_none(),
        path,
        image,
        image_reason,
        reason,
    }
    .into_value()
}

/// 저장하고 다시 읽어 디코딩까지 마친 캡처. 클립보드에는 아직 올리지 않았다.
pub(crate) struct PreparedCapture {
    path: String,
    image: Result<crate::ports::clipboard::ClipboardImage, String>,
}

/// 저장·재읽기·디코딩. 클립보드 소유와 무관하므로 어느 스레드에서 불러도 된다. 오래 걸리므로
/// GUI 서버는 이벤트 루프 밖(App 이미지 worker)에서 부른다. 저장 폴더는 호출자가 [`capture_dir`]로
/// 미리 정해 넘긴다. worker 스레드는 home 경로를 다시 읽지 않는다.
pub(crate) fn prepare_capture(
    dir: Option<std::path::PathBuf>,
    file_name: &str,
    bytes: Spool,
) -> Result<PreparedCapture, String> {
    let dir = dir.ok_or_else(|| "no tasty home directory".to_string())?;
    let path = save_bulk_file(&dir, file_name, "screenshot.png", bytes)?;
    let image = read_capture_image(std::path::Path::new(&path));
    Ok(PreparedCapture { path, image })
}

/// 경로 텍스트와 이미지를 클립보드에 올린다. 클립보드 기록에 실패해도 파일은 남는다. 호출한
/// 스레드가 클립보드 소유자가 될 수 있어 Windows GUI 서버는 이벤트 루프에서 부른다.
pub(crate) fn publish_capture(
    clipboard: &dyn crate::ports::clipboard::ClipboardSystem,
    prepared: PreparedCapture,
) -> SavedCapture {
    let PreparedCapture { path, image } = prepared;
    let copy = crate::ports::clipboard::publish_text_with_image(
        clipboard,
        &path,
        image.as_ref().map_err(String::as_str),
    );
    SavedCapture { path, copy }
}

/// 원격 캡처를 저장하는 서버 폴더.
pub(crate) fn capture_dir() -> Option<std::path::PathBuf> {
    crate::paths::tasty_home().map(|h| h.join_local("screenshots"))
}

#[cfg(feature = "gui")]
fn read_capture_image(
    path: &std::path::Path,
) -> Result<crate::ports::clipboard::ClipboardImage, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("reading the saved capture failed: {e}"))?;
    crate::clipboard::capture_image::decode_png(bytes)
}

/// 헤드리스 빌드에는 시스템 클립보드가 없어 이미지를 준비하지 않는다.
#[cfg(not(feature = "gui"))]
fn read_capture_image(
    _path: &std::path::Path,
) -> Result<crate::ports::clipboard::ClipboardImage, String> {
    Err("headless build has no image clipboard".into())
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

pub(crate) fn default_bulk_transfer_dir() -> Option<std::path::PathBuf> {
    crate::paths::tasty_home().map(|h| h.join_local("transfers"))
}

/// 설정 경로가 비어 있으면 기본 transfers 폴더를 쓴다. begin의 사용량 계산과 commit 저장이 공유한다.
pub(crate) fn resolve_bulk_transfer_dir(
    settings: &tasty_settings::Settings,
) -> Option<std::path::PathBuf> {
    let configured = settings.remote_transfer.dir.trim();
    if configured.is_empty() {
        default_bulk_transfer_dir()
    } else {
        tasty_utils::path_resolve::resolve_path(configured).ok()
    }
}

/// 바로 아래 일반 파일의 크기만 더한다. 디렉터리 읽기 실패는 0, 개별 항목·metadata 오류는 건너뛴다.
pub(crate) fn dir_used_bytes(dir: &std::path::Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// 포화 덧셈 결과가 상한보다 큰지 확인한다. 같으면 허용하므로 상한이 u64::MAX면 포화값도 허용된다.
fn exceeds_capacity(used: u64, incoming: u64, max_bytes: u64) -> bool {
    used.saturating_add(incoming) > max_bytes
}

/// 저장 폴더의 사용량과 total_size로 begin을 허용할지 결정한다. 초과하면 등록 없이 거절한다.
/// 동시 전송의 미저장 바이트를 예약하거나 commit 때 다시 용량을 검사하지 않는다.
pub(crate) fn begin_bulk_transfer(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
    client_id: u32,
    transfer_id: u64,
    filename: String,
    total_size: u64,
) {
    let Some(dir) = resolve_bulk_transfer_dir(&engine.runtime.settings) else {
        reject_bulk_transfer(
            hub,
            client_id,
            transfer_id,
            "transfer directory unavailable",
        );
        return;
    };
    let max_bytes = engine
        .runtime
        .settings
        .remote_transfer
        .max_mb
        .saturating_mul(1024 * 1024);
    let used = dir_used_bytes(&dir);
    if exceeds_capacity(used, total_size, max_bytes) {
        tracing::warn!(
            "bulk transfer: capacity exceeded (used={used}, incoming={total_size}, max={max_bytes}) — rejecting begin"
        );
        reject_bulk_transfer(hub, client_id, transfer_id, "capacity exceeded");
        return;
    }
    let Some(owner) = TransferOwner::capture(&engine.as_ref(), hub, client_id, true) else {
        reject_bulk_transfer(
            hub,
            client_id,
            transfer_id,
            "bulk origin is no longer attached",
        );
        return;
    };
    if let Err(error) =
        engine
            .remote
            .host
            .bulk_transfers
            .begin(client_id, transfer_id, filename, total_size, owner)
    {
        reject_bulk_transfer(hub, client_id, transfer_id, &error);
    }
}

/// 연결에 지정된 bulk_workspace를 누군가 점유하고 있는지 확인한 뒤 저장하고 경로를 회신한다.
/// bulk client 자체의 점유나 SSH 연결의 동일성을 여기서 확인하지는 않는다.
/// dir가 없으면 저장할 수 없으며 클립보드는 변경하지 않는다.
pub(crate) fn finalize_bulk_transfer(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
    client_id: u32,
    transfer_id: u64,
    bulk_workspace: WorkspaceId,
    dir: Option<std::path::PathBuf>,
) {
    let authorized = engine
        .live
        .occupancy
        .workspace_holder(bulk_workspace)
        .is_some();
    // 권한 확인에 실패해도 버퍼를 회수해 큰 업로드가 메모리에 남지 않게 한다.
    let taken = engine
        .remote
        .host
        .bulk_transfers
        .take(client_id, transfer_id);
    let result = if !authorized {
        Err("bound workspace has no active holder".to_string())
    } else {
        match (taken, dir) {
            (None, _) => Err("no uploaded bytes for this transfer_id".to_string()),
            (Some(_), None) => Err("transfer directory unavailable".to_string()),
            (Some((filename, owner, bytes)), Some(d))
                if owner.current(&engine.as_ref(), hub, client_id) =>
            {
                save_bulk_file(&d, &filename, "bulk-file", bytes)
            }
            (Some(_), Some(_)) => Err("bulk origin grant or registration retired".into()),
        }
    };
    let reply = match result {
        Ok(path) => StreamControl::BulkResult {
            transfer_id,
            ok: true,
            path: Some(path),
            reason: None,
        },
        Err(reason) => StreamControl::BulkResult {
            transfer_id,
            ok: false,
            path: None,
            reason: Some(reason),
        },
    };
    let frame = StreamFrame::new(
        StreamTag::Control,
        serde_json::to_vec(&reply).unwrap_or_default(),
    );
    let _ = hub.push(client_id, frame); // 손실·끊김 처리는 허브에 맡기고 여기서는 재전송하지 않는다.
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
    registry: &crate::runtime::surface_registry::SurfaceKindRegistry,
    class: &'a AttachSurfaceClass,
) -> (Vec<(SurfaceId, &'a str, &'a str)>, Vec<SurfaceId>) {
    let mut whitelisted = Vec::new();
    let mut rejected = Vec::new();
    for (sid, kind, plugin_id) in &class.mesh_candidates {
        if crate::runtime::surface_registry::egui_mesh::is_registered_egui_mesh_kind(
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
    registry: &crate::runtime::surface_registry::SurfaceKindRegistry,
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
    use crate::model::AttachSurfaceClass;
    use crate::runtime::surface_registry::SurfaceKindRegistry;
    use std::path::PathBuf;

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
    use crate::model::AttachSurfaceClass;
    use crate::runtime::surface_registry::SurfaceKindRegistry;
    use crate::runtime::surface_registry::egui_mesh::register_egui_mesh_kind;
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
    use crate::runtime::egui_mesh_surface::EguiMeshSurface;

    pub(super) fn engine_with_mesh_surface(
        kind: &'static str,
        plugin_id: &str,
        display_name: &str,
    ) -> (crate::runtime::engine_session::EngineSession, usize) {
        let term_waker: tasty_terminal::Waker = std::sync::Arc::new(|| {});
        let mut engine_session =
            crate::runtime::engine_session::EngineSession::new(80, 24, term_waker).unwrap();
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
            crate::runtime::surface_registry::egui_mesh::register_egui_mesh_kind(
                &engine.runtime.surface_registry,
                plugin_id,
                &decl,
                tasty_plugin_manifest::HOST_API_VERSION,
            )
        );
        let surface: Box<dyn crate::model::Surface> = Box::new(EguiMeshSurface::new(
            100,
            kind,
            plugin_id.to_string(),
            display_name.to_string(),
            Some("/docs/README.md".to_string()),
        ));
        let descriptor = crate::model::SurfaceDescriptor::new(100, kind);
        let pane = crate::model::Pane::new_with_surface(1, 1, display_name.to_string(), descriptor);
        let mut ws = crate::model::Workspace::new_with_pane(1, "ws".to_string(), pane);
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

#[cfg(test)]
mod bulk_capacity_tests {
    use super::{dir_used_bytes, exceeds_capacity};
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn relative_transfer_folder_uses_the_launch_directory() {
        let mut settings = tasty_settings::Settings::default();
        settings.remote_transfer.dir = " incoming ".into();
        let folder = super::resolve_bulk_transfer_dir(&settings).unwrap();
        assert!(folder.is_absolute() && folder.ends_with("incoming"));
        settings.remote_transfer.dir = "https://example.org".into();
        assert!(super::resolve_bulk_transfer_dir(&settings).is_none());
    }

    #[test]
    fn dir_used_bytes_sums_top_level_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join_local("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(dir.path().join_local("b.bin"), vec![0u8; 250]).unwrap();
        let sub = dir.path().join_local("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join_local("c.bin"), vec![0u8; 999]).unwrap();
        assert_eq!(dir_used_bytes(dir.path()), 350);
    }

    #[test]
    fn dir_used_bytes_missing_dir_is_zero() {
        let missing = std::path::Path::new("/nonexistent/tasty/transfers/xyz");
        assert_eq!(dir_used_bytes(missing), 0);
    }

    #[test]
    fn capacity_boundary_equal_is_allowed() {
        assert!(!exceeds_capacity(400, 100, 500));
        assert!(!exceeds_capacity(0, 500, 500));
        assert!(!exceeds_capacity(500, 0, 500));
    }

    #[test]
    fn capacity_boundary_over_is_rejected() {
        assert!(exceeds_capacity(400, 101, 500));
        assert!(exceeds_capacity(0, 501, 500));
    }

    #[test]
    fn capacity_saturates_on_overflow() {
        assert!(exceeds_capacity(u64::MAX, 1, 500));
        assert!(exceeds_capacity(u64::MAX - 1, 100, 1_000_000));
    }
}

impl crate::runtime::engine_access::EngineMut<'_> {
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
                && crate::runtime::surface_registry::egui_mesh::is_registered_egui_mesh_kind(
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

impl crate::runtime::engine_access::EngineMut<'_> {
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

impl crate::runtime::engine_access::EngineMut<'_> {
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
        if !crate::runtime::surface_registry::egui_mesh::is_registered_egui_mesh_kind(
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

fn reject_bulk_transfer(hub: &StreamHub, client: u32, transfer: u64, reason: &str) {
    let Some(binding) = hub.client_binding(client) else {
        return;
    };
    let reply = StreamControl::BulkResult {
        transfer_id: transfer,
        ok: false,
        path: None,
        reason: Some(reason.into()),
    };
    hub.push_bound(
        client,
        &binding,
        StreamFrame::new(
            StreamTag::Control,
            serde_json::to_vec(&reply).unwrap_or_default(),
        ),
    );
}
pub(crate) fn append_bulk_transfer(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
    client: u32,
    transfer: u64,
    seq: u32,
    bytes: &[u8],
) -> bool {
    let accepted =
        TransferOwner::capture(&engine.as_ref(), hub, client, true).is_some_and(|owner| {
            engine
                .remote
                .host
                .bulk_transfers
                .append(client, transfer, seq, bytes, &owner)
        });
    if !accepted {
        reject_bulk_transfer(
            hub,
            client,
            transfer,
            "bulk transfer rejected: stale origin, invalid sequence/length, or spool failure",
        );
        if let Some(binding) = hub.client_binding(client) {
            hub.unregister_bound(client, &binding);
        }
        engine.remote.host.bulk_transfers.clear_client(client);
    }
    accepted
}
pub(crate) fn append_capture_upload(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
    client: u32,
    upload: u64,
    bytes: &[u8],
    now: std::time::Instant,
) {
    let accepted =
        TransferOwner::capture(&engine.as_ref(), hub, client, false).is_some_and(|owner| {
            engine
                .remote
                .host
                .capture_uploads
                .append(client, upload, bytes, now, owner)
        });
    if !accepted {
        if let Some(binding) = hub.client_binding(client) {
            let response = capture_result_payload(
                upload,
                Err("capture transfer origin or spool unavailable".into()),
            );
            hub.push_bound(
                client,
                &binding,
                StreamFrame::new(
                    StreamTag::Control,
                    serde_json::to_vec(&response).unwrap_or_default(),
                ),
            );
            hub.unregister_bound(client, &binding);
        }
        engine.remote.host.capture_uploads.clear_client(client);
    }
}

#[cfg(test)]
mod capture_result_tests {
    use super::{SavedCapture, capture_result_payload};
    use crate::ports::clipboard::CaptureCopy;

    fn saved(copy: CaptureCopy) -> Result<SavedCapture, String> {
        Ok(SavedCapture {
            path: "/home/u/.tasty/screenshots/a.png".into(),
            copy,
        })
    }

    #[test]
    fn the_reply_separates_text_and_image_scope() {
        let both = capture_result_payload(3, saved(CaptureCopy::TextAndImage));
        assert_eq!(both["upload_id"], 3);
        assert_eq!(both["ok"], true);
        assert_eq!(both["image"], true);

        let text_only = capture_result_payload(
            4,
            saved(CaptureCopy::TextOnly {
                image_error: "PNG decode failed".into(),
            }),
        );
        assert_eq!(text_only["ok"], true);
        assert_eq!(text_only["image"], false);
        assert_eq!(text_only["image_reason"], "PNG decode failed");

        // 저장은 했지만 클립보드에 쓰지 못했다. 경로를 함께 알린다.
        let failed = capture_result_payload(
            5,
            saved(CaptureCopy::Failed {
                error: "no clipboard".into(),
            }),
        );
        assert_eq!(failed["ok"], false);
        assert_eq!(failed["path"], "/home/u/.tasty/screenshots/a.png");
        assert_eq!(failed["reason"], "no clipboard");
        assert!(failed.get("image").is_none());

        let rejected = capture_result_payload(6, Err("not a holder".into()));
        assert_eq!(rejected["ok"], false);
        assert!(rejected.get("path").is_none());
    }
}

fn descriptor_capabilities() -> Vec<&'static str> {
    // These describe the server protocol, including headless hosts, not its local renderer.
    // The notification sound one is GUI-only: only GUI dispatch turns terminal events into
    // notifications, so a headless server leaves those sounds to the mirror.
    let mut capabilities = vec![
        tasty_ipc::stream::RESIZE_ACK_CAPABILITY,
        tasty_ipc::stream::RESIZE_REDRAW_CAPABILITY,
        tasty_ipc::stream::MESH_EDIT_CAPABILITY,
        tasty_ipc::mesh_input::CAPABILITY,
        tasty_ipc::stream::INPUT_ACK_CAPABILITY,
        tasty_ipc::stream::INPUT_RECEIPT_CAPABILITY,
        tasty_ipc::stream::WORKSPACE_CLOSE_CAPABILITY,
        tasty_ipc::stream::SPLIT_PLACEMENT_CAPABILITY,
        tasty_ipc::stream::FILE_WORKSPACE_CAPABILITY,
        tasty_ipc::stream::INHERIT_CWD_CAPABILITY,
        tasty_ipc::explorer_op::CAPABILITY,
        tasty_ipc::favorites::CAPABILITY,
        tasty_ipc::agent_child::CAPABILITY,
        tasty_ipc::terminal_read::CAPABILITY,
        tasty_ipc::graph_hop::CAPABILITY,
        tasty_ipc::graph_hop::WORKFLOW_CAPABILITY,
        tasty_ipc::file_download::CAPABILITY,
        tasty_ipc::html_transfer::CAPABILITY,
        tasty_ipc::html_transfer::VIEWER_CAPABILITY,
        tasty_ipc::html_transfer::RESOURCE_CAPABILITY,
        tasty_ipc::html_http::CAPABILITY,
        tasty_ipc::html_http::HTTPS_CAPABILITY,
        tasty_ipc::html_http::RELOAD_CAPABILITY,
    ];
    if cfg!(feature = "gui") {
        capabilities.push(tasty_ipc::stream::NOTIFICATION_SOUND_CAPABILITY);
    }
    capabilities
}

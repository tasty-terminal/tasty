//! Engine-scoped remote session resources. They are not local journal facts.
#[cfg(feature = "gui")]
mod explorer;
#[cfg(feature = "gui")]
mod transfer;

use crate::core::attach::AttachClientId;
use crate::core::state::AttentionKind;
use crate::core::state::RemoteCwd;
#[cfg(feature = "gui")]
use crate::core::state::{AttachMeshContextForward, PendingImageUpload};
use tasty_ipc::stream::{StreamFrame, StreamTag};

/// mirror workspace 가 붙은 원격 Tasty. 탐색기 진행 표시와 쓰기를 거절하는 이유에 이름을 쓴다.
#[cfg(feature = "gui")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExplorerRemoteHost {
    pub(crate) favorites_allowed: bool,
    pub(crate) syntax: tasty_remote::remote_path_syntax::RemoteSyntax,
    pub(crate) label: String,
    /// 연결돼 있지만 그 서버가 원격 쓰기를 알리지 않았다(옛 Tasty).
    pub(crate) needs_update: bool,
}

/// mirror workspace가 어디에 붙어 있는지. 상태바·핸들러 picker·링크 툴팁의 원격 위치 표시가 읽는다.
#[cfg(feature = "gui")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MirrorLocation {
    /// 이 연결은 서버가 알린 문법이 없어 원격 경로 모양을 따른다.
    pub(crate) guess_paths: bool,
    /// 호스트 글자(`ClientSessionState::host_text`). 비면 화면이 `Remote` 낱말을 쓴다.
    pub(crate) host: String,
    /// 연결이 끊겨 다시 연결하는 중이다. 화면은 원격 색을 빼고 상태어를 붙인다.
    pub(crate) reconnecting: bool,
    /// The retry window elapsed or no retry was scheduled.
    pub(crate) stopped: bool,
}

/// 원격으로 보낸 캡처를 붙여넣을 수 있는 동안의 기록.
#[cfg(feature = "gui")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MirrorCapturePaste {
    /// 캡처를 시작할 때의 로컬 클립보드 지문. 달라지면 사용자가 그 뒤에 새로 복사한 것이다.
    pub(crate) clipboard_before: u64,
    /// 원격 저장 경로. 원격이 회신하기 전에는 없다.
    pub(crate) remote_path: Option<String>,
}

#[cfg(feature = "gui")]
impl MirrorCapturePaste {
    /// 캡처 뒤 로컬 클립보드가 그대로면 붙여넣을 원격 경로다.
    pub(crate) fn path_for(&self, clipboard_now: u64) -> Option<&str> {
        (self.clipboard_before == clipboard_now)
            .then_some(self.remote_path.as_deref())
            .flatten()
    }
}

/// 원격 explorer 칸의 쓰기를 거절하는 이유. 옛 Tasty 면 업데이트를 안내하고, 연결 정보가 없으면
/// (연결이 끊기는 중) 원격 탐색기에서 지원하지 않는다는 문구를 쓴다.
#[cfg(feature = "gui")]
pub(crate) fn explorer_write_refusal(host: Option<&ExplorerRemoteHost>) -> String {
    match host {
        // 프로필 이름이 없는 attach(빈 호스트)는 자리표시 없는 문구다.
        Some(host) if host.needs_update && host.label.is_empty() => {
            crate::i18n::t("explorer.remote.write_needs_update_no_host").to_string()
        }
        Some(host) if host.needs_update => {
            crate::i18n::t_fmt("explorer.remote.write_needs_update", &host.label)
        }
        _ => crate::i18n::t("explorer.state.remote_write_unsupported").to_string(),
    }
}

pub(crate) struct RemoteState {
    pub(crate) host: HostState,
    pub(crate) client: ClientState,
    pub(crate) presentation: crate::model::StructurePresentationSnapshot,
}
/// State of the workspaces provided to other peers, independent of socket direction.
pub(crate) struct HostState {
    #[cfg(feature = "gui")]
    pub(crate) html_entry_hosts: std::collections::HashSet<u32>,
    pub(crate) html_http: crate::remote::html_http_host::HttpHost,
    pub(crate) html_transfers: crate::remote::html_transfer::HtmlTransfers,
    pub(crate) attach_subscriptions:
        std::collections::HashMap<(u32, u32), super::subscription::Subscription>,
    notifier: Option<tasty_ipc::stream_hub::StreamHub>,
    structure_changed: std::collections::BTreeSet<u32>,
    pub(crate) pending_workspace_taps:
        std::collections::HashMap<u32, (u32, tasty_terminal::ResourceGeneration)>,
    pub(crate) pending_structure_replies: std::collections::BTreeMap<u64, u32>,
    /// 서버의 mesh 구독 상태. 실제 전송은 PluginManager를 가진 GUI·헤드리스 계층이 맡는다.
    pub(crate) mesh_mirror: crate::remote::mesh_mirror::MeshMirrorRegistry,
    /// GUI·헤드리스 attach 서버가 공유하는 캡처 업로드 버퍼.
    pub(crate) capture_uploads: crate::remote::capture_upload::CaptureUploadRegistry,
    /// 전용 bulk 연결의 (client_id, transfer_id)별 메타데이터·바이트 버퍼.
    pub(crate) bulk_transfers: crate::remote::bulk_transfer::BulkTransferRegistry,
    /// busy 전송 후보를 마지막으로 만든 (holder, 값). 송신 성공 기록은 아니다.
    /// holder도 비교해야 같은 값으로 점유자가 바뀌어도 새 client에 초기 상태를 보낸다.
    pub(crate) last_forwarded_busy:
        std::collections::HashMap<u32, (crate::core::attach::AttachClientId, bool)>,
    /// attention 전송 후보의 (holder, kind). None은 해제이며 송신 성공과는 별개다.
    pub(crate) last_forwarded_attention: std::collections::HashMap<
        u32,
        (crate::core::attach::AttachClientId, Option<AttentionKind>),
    >,
    /// cwd 전송 후보의 (holder, 값). 같은 값이어도 holder가 바뀌면 새 후보를 만든다.
    pub(crate) last_forwarded_cwd:
        std::collections::HashMap<u32, (crate::core::attach::AttachClientId, Option<String>)>,
    /// 전경 이름 전송 후보의 (holder, 값). 같은 값이어도 holder가 바뀌면 새 후보를 만든다.
    pub(crate) last_forwarded_foreground:
        std::collections::HashMap<u32, (crate::core::attach::AttachClientId, Option<String>)>,
    /// workspace별로 holder에 보낸 마지막 트리·surface 직렬화 값. 구조 변경 표시는 다른
    /// workspace의 확정에도 찍히므로, 같은 holder에 같은 트리를 다시 보내지 않는 데 쓴다.
    last_structure_sent: std::collections::HashMap<u32, (AttachClientId, Vec<u8>)>,
}
/// Local views of workspaces provided by another peer.
pub(crate) struct ClientState {
    /// 저장된 원격 행의 연결 토큰. 행을 닫거나 사용자가 끊으면 바꿔 진행 중인 연결을 낡게 만든다.
    pub(crate) row_tokens: std::collections::HashMap<u32, std::sync::Arc<()>>,
    /// 저장된 원격 행의 연결 상태 이름. App이 매 회차 채우고 `workspace.list`가 읽는다.
    pub(crate) row_states: std::collections::HashMap<u32, &'static str>,
    /// 저장된 원격 행의 화면 표지에 필요한 사실. App이 `row_states`와 함께 채운다.
    #[cfg(feature = "gui")]
    pub(crate) row_views: std::collections::HashMap<u32, RowView>,
    /// client가 조립한 mesh frame을 로컬 surface ID로 보관한다. 서버 구독 상태와는 별개다.
    #[cfg(feature = "gui")]
    pub(crate) attach_mesh_frames: crate::remote::mesh_frames::AttachMeshFrameStore,
    /// IPC가 요청한 GUI attach 대기열(포트, 원격 workspace, 결과를 받을 run, 연결 레코드 파일).
    /// 처리 후 사용자의 선택을 옮기지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) pending_gui_attach: Vec<(u16, u32, u64, Option<std::path::PathBuf>)>,
    /// 캡처 시점에 정한 mirror workspace. None이면 로컬 클립보드에 기록한다.
    /// 캡처 도중 포커스가 바뀌어도 업로드 대상은 바뀌지 않는다. 대기열 목적지는 mirror가 없다.
    #[cfg(feature = "gui")]
    pub(crate) pending_screenshot_captures: Vec<(
        Option<u32>,
        std::sync::Weak<()>,
        crate::app::screenshot::screenshot_capture::CaptureDestination,
    )>,
    /// mirror 이미지 붙여넣기 요청. App이 업로드하고 저장 경로를 미리 정한 surface로 보낸다.
    #[cfg(feature = "gui")]
    pub(crate) pending_image_uploads: Vec<PendingImageUpload>,
    /// mirror workspace별 마지막 스크린샷 단축키 결과. 붙여넣기는 로컬 클립보드를 읽으므로
    /// 원격 클립보드에만 올라간 캡처를 여기서 찾아 원격 경로를 입력한다.
    #[cfg(feature = "gui")]
    pub(crate) mirror_capture_pastes: std::collections::HashMap<u32, MirrorCapturePaste>,
    /// 로컬 터미널 이미지 붙여넣기의 저장 요청. App 이 worker 에 넘기고 완료 때 경로를 입력한다.
    #[cfg(feature = "gui")]
    pub(crate) pending_image_saves: Vec<crate::app::files::image_jobs::paste::PendingImageSave>,
    /// 원격 실행 요청과 사용자 선택 보정 태그. anchor는 로컬 ID이며 전송 직전에 원격 ID로 바꾼다.
    /// 로컬 mirror ID별 최신 resize 목표. 로컬에 먼저 적용하지 않고 서버 echo를 기다린다.
    #[cfg(feature = "gui")]
    pub(crate) pending_resize_forward:
        std::collections::HashMap<u32, (usize, usize, tasty_model::banner_kind::BannerOrigin)>,
    /// mirror에서 실제 attention을 지웠을 때의 로컬 ID를 모아 서버에 해제를 요청한다.
    pub(crate) pending_attention_clear_forward: std::collections::HashSet<u32>,
    /// 원격 디렉터리 조회 요청만 담는다. 응답은 MirrorEvent로 따로 들어온다.
    #[cfg(feature = "gui")]
    pub(crate) pending_list_dir_forward: Vec<crate::core::PendingListDirForward>,
    /// 서버가 원격 explorer 파일 작업을 받는 mirror workspace(로컬 ID). App 이 연결 상태에서 맞춘다.
    #[cfg(feature = "gui")]
    pub(crate) explorer_writable: std::collections::HashSet<u32>,
    /// mirror workspace(로컬 ID)마다 붙은 원격 Tasty. App 이 연결 상태에서 맞춘다.
    #[cfg(feature = "gui")]
    pub(crate) explorer_hosts: std::collections::HashMap<u32, ExplorerRemoteHost>,
    /// 화면용 사본이다. 로컬 사용자 설정에는 기록하지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) remote_favorites:
        std::collections::HashMap<u32, Vec<crate::core::explorer_favorites::ExplorerFavorite>>,
    #[cfg(feature = "gui")]
    pub(crate) pending_favorites: Vec<(
        crate::runtime::surfaces::surface_binding::SurfaceBinding,
        tasty_ipc::favorites::Change,
    )>,
    /// 로컬 mirror ID → 서버 workspace ID. 표시 이름과 서버 ID를 분리한다.
    #[cfg(feature = "gui")]
    pub(crate) mirror_workspace_ids: std::collections::HashMap<u32, u32>,
    /// mirror workspace(로컬 ID)마다 원격 위치 표시 값. App 이 연결 상태에서 맞춘다.
    #[cfg(feature = "gui")]
    pub(crate) mirror_locations: std::collections::HashMap<u32, MirrorLocation>,
    /// 마지막 서버 descriptor와 연결. 클라이언트의 탐색 경로와 분리한다.
    #[cfg(feature = "gui")]
    pub(crate) explorer_sources: explorer::MirrorExplorers,
    /// 원격 Git 조회 요청. 응답은 MirrorEvent로 따로 들어온다.
    #[cfg(feature = "gui")]
    pub(crate) pending_git_query_forward: Vec<crate::core::PendingGitQueryForward>,
    /// 원격 markdown 원문 조회 요청. 응답은 MirrorEvent로 따로 들어온다.
    #[cfg(feature = "gui")]
    pub(crate) pending_markdown_content_forward: Vec<crate::core::PendingMarkdownContentForward>,
    /// texture 복구가 필요한 로컬 surface ID. 전송 때 원격 ID로 바꾼다.
    #[cfg(feature = "gui")]
    pub(crate) pending_mesh_full_resend_forward: std::collections::HashSet<u32>,
    /// 로컬 mesh surface별 최신 geometry·theme·focus. 같은 surface의 변경은 합친다.
    #[cfg(feature = "gui")]
    pub(crate) pending_mesh_context_forward:
        std::collections::HashMap<u32, AttachMeshContextForward>,
    /// 로컬 mesh surface별 누적 입력. App이 원격으로 보낸다.
    #[cfg(feature = "gui")]
    pub(crate) pending_mesh_input_forward: std::collections::HashMap<
        u32,
        (
            std::time::Instant,
            tasty_plugin_protocol::protocol::RawInputWire,
        ),
    >,
    /// 원격에서 받은 busy 상태. 로컬 폴링이 집합을 교체하므로 별도로 보관한다.
    pub(crate) mirror_busy_surfaces: std::collections::HashSet<u32>,
    /// 원격 surface의 cwd. 두 호스트의 파일시스템이 달라 로컬 Path로 해석하지 않는다.
    pub(crate) mirror_surface_cwd: std::collections::HashMap<u32, RemoteCwd>,
    /// 원격 surface의 전경 프로세스 이름과 세대. 로컬 폴링이 덮어쓰지 않도록 별도로 보관한다.
    pub(crate) mirror_foreground: crate::core::state::MirrorForegrounds,
}

impl RemoteState {
    pub(crate) fn new() -> Self {
        Self {
            host: HostState {
                #[cfg(feature = "gui")]
                html_entry_hosts: Default::default(),
                html_transfers: Default::default(),
                html_http: Default::default(),
                attach_subscriptions: Default::default(),
                notifier: None,
                structure_changed: Default::default(),
                pending_workspace_taps: Default::default(),
                pending_structure_replies: Default::default(),
                mesh_mirror: crate::remote::mesh_mirror::MeshMirrorRegistry::default(),
                capture_uploads: crate::remote::capture_upload::CaptureUploadRegistry::new(),
                bulk_transfers: crate::remote::bulk_transfer::BulkTransferRegistry::new(),
                last_forwarded_busy: std::collections::HashMap::new(),
                last_forwarded_attention: std::collections::HashMap::new(),
                last_forwarded_cwd: std::collections::HashMap::new(),
                last_forwarded_foreground: std::collections::HashMap::new(),
                last_structure_sent: std::collections::HashMap::new(),
            },
            client: ClientState {
                row_tokens: Default::default(),
                row_states: Default::default(),
                #[cfg(feature = "gui")]
                row_views: Default::default(),
                #[cfg(feature = "gui")]
                attach_mesh_frames: crate::remote::mesh_frames::AttachMeshFrameStore::default(),
                #[cfg(feature = "gui")]
                pending_gui_attach: Vec::new(),
                #[cfg(feature = "gui")]
                pending_screenshot_captures: Vec::new(),
                #[cfg(feature = "gui")]
                pending_image_uploads: Vec::new(),
                #[cfg(feature = "gui")]
                pending_image_saves: Vec::new(),
                #[cfg(feature = "gui")]
                mirror_capture_pastes: std::collections::HashMap::new(),
                #[cfg(feature = "gui")]
                pending_resize_forward: std::collections::HashMap::new(),
                pending_attention_clear_forward: std::collections::HashSet::new(),
                #[cfg(feature = "gui")]
                pending_list_dir_forward: Vec::new(),
                #[cfg(feature = "gui")]
                explorer_writable: std::collections::HashSet::new(),
                #[cfg(feature = "gui")]
                explorer_hosts: std::collections::HashMap::new(),
                #[cfg(feature = "gui")]
                remote_favorites: Default::default(),
                #[cfg(feature = "gui")]
                pending_favorites: Vec::new(),
                #[cfg(feature = "gui")]
                mirror_workspace_ids: Default::default(),
                #[cfg(feature = "gui")]
                mirror_locations: std::collections::HashMap::new(),
                #[cfg(feature = "gui")]
                explorer_sources: Default::default(),
                #[cfg(feature = "gui")]
                pending_git_query_forward: Vec::new(),
                #[cfg(feature = "gui")]
                pending_markdown_content_forward: Vec::new(),
                #[cfg(feature = "gui")]
                pending_mesh_full_resend_forward: std::collections::HashSet::new(),
                #[cfg(feature = "gui")]
                pending_mesh_context_forward: std::collections::HashMap::new(),
                #[cfg(feature = "gui")]
                pending_mesh_input_forward: std::collections::HashMap::new(),
                mirror_busy_surfaces: std::collections::HashSet::new(),
                mirror_surface_cwd: std::collections::HashMap::new(),
                mirror_foreground: Default::default(),
            },
            presentation: Default::default(),
        }
    }
}

impl RemoteState {
    pub(crate) fn set_notifier(&mut self, hub: tasty_ipc::stream_hub::StreamHub) {
        self.host.notifier = Some(hub);
    }
    pub(crate) fn notifier(&self) -> Option<tasty_ipc::stream_hub::StreamHub> {
        self.host.notifier.clone()
    }
    pub(crate) fn structure_reply_pending(&self, workspace: u32) -> bool {
        self.host
            .pending_structure_replies
            .values()
            .any(|value| *value == workspace)
    }
    pub(crate) fn mark_structure_changed(&mut self, id: u32) {
        self.host.structure_changed.insert(id);
    }
    pub(crate) fn clear_structure_changed(&mut self, id: u32) {
        self.host.structure_changed.remove(&id);
    }
    /// `snapshot`은 `(tree, surfaces)`의 직렬화 값이다. 초기 attach와 두 delta 경로가 같은 형식을 쓴다.
    pub(crate) fn structure_already_sent(
        &self,
        workspace: u32,
        holder: AttachClientId,
        snapshot: &[u8],
    ) -> bool {
        self.host
            .last_structure_sent
            .get(&workspace)
            .is_some_and(|(sent_to, sent)| *sent_to == holder && sent == snapshot)
    }
    pub(crate) fn record_structure_sent(
        &mut self,
        workspace: u32,
        holder: AttachClientId,
        snapshot: Vec<u8>,
    ) {
        self.host
            .last_structure_sent
            .insert(workspace, (holder, snapshot));
    }
    pub(crate) fn forget_structure_sent(&mut self, workspace: u32) {
        self.host.last_structure_sent.remove(&workspace);
    }
    pub(crate) fn forget_client_structures(&mut self, holder: AttachClientId) {
        self.host
            .last_structure_sent
            .retain(|_, (sent_to, _)| *sent_to != holder);
    }
    pub(crate) fn take_structure_changed(&mut self) -> Vec<u32> {
        let (held, ready): (Vec<_>, Vec<_>) = std::mem::take(&mut self.host.structure_changed)
            .into_iter()
            .partition(|id| self.structure_reply_pending(*id));
        self.host.structure_changed.extend(held);
        ready
    }
    /// Control 사유와 Detach를 넣고 등록을 끝낸 뒤, 통지를 큐에 넣었는지 반환한다.
    /// 들어간 프레임은 뒤이은 연결 정리가 버리지 않고, writer는 큐를 다 쓰면 소켓을 닫는다
    /// ([`StreamHub::end_with`](tasty_ipc::stream_hub::StreamHub::end_with)). 큐에 넣었다는 뜻이며
    /// 전달 보장은 아니다. 앞선 쓰기가 실패하거나 기한에 걸리면 통지는 쓰이지 않는다. Control을 못
    /// 넣었으면 남은 큐를 버리고 닫으므로 holder는 통지 없이 끊김만 본다. 어느 경우든 점유 해제는
    /// 되돌리지 않는다. 연결이 이미 없으면 false다.
    ///
    /// `attached`는 holder 점유의 준비 표시(`AttachLock::ready`)다. 서버는 첫 Control
    /// (`attached_workspace`·`attached`)을 이 holder의 송신 큐에 넣기 직전에 이 표시를 세운다
    /// (`attach_activation::poll`. 터미널이 아닌 surface는 점유를 잡은 같은 호출에서 바로 보낸다). 그래서 참이면 이 통지는 큐에서 첫 Control 뒤에 서고, client에 아직
    /// 닿지 않았어도 `force_detached`가 맞다. 거짓이면 큐에 첫 Control이 없으므로 첫 Control이 될 이
    /// 통지는 `attach_error`여야 하고 그 사유로 거절한다([`unattached_refusal`]).
    pub(crate) fn notify_detached(
        &self,
        holder: AttachClientId,
        reason: &str,
        attached: bool,
    ) -> bool {
        let Some(hub) = &self.host.notifier else {
            return false;
        };
        let payload = if attached {
            serde_json::to_vec(&tasty_ipc::stream::ForceDetachedControl {
                reason: reason.to_string(),
            })
        } else {
            // `reject_attach`와 같은 바이트(정렬한 키)로 보낸다.
            serde_json::to_vec(
                &tasty_ipc::stream::outbound::ServerReply::AttachError {
                    reason: unattached_refusal(reason),
                    holder: None,
                }
                .into_value(),
            )
        }
        .unwrap_or_default();
        let frames = vec![
            StreamFrame::new(StreamTag::Control, payload),
            StreamFrame::new(StreamTag::Detach, Vec::new()),
        ];
        match hub.end_with(holder, frames) {
            Some(2) => true,
            Some(1) => {
                tracing::warn!(
                    "attach: holder {holder} 에 Detach를 넣지 못했다. 통지를 쓴 뒤 연결을 닫는다"
                );
                true
            }
            Some(_) => {
                tracing::warn!(
                    "attach: holder {holder} 에 force_detached 통지를 넣지 못해 통지 없이 연결을 닫는다"
                );
                false
            }
            None => false,
        }
    }
}

/// 첫 Control 전에 점유가 풀린 holder에게 보내는 `attach_error` 사유. 점유한 workspace가 사라진 정리는
/// 연결된 뒤라면 client가 다시 붙어 받을 `workspace_not_found`이고, 그 밖의 강제 끊기는
/// [`ATTACH_REJECTED_FORCE_DETACHED`](tasty_ipc::stream::ATTACH_REJECTED_FORCE_DETACHED)다.
fn unattached_refusal(force_detach_reason: &str) -> &'static str {
    if force_detach_reason == tasty_ipc::stream::FORCE_DETACH_WORKSPACE_GONE {
        "workspace_not_found"
    } else {
        tasty_ipc::stream::ATTACH_REJECTED_FORCE_DETACHED
    }
}

#[cfg(feature = "gui")]
impl RemoteState {
    /// This runs on the App thread before exposing a replacement connection. Queued local-ID
    /// requests still refer to the retired mapping and must not be resolved through the new one.
    /// The plugin already holds the ids of the queued markdown content requests, so those come
    /// back as (request_id, local surface) for the caller to end.
    pub(crate) fn discard_connection_requests(
        &mut self,
        mapping: &std::collections::HashMap<u32, u32>,
        workspace: u32,
    ) -> Vec<(u64, u32)> {
        let ids: std::collections::HashSet<u32> = mapping.values().copied().collect();
        self.client
            .pending_resize_forward
            .retain(|id, _| !ids.contains(id));
        self.client
            .pending_mesh_context_forward
            .retain(|id, _| !ids.contains(id));
        self.client
            .pending_mesh_input_forward
            .retain(|id, _| !ids.contains(id));
        self.client
            .pending_mesh_full_resend_forward
            .retain(|id| !ids.contains(id));
        self.client
            .pending_attention_clear_forward
            .retain(|id| !ids.contains(id));
        self.client
            .pending_list_dir_forward
            .retain(|request| request.local_ws_id != workspace);
        self.client
            .pending_git_query_forward
            .retain(|request| !ids.contains(&request.local_surface_id));
        let mut unsent_markdown = Vec::new();
        self.client
            .pending_markdown_content_forward
            .retain(|request| {
                let keep = !ids.contains(&request.local_surface_id);
                if !keep {
                    unsent_markdown.push((request.request_id, request.local_surface_id));
                }
                keep
            });
        self.client
            .pending_image_uploads
            .retain(|request| request.mirror_ws_id != workspace);
        self.client
            .pending_screenshot_captures
            .retain(|(target, _, _)| *target != Some(workspace));
        unsent_markdown
    }
}

impl RemoteState {
    /// Dispose only ephemeral observations and queued sends for a removed local identity.
    /// Connection ownership and other surfaces in the same session remain intact.
    pub(crate) fn forget_surface_observations(&mut self, id: u32) {
        self.host
            .attach_subscriptions
            .retain(|(surface, _), _| *surface != id);
        self.host.mesh_mirror.remove(id);
        self.host.last_forwarded_busy.remove(&id);
        self.host.last_forwarded_attention.remove(&id);
        self.host.last_forwarded_cwd.remove(&id);
        self.host.last_forwarded_foreground.remove(&id);
        self.client.pending_attention_clear_forward.remove(&id);
        #[cfg(feature = "gui")]
        {
            self.client.explorer_sources.remove(id);
            self.client.pending_resize_forward.remove(&id);
            self.client.pending_mesh_context_forward.remove(&id);
            self.client.pending_mesh_input_forward.remove(&id);
            self.client.pending_mesh_full_resend_forward.remove(&id);
            self.client
                .pending_git_query_forward
                .retain(|request| request.local_surface_id != id);
            self.client
                .pending_markdown_content_forward
                .retain(|request| request.local_surface_id != id);
        }
    }
}

#[cfg(feature = "gui")]
impl crate::runtime::engine::engine_access::EngineMut<'_> {
    pub(crate) fn publish_explorer_navigation(&self, id: u32) {
        if let Some(panel) = self
            .surface_object(id)
            .and_then(|s| s.as_any().downcast_ref::<crate::model::ExplorerPanel>())
        {
            self.remote.client.explorer_sources.publish(panel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RemoteState;

    #[cfg(feature = "gui")]
    #[test]
    fn retiring_a_mirror_does_not_discard_host_updates_with_the_same_id() {
        let mut remote = RemoteState::new();
        remote
            .client
            .pending_attention_clear_forward
            .extend([17, 18]);
        remote.host.last_forwarded_busy.insert(17, (3, true));
        remote.mark_structure_changed(42);
        let discarded = remote.discard_connection_requests(&[(99, 17)].into(), 42);
        assert!(discarded.is_empty());
        assert_eq!(remote.client.pending_attention_clear_forward, [18].into());
        assert_eq!(remote.host.last_forwarded_busy.get(&17), Some(&(3, true)));
        assert_eq!(remote.take_structure_changed(), vec![42]);
    }

    /// 호스트 자리를 가진 탐색기 원격 문구는 호스트 글자가 비면(프로필 이름이 없는 attach) 자리표시 없는
    /// `_no_host` 문구를 고르고, 이름이 있으면 그 이름을 넣는다. 127.0.0.1:<port> 는 어디에도 없다.
    #[cfg(feature = "gui")]
    #[test]
    fn the_explorer_remote_sentences_pick_the_no_host_form_for_an_empty_host() {
        use super::{ExplorerRemoteHost, explorer_write_refusal};
        use crate::adapters::ui::menus::dialog::renaming_line;
        use crate::adapters::ui::surface::explorer::create::remote_waiting;
        let host = |label: &str, needs_update| ExplorerRemoteHost {
            favorites_allowed: false,
            label: label.into(),
            syntax: tasty_remote::remote_path_syntax::RemoteSyntax::Unknown,
            needs_update,
        };
        // 옛 Tasty: 이름이 있으면 이름을 넣고, 비면 호스트 없는 안내다.
        assert_eq!(
            explorer_write_refusal(Some(&host("build-eu", true))),
            "Update Tasty on build-eu to change remote files."
        );
        assert_eq!(
            explorer_write_refusal(Some(&host("", true))),
            "Update remote Tasty to change remote files."
        );
        // 옛 Tasty가 아니거나 연결 정보가 없으면 호스트와 관계없이 미지원 문구다.
        let unsupported = crate::i18n::t("explorer.state.remote_write_unsupported");
        assert_eq!(explorer_write_refusal(Some(&host("", false))), unsupported);
        assert_eq!(explorer_write_refusal(None), unsupported);
        // 새 항목 줄의 대기 툴팁.
        assert_eq!(
            remote_waiting(Some(&host("build-eu", false))),
            "Waiting for build-eu"
        );
        assert_eq!(
            remote_waiting(Some(&host("", false))),
            "Waiting for remote Tasty"
        );
        // 이름 바꾸기 팝업의 대기 줄.
        assert_eq!(renaming_line("build-eu"), "Renaming on build-eu…");
        assert_eq!(renaming_line(""), "Renaming remotely…");
    }

    #[test]
    fn a_sent_structure_is_skipped_only_for_the_same_holder_and_value() {
        let mut remote = RemoteState::new();
        assert!(!remote.structure_already_sent(7, 1, b"tree-a"));
        remote.record_structure_sent(7, 1, b"tree-a".to_vec());
        assert!(remote.structure_already_sent(7, 1, b"tree-a"));
        assert!(!remote.structure_already_sent(7, 1, b"tree-b"));
        assert!(!remote.structure_already_sent(7, 2, b"tree-a"));
        assert!(!remote.structure_already_sent(8, 1, b"tree-a"));
        remote.record_structure_sent(8, 2, b"tree-b".to_vec());
        remote.forget_client_structures(1);
        assert!(!remote.structure_already_sent(7, 1, b"tree-a"));
        assert!(remote.structure_already_sent(8, 2, b"tree-b"));
        remote.forget_structure_sent(8);
        assert!(!remote.structure_already_sent(8, 2, b"tree-b"));
    }
}

/// 저장된 원격 행의 연결 팝업과 표지가 상태 이름 밖에서 읽는 사실.
#[cfg(feature = "gui")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RowView {
    /// 사용자가 직접 끊은 행이다. 원격 Tasty 가 끊은 행은 아니다.
    pub(crate) user_disconnected: bool,
    /// 이번 실행에서 원격 Tasty 가 이 행을 강제로 끊었다. 저장하지 않는다.
    pub(crate) force_detached: bool,
    /// 이 행이 끊긴 것은 아니고 연결 대상의 강제 끊김 표지·보류로만 막혔다(같은 원격 workspace 의 다른
    /// 행이 끊겼거나 재시작 뒤 저장 표지가 남았다).
    pub(crate) held: bool,
    /// 이번 실행에서 연결돼 있던 동안 원격 workspace 가 다른 곳에서 닫혔다. 저장하지 않는다.
    pub(crate) closed_elsewhere: bool,
    /// 연결을 시도하기 시작한 시각. 시도 중이 아니면 없다. 행 로딩 표시의 시작점이다.
    pub(crate) trying_since: Option<std::time::Instant>,
}

//! Bind outgoing requests to the original remote session and surface.

#[cfg(test)]
mod tests;
// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "forward/tests/markdown_deadline_tests.rs"]
mod markdown_deadline_tests;

use super::deliver_git_query_result;
use super::navigation::pending_op_focus_for;
use super::resources::{markdown_content_failure, push_markdown_content_result};
use super::wire::send_control_frame;
use crate::app::App;
use crate::ipc::stream::{AttachRequest, InheritCwd, StreamControl, StreamTag, StructuralOp};
use crate::runtime::engine::engine_session::EngineId;
use crate::state::attach_pending::QueryConsumer;
use std::collections::HashMap;
use tasty_remote::client_session::{AttachClientSession, SessionState, SharedFrameSender};

impl App {
    /// 로컬 구조 변경 큐를 원격으로 보내며 결과는 회신과 delta로 적용한다.
    /// resize 요청만 전송한다. 로컬 mirror grid는 서버의 Resize 회신으로 갱신한다.
    pub(crate) fn dispatch_pending_resize_forwards(&mut self) {
        for (local_sid, cols, rows, origin) in self.take_resize_forwards() {
            self.forward_one_resize(local_sid, cols, rows, origin);
        }
    }

    fn forward_one_resize(
        &mut self,
        local_sid: u32,
        cols: usize,
        rows: usize,
        origin: tasty_model::banner_kind::BannerOrigin,
    ) {
        let Some((sess, remote_sid)) =
            find_mirror_session_and_remote_id(&mut self.remote.sessions, local_sid, "resize")
        else {
            return;
        };
        if !sess.state.resize_sync.should_send(remote_sid, cols, rows) {
            return;
        }
        let payload = serde_json::to_vec(&StreamControl::ClientResize {
            surface_id: remote_sid,
            cols,
            rows,
        })
        .unwrap_or_default();
        if let Err(e) = sess.send_frame(StreamTag::Control, payload) {
            tracing::warn!("resize forward: 전송 큐가 닫혀 요청을 보내지 못했다: {e}");
            return;
        }
        let now = std::time::Instant::now();
        sess.state
            .resize_sync
            .note_sent_from(remote_sid, cols, rows, now, origin);
    }

    /// 목록 요청을 원격으로 보낸다. 세션이 없으면 폐기하며 소비자는 자체 timeout으로 실패 처리한다.
    pub(crate) fn dispatch_pending_list_dir_forwards(&mut self) {
        let mut pending: Vec<crate::core::PendingListDirForward> = Vec::new();
        for engine in self.engines_mut().windows_and_pending() {
            pending.append(&mut engine.remote.client.pending_list_dir_forward);
        }
        for req in pending {
            if let Err(e) =
                self.send_list_dir_request(req.local_ws_id, req.request_id, &req.dir, req.consumer)
            {
                tracing::warn!(
                    "list_dir_request send 실패 (mirror ws {}, request {}): {e}",
                    req.local_ws_id,
                    req.request_id
                );
            }
        }
    }

    /// 원격 git 요청을 보낼 수 없으면 플러그인에 즉시 실패 결과를 전달한다.
    pub(crate) fn dispatch_pending_git_query_forwards(&mut self) {
        let mut pending: Vec<crate::core::PendingGitQueryForward> = Vec::new();
        for engine in self.engines_mut().windows_and_pending() {
            pending.append(&mut engine.remote.client.pending_git_query_forward);
        }
        for req in pending {
            let send_result = self.send_git_query_request(&req);
            if send_result.is_ok()
                && let Some(consumer) = req.consumer
                && self.popup_belongs_to(consumer, req.requester.as_deref())
            {
                self.begin_query_wait(
                    req.local_surface_id,
                    req.request_id,
                    req.admitted,
                    QueryConsumer::Git(consumer),
                );
            }
            if let Err(e) = send_result {
                tracing::warn!(
                    "git_query_request send 실패 (local surface {}, request {}): {e}",
                    req.local_surface_id,
                    req.request_id
                );
                if let Some(requester) = &req.requester {
                    let kind = req.kind.as_wire_str();
                    self.fail_git_query(requester, req.request_id, kind, &e.to_string());
                }
            }
        }
    }

    /// 원격 원문 요청을 보낼 수 없으면 플러그인에 즉시 실패 결과를 전달한다.
    /// 보낸 뒤 회신 없이 마감을 지난 요청도 이 회차에 실패로 끝낸다.
    pub(crate) fn dispatch_pending_markdown_content_forwards(&mut self) {
        let mut pending: Vec<crate::core::PendingMarkdownContentForward> = Vec::new();
        for engine in self.engines_mut().windows_and_pending() {
            pending.append(&mut engine.remote.client.pending_markdown_content_forward);
        }
        for req in pending {
            let result = self.send_markdown_content_request(&req);
            if result.is_ok() && req.user_wait {
                self.begin_query_wait(
                    req.local_surface_id,
                    req.request_id,
                    req.admitted,
                    QueryConsumer::Markdown(req.local_surface_id),
                );
            }
            if let Err(e) = result {
                tracing::warn!(
                    "markdown_content_request send 실패 (local surface {}, request {}): {e}",
                    req.local_surface_id,
                    req.request_id
                );
                push_markdown_content_result(
                    &mut self.plugin_manager,
                    &markdown_content_failure(req.local_surface_id, req.request_id, &e.to_string()),
                );
            }
        }
        self.expire_markdown_content_requests(std::time::Instant::now());
    }

    /// 요청한 plugin에 조회 실패를 알리고 그 plugin의 열린 popup을 다시 그린다.
    fn fail_git_query(&mut self, requester: &str, request_id: u64, kind: &str, reason: &str) {
        let payload = serde_json::json!({
            "request_id": request_id,
            "ok": false,
            "kind": kind,
            "data": serde_json::Value::Null,
            "truncated": false,
            "reason": reason,
        });
        let instances = deliver_git_query_result(&mut self.plugin_manager, requester, &payload);
        for main in self.main_windows_iter_mut() {
            main.state
                .plugin_mesh_popup_pending_repaint
                .extend(instances.iter().copied());
        }
    }

    /// 세션이 끝나 회신을 받을 수 없어진 조회를 request_id=0으로 취소한다.
    /// 호스트는 plugin의 대기 ID를 몰라, 그 plugin이 다른 workspace에서 기다리던 조회도 취소될 수 있다.
    pub(super) fn notify_git_viewer_mirror_lost(&mut self, requesters: &HashMap<u64, String>) {
        let requesters: std::collections::BTreeSet<&String> = requesters.values().collect();
        for requester in requesters {
            self.fail_git_query(requester, 0, "", "mirror workspace disconnected");
        }
    }

    /// 대기 표시는 요청한 plugin의 popup에만 건다.
    fn popup_belongs_to(&self, instance: u64, requester: Option<&str>) -> bool {
        self.plugin_manager.as_ref().is_some_and(|manager| {
            manager
                .popup_instances()
                .any(|(id, popup)| id == instance && Some(popup.plugin_id.as_str()) == requester)
        })
    }

    pub(crate) fn dispatch_pending_mesh_context_forwards(&mut self) {
        let mut pending: Vec<(u32, crate::core::AttachMeshContextForward)> = Vec::new();
        for engine in self.engines_mut().windows_and_pending() {
            pending.extend(engine.remote.client.pending_mesh_context_forward.drain());
        }
        for (local_sid, ctx) in pending {
            self.forward_one_mesh_context(local_sid, ctx);
        }
    }

    fn forward_one_mesh_context(
        &mut self,
        local_sid: u32,
        ctx: crate::core::AttachMeshContextForward,
    ) {
        let Some((sess, remote_sid)) =
            find_mirror_session_and_remote_id(&mut self.remote.sessions, local_sid, "mesh context")
        else {
            return;
        };
        let payload = serde_json::to_vec(&StreamControl::MeshContext {
            surface_id: remote_sid,
            width_px: ctx.width_px,
            height_px: ctx.height_px,
            pixels_per_point: ctx.pixels_per_point,
            theme: ctx.theme,
            ime_cursor: true,
            mesh_edit_relay: sess.transport.mesh_edit_relay,
            focused: ctx.focused,
        })
        .unwrap_or_default();
        if let Err(e) = sess.send_frame(StreamTag::Control, payload) {
            tracing::warn!("mesh context forward: 전송 큐가 닫혀 요청을 보내지 못했다: {e}");
        }
    }

    pub(crate) fn dispatch_pending_mesh_input_forwards(&mut self) {
        let mut pending = Vec::new();
        for engine in self.engines_mut().windows_and_pending() {
            pending.extend(engine.remote.client.pending_mesh_input_forward.drain());
        }
        for (local_sid, (admitted, input)) in pending {
            self.forward_one_mesh_input(local_sid, input, admitted);
        }
    }

    fn forward_one_mesh_input(
        &mut self,
        local_sid: u32,
        input: tasty_plugin_protocol::protocol::RawInputWire,
        admitted: std::time::Instant,
    ) {
        let Some((sess, remote_sid)) =
            find_mirror_session_and_remote_id(&mut self.remote.sessions, local_sid, "mesh input")
        else {
            return;
        };
        let control = StreamControl::MeshInput {
            surface_id: remote_sid,
            input,
        };
        if let Err(e) = sess
            .transport
            .frame_tx
            .send_mesh_input(control, sess.transport.mesh_input_chunks)
        {
            tracing::warn!("mesh input forward: 입력을 보내지 못했다: {e}");
        } else {
            sess.transport.frame_tx.user_input_dispatched(admitted);
        }
    }

    /// texture delta 연결이 끊겨 요청한 full frame 재전송을 원격에 전달한다.
    pub(crate) fn dispatch_pending_mesh_full_resend_forwards(&mut self) {
        let mut pending: Vec<u32> = Vec::new();
        for engine in self.engines_mut().windows_and_pending() {
            pending.extend(
                engine
                    .remote
                    .client
                    .pending_mesh_full_resend_forward
                    .drain(),
            );
        }
        for local_sid in pending {
            self.forward_one_mesh_full_resend_request(local_sid);
        }
    }

    /// 실제 attention 해제 때만 기록된 큐를 전달한다. 포커스를 유지한다고 반복 전송하지 않는다.
    pub(crate) fn dispatch_pending_attention_clear_forwards(&mut self) {
        let mut pending: Vec<u32> = Vec::new();
        for engine in self.engines_mut().windows_and_pending() {
            pending.extend(engine.remote.client.pending_attention_clear_forward.drain());
        }
        for local_sid in pending {
            self.forward_one_attention_clear(local_sid);
        }
    }

    /// 해제 전송 실패는 로그를 남기고 폐기한다. 별도 재시도 큐는 없다.
    fn forward_one_attention_clear(&mut self, local_sid: u32) {
        let Some((sess, remote_sid)) = find_mirror_session_and_remote_id(
            &mut self.remote.sessions,
            local_sid,
            "attention clear",
        ) else {
            return;
        };
        let payload = serde_json::to_vec(&StreamControl::ClientAttentionClear {
            surface_id: remote_sid,
        })
        .unwrap_or_default();
        if let Err(e) = sess.send_frame(StreamTag::Control, payload) {
            tracing::warn!("attention clear forward: 전송 큐가 닫혀 요청을 보내지 못했다: {e}");
        }
    }

    fn forward_one_mesh_full_resend_request(&mut self, local_sid: u32) {
        let Some((sess, remote_sid)) = find_mirror_session_and_remote_id(
            &mut self.remote.sessions,
            local_sid,
            "mesh full-resend",
        ) else {
            return;
        };
        let payload = serde_json::to_vec(&StreamControl::MeshFullResendRequest {
            surface_id: remote_sid,
        })
        .unwrap_or_default();
        if let Err(e) = sess.send_frame(StreamTag::Control, payload) {
            tracing::warn!("mesh full-resend forward: 전송 큐가 닫혀 요청을 보내지 못했다: {e}");
        }
    }
}

/// 에이전트의 닫기 요청을 원격 사용자 복원 스택에 넣지 않도록 origin을 전달한다.
fn forward_origin_of(user_triggered: bool) -> tasty_ipc::stream::ForwardOrigin {
    if user_triggered {
        tasty_ipc::stream::ForwardOrigin::User
    } else {
        tasty_ipc::stream::ForwardOrigin::Agent
    }
}

/// origin을 항상 포함한 구조 변경 요청 payload.
fn structural_op_payload(
    op_id: u64,
    op: tasty_ipc::stream::StructuralOp,
    user_triggered: bool,
) -> Vec<u8> {
    serde_json::to_vec(&StreamControl::StructuralOp {
        op_id,
        op,
        origin: Some(forward_origin_of(user_triggered)),
    })
    .unwrap_or_default()
}

/// 로컬 mirror ID로 만든 구조 변경을 원격 ID로 바꾼다. anchor는 호출자가 이미 찾았다.
/// MoveSurface의 target, MoveTab의 탭 surface, 생성 op의 cwd 상속 원본도 로컬 ID이므로 같은 세션의 매핑으로 바꾼다.
/// 매핑이 없으면 요청을 거절한다. 로컬 ID를 그대로 보내면 서버의 무관한 surface를 가리키고,
/// 상속 원본을 조용히 빼면 서버가 자기 선택으로 다른 cwd를 고른다.
fn remote_structural_op(
    local_op: &StructuralOp,
    remote_anchor: u32,
    remote_to_local: &HashMap<u32, u32>,
) -> Result<StructuralOp, String> {
    let remote_of = |local: u32| {
        remote_to_local
            .iter()
            .find(|&(_, &l)| l == local)
            .map(|(&r, _)| r)
    };
    let mut wire = local_op.with_anchor_surface_id(remote_anchor);
    if let Some(local_target) = local_op.move_target_surface_id() {
        let remote_target = remote_of(local_target).ok_or_else(|| {
            format!("structural target surface {local_target} is outside the original mirror")
        })?;
        wire = wire.with_move_target_surface_id(remote_target);
    }
    if let Some(local_tab) = local_op.move_tab_surface_id() {
        let remote_tab = remote_of(local_tab).ok_or_else(|| {
            format!("structural tab surface {local_tab} is outside the original mirror")
        })?;
        wire = wire.with_move_tab_surface_id(remote_tab);
    }
    if let Some(local_source) = local_op.inherit_cwd().and_then(InheritCwd::surface) {
        let remote_source = remote_of(local_source).ok_or_else(|| {
            format!("inherit_cwd surface {local_source} is outside the original mirror")
        })?;
        wire = wire.with_inherit_cwd(Some(InheritCwd::Surface(remote_source)));
    }
    Ok(wire)
}

pub(super) fn find_mirror_session_and_remote_id<'a>(
    sessions: &'a mut [AttachClientSession],
    local_sid: u32,
    label: &str,
) -> Option<(&'a mut AttachClientSession, u32)> {
    let Some(sess) = sessions
        .iter_mut()
        .find(|s| s.state.remote_to_local.values().any(|&l| l == local_sid))
    else {
        tracing::warn!(
            "{label} forward: mirror 세션이 로컬 surface {local_sid} 를 갖지 않아 요청을 버린다"
        );
        return None;
    };
    let Some(remote_sid) = sess
        .state
        .remote_to_local
        .iter()
        .find(|&(_, &l)| l == local_sid)
        .map(|(&r, _)| r)
    else {
        tracing::warn!("{label} forward: 로컬 surface {local_sid} 의 원격 ID가 없어 요청을 버린다");
        return None;
    };
    Some((sess, remote_sid))
}

impl App {
    pub(crate) fn capture_remote_target(
        &self,
        workspace: u32,
        surface: Option<u32>,
    ) -> Option<RemoteTarget> {
        let session = self
            .remote
            .sessions
            .iter()
            .find(|session| session.state.local_workspace == workspace)?;
        if !session.transport.frame_tx.epoch().is_active() {
            return None;
        }
        let engine = self
            .engines
            .all_sessions()
            .find(|engine| engine.core_state.has_workspace(workspace))?;
        let surface = match surface {
            Some(id) => Some((
                id,
                *session
                    .state
                    .remote_to_local
                    .iter()
                    .find(|(_, local)| **local == id)?
                    .0,
                engine.runtime.terminals.get(id)?.resource_generation(),
            )),
            None => None,
        };
        Some(RemoteTarget {
            engine: engine.id,
            workspace,
            surface,
            sender: session.transport.frame_tx.clone(),
            bulk: session.transport.workers.bulk_opener(),
            remote_workspace: session.state.remote_workspace,
        })
    }
    pub(crate) fn remote_target_is_current(&self, target: &RemoteTarget) -> bool {
        self.remote_target_surface_is_current(target, true)
    }

    /// 요청을 받은 연결과 그 mirror workspace가 아직 살아 있는지만 본다. 대상 surface는 보지 않는다.
    pub(crate) fn remote_connection_is_current(&self, target: &RemoteTarget) -> bool {
        self.remote_target_surface_is_current(target, false)
    }

    fn remote_target_surface_is_current(&self, target: &RemoteTarget, check_surface: bool) -> bool {
        if !target.sender.epoch().is_active() {
            return false;
        }
        let Some(session) = self
            .remote
            .sessions
            .iter()
            .find(|session| session.state.local_workspace == target.workspace)
        else {
            return false;
        };
        if !target
            .sender
            .epoch()
            .same(&session.transport.frame_tx.epoch())
        {
            return false;
        }
        let Some(engine) = self.engines.get(target.engine) else {
            return false;
        };
        if !engine.has_workspace(target.workspace) {
            return false;
        }
        if !check_surface {
            return true;
        }
        target.surface.is_none_or(|(local, remote, generation)| {
            session.state.remote_to_local.get(&remote) == Some(&local)
                && engine
                    .runtime
                    .terminals
                    .matches_generation(local, generation)
        })
    }
}

/// A worker result may use only the engine, mapping and connection that accepted its request.
#[derive(Clone)]
pub(crate) struct RemoteTarget {
    pub(crate) engine: crate::runtime::engine::engine_session::EngineId,
    pub(crate) workspace: u32,
    pub(crate) surface: Option<(u32, u32, tasty_terminal::ResourceGeneration)>,
    pub(crate) sender: SharedFrameSender,
    /// 이 연결의 attach 링크 아래에 bulk 채널을 여는 손잡이. 연결이 끝나면 열지 않는다.
    pub(crate) bulk: tasty_ipc::client::BulkOpener,
    pub(crate) remote_workspace: u32,
}

/// forward 요청을 서버 닫기 회신과 맞추는 분류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CloseClass {
    /// 서버 workspace 닫기 회신을 기다린다: 명시 workspace 닫기와, 확인을 거친 저장 행의 마지막 surface 닫기.
    pub(crate) closes_workspace: bool,
    /// 저장 행의 surface 닫기. 보낸 op id를 기록해 서버의 workspace 닫힘 표지와 맞춘다.
    pub(crate) saved_surface_close: bool,
}

/// `saved_row`는 이 mirror가 저장된 원격 행인지, `confirmed`는 원격 닫기 확인을 거쳐 다시 보낸 요청인지다.
/// 에이전트 mirror의 surface 닫기는 기록하지 않아 그 mirror를 닫힘으로 정리하지 않는다.
pub(crate) fn close_class(op: &StructuralOp, saved_row: bool, confirmed: bool) -> CloseClass {
    let saved_surface_close = saved_row && matches!(op, StructuralOp::CloseSurface { .. });
    CloseClass {
        closes_workspace: matches!(op, StructuralOp::CloseWorkspace { .. })
            || (saved_surface_close && confirmed),
        saved_surface_close,
    }
}

pub(super) fn unsupported_split(
    session: &tasty_remote::client_session::AttachClientSession,
    op: &StructuralOp,
) -> bool {
    op.is_before_split() && !session.transport.split_placement
}

/// 이 연결로 닫기를 보내지 않을 이유. 명시 workspace 닫기는 연결·capability·기다리는 닫기를 본다. 마지막
/// surface 닫기는 서버의 workspace 닫기 capability와 상관없이 보내고, 같은 mirror의 닫기 회신을 기다리는
/// 동안 두 번째 것만 막는다. 그 밖의 요청은 막지 않는다.
pub(crate) fn close_refusal(
    session: &tasty_remote::client_session::AttachClientSession,
    op: &StructuralOp,
    class: CloseClass,
) -> Option<super::workspace_close::CloseRefusal> {
    match op {
        StructuralOp::CloseWorkspace { .. } => super::workspace_close::refusal_of(session),
        _ if class.closes_workspace => super::workspace_close::send_refusal(session),
        _ => None,
    }
}

impl App {
    /// Only values are reserved here. The bounded writer cannot receive the instruction before
    /// its operation/outbox commit and the original connection's validated Running claim.
    /// `confirmed`는 사용자가 원격 닫기 확인을 거쳐 다시 보낸 요청이다. 저장 행의 surface 닫기면 마지막
    /// surface 닫기로 보고 서버 닫기 회신을 기다린다.
    pub(crate) fn prepare_journal_forward(
        &mut self,
        engine: EngineId,
        op: &StructuralOp,
        user: bool,
        confirmed: bool,
        candidates: &[u32],
    ) -> anyhow::Result<crate::app::journal::forward::Draft> {
        let owner = self
            .engines
            .get(engine)
            .ok_or_else(|| anyhow::anyhow!("mirror engine retired"))?;
        let (index, _) = owner
            .core
            .find_workspace_index_for_surface(op.anchor_surface_id())
            .ok_or_else(|| anyhow::anyhow!("mirror anchor missing"))?;
        let workspace = owner
            .core
            .workspace_at(index)
            .filter(|workspace| workspace.mirror)
            .ok_or_else(|| anyhow::anyhow!("target is not a mirror"))?
            .id;
        let stream = owner
            .journal_binding
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("mirror engine has no journal binding"))?
            .stream
            .clone();
        let target = self
            .capture_remote_target(workspace, None)
            .ok_or_else(|| anyhow::anyhow!("no live attach session"))?;
        let session = self
            .remote
            .sessions
            .iter_mut()
            .find(|session| {
                session.state.local_workspace == workspace
                    && session
                        .transport
                        .frame_tx
                        .epoch()
                        .same(&target.sender.epoch())
            })
            .ok_or_else(|| anyhow::anyhow!("mirror connection retired"))?;
        let local_anchor = op.anchor_surface_id();
        let remote_anchor = *session
            .state
            .remote_to_local
            .iter()
            .find(|(_, local)| **local == local_anchor)
            .ok_or_else(|| anyhow::anyhow!("mirror anchor mapping missing"))?
            .0;
        let wire = remote_structural_op(op, remote_anchor, &session.state.remote_to_local)
            .map_err(|reason| anyhow::anyhow!(reason))?;
        let new_workspace = matches!(wire, StructuralOp::NewWorkspace { .. });
        if new_workspace
            && (!session.transport.file_workspace || session.transport.endpoint.is_none())
        {
            anyhow::bail!("this connection does not support a new remote file workspace");
        }
        if unsupported_split(session, &wire) {
            anyhow::bail!("the remote server does not support splitting before the anchor");
        }
        if wire.inherit_cwd() == Some(&InheritCwd::NoInherit) && !session.transport.inherit_cwd {
            tracing::info!(
                "structural forward: the remote instance predates inherit_cwd and inherits by its own selection"
            );
        }
        let class = close_class(op, session.state.saved_row.is_some(), confirmed);
        if let Some(refusal) = close_refusal(session, op, class) {
            anyhow::bail!(refusal.reason());
        }
        let op_id = session.state.op_seq;
        session.state.op_seq = op_id
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("remote operation sequence exhausted"))?;
        let focus = if new_workspace {
            Some(tasty_remote::client_session::PendingOpFocus::OpenWorkspace { activate: user })
        } else {
            user.then(|| pending_op_focus_for(op, candidates, &session.state.remote_to_local))
                .flatten()
        };
        let payload = structural_op_payload(op_id, wire, user);
        Ok(crate::app::journal::forward::Draft {
            engine,
            stream,
            response: crate::ipc::protocol::JsonRpcResponse::success(
                serde_json::Value::Null,
                serde_json::json!({"forwarded":true,"workspace_index":index}),
            ),
            target,
            local_anchor,
            remote_anchor,
            op_id,
            payload,
            focus,
            silent_failure: !user,
            closes_workspace: class.closes_workspace,
            saved_surface_close: class.saved_surface_close,
            completion: None,
        })
    }
}

impl App {
    /// 목록 소비자는 wire에 없으므로 요청 ID에 기록한다. None은 picker, Some은 explorer다.
    pub(super) fn send_list_dir_request(
        &mut self,
        local_ws_id: u32,
        request_id: u64,
        dir: &str,
        consumer: Option<u32>,
    ) -> anyhow::Result<()> {
        let Some(sess) = self
            .remote
            .sessions
            .iter_mut()
            .find(|s| s.state.local_workspace == local_ws_id)
        else {
            anyhow::bail!("no attach session for mirror workspace {local_ws_id}");
        };
        let msg = AttachRequest::ListDirRequest {
            request_id,
            dir: dir.into(),
        }
        .into_control()?;
        let result = send_control_frame(&sess.transport.frame_tx, &msg);
        if result.is_ok() {
            sess.state
                .pending_list_dir_consumers
                .insert(request_id, consumer);
        }
        result
    }

    /// 원격 surface ID를 보내 서버가 실제 cwd에서 Git 정보를 찾게 한다.
    fn send_git_query_request(
        &mut self,
        req: &crate::core::PendingGitQueryForward,
    ) -> anyhow::Result<()> {
        let local_surface_id = req.local_surface_id;
        let Some(sess) = self.remote.sessions.iter_mut().find(|s| {
            s.state
                .remote_to_local
                .values()
                .any(|&l| l == local_surface_id)
        }) else {
            anyhow::bail!("no attach session for mirror surface {local_surface_id}");
        };
        let Some(remote_sid) = sess
            .state
            .remote_to_local
            .iter()
            .find(|&(_, &l)| l == local_surface_id)
            .map(|(&r, _)| r)
        else {
            anyhow::bail!("no remote surface id for mirror surface {local_surface_id}");
        };
        let msg = AttachRequest::GitQueryRequest {
            request_id: req.request_id,
            surface_id: remote_sid,
            kind: req.kind.as_wire_str().into(),
            worktree_path: req.worktree_path.clone(),
            diff_path: req.diff_path.clone(),
        }
        .into_control()?;
        send_control_frame(&sess.transport.frame_tx, &msg)?;
        if let Some(requester) = &req.requester {
            sess.state
                .git_query_requesters
                .insert(req.request_id, requester.clone());
        }
        Ok(())
    }

    fn send_markdown_content_request(
        &mut self,
        req: &crate::core::PendingMarkdownContentForward,
    ) -> anyhow::Result<()> {
        let (local_surface_id, request_id) = (req.local_surface_id, req.request_id);
        let Some(sess) = self
            .remote
            .sessions
            .iter_mut()
            .find(|s| s.state.markdown_locals.contains(&local_surface_id))
        else {
            anyhow::bail!("no attach session holds mirror markdown surface {local_surface_id}");
        };
        let Some(remote_sid) = sess
            .state
            .remote_to_local
            .iter()
            .find(|&(_, &l)| l == local_surface_id)
            .map(|(&r, _)| r)
        else {
            anyhow::bail!("no remote surface id for mirror surface {local_surface_id}");
        };
        if sess.state.phase != SessionState::Connected {
            anyhow::bail!("mirror session is reconnecting");
        }
        let msg = AttachRequest::MarkdownContentRequest {
            request_id,
            surface_id: remote_sid,
        }
        .into_control()?;
        send_control_frame(&sess.transport.frame_tx, &msg)?;
        sess.state
            .agent_requests
            .note_markdown(req.agent_origin, request_id);
        sess.state
            .markdown_requests
            .note(request_id, local_surface_id, std::time::Instant::now());
        Ok(())
    }
}

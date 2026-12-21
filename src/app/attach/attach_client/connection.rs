//! Install and retire mirror connections while preserving the originating View.

#[cfg(test)]
mod tests;

use super::dispatch::{AttachSource, dispatch_attach};
use super::mirror_objects::MirrorObjects;
use super::navigation::{capture_focused_remote, restore_focus_after_delta};
use super::pending;
use super::projection::{build_mirror_workspace, lease_mirror_ids};
use super::resources::{
    bind_mirror_input, install_mirror_fallbacks, markdown_content_failure,
    push_markdown_content_result,
};
use super::survivors::{install_reconnected_survivors, merge_survivor_mapping};
use crate::app::App;
use crate::app::window_access::{EngineScanMut, engines_mut};
use crate::ipc::stream::StreamTag;
use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_session::EngineId;
use crate::state::navigation::SelectionScratch;
use crate::view::ui::View as _;
use std::collections::{HashMap, HashSet};
use tasty_remote::client_session::{
    AttachClientSession, ClientSessionState, MirrorStructureIds, SessionState,
};
use tasty_remote::resize_sync::ResizeSync;
use tasty_remote::transport::PreparedConnection;

impl App {
    /// Keep the popup's fixed installation target through the existing user attach guard.
    /// `endpoint`가 없으면 `port`는 직접 포트다. SSH 경로는 포트 자리가
    /// [`tasty_remote::transport::SSH_ENDPOINT_PORT`]라 자기 포트 검사에 걸리지 않고, 자기 자신은
    /// 연결의 handshake가 판정한다.
    pub(crate) fn queue_browser_mirror(
        &mut self,
        target: pending::PendingMirrorInstall,
        port: u16,
        workspace: u32,
        endpoint: Option<tasty_remote::transport::AttachEndpoint>,
    ) -> anyhow::Result<()> {
        let own_port = self.services.own_ipc_port();
        dispatch_attach(own_port, port, workspace, AttachSource::User, || {
            self.queue_mirror_connection(target, port, workspace, endpoint)
        })
    }

    pub(crate) fn queue_endpoint_mirror(
        &mut self,
        target: pending::PendingMirrorInstall,
        workspace: u32,
        endpoint: tasty_remote::transport::AttachEndpoint,
    ) -> anyhow::Result<()> {
        let port = endpoint.port();
        dispatch_attach(
            self.services.own_ipc_port(),
            port,
            workspace,
            AttachSource::Endpoint,
            || self.queue_mirror_connection(target, port, workspace, Some(endpoint)),
        )
    }

    pub(crate) fn dispatch_pending_gui_attach(&mut self) {
        let mut requests = Vec::new();
        for session in self.engines.all_sessions_mut() {
            requests.extend(
                std::mem::take(&mut session.remote.client.pending_gui_attach)
                    .into_iter()
                    .map(|request| (session.id, request)),
            );
        }
        for (engine, (port, workspace, run, record)) in requests {
            self.try_dispatch_one_gui_attach_ipc(engine, port, workspace, run, record);
        }
    }

    fn try_dispatch_one_gui_attach_ipc(
        &mut self,
        engine: EngineId,
        port: u16,
        workspace: u32,
        run: u64,
        record: Option<std::path::PathBuf>,
    ) {
        let own_port = self.services.own_ipc_port();
        let failure = match dispatch_attach(own_port, port, workspace, AttachSource::Ipc, || {
            let mut target = self
                .mirror_install_target(Some(engine), None, None, false)?
                .with_run(Some(run));
            target.manual = Some(format!("port {port} workspace {workspace}"));
            self.queue_direct_mirror_connection(target, port, workspace, record)
        }) {
            Ok(()) => return,
            Err(e) => {
                tracing::warn!("gui attach failed (port={port}, ws={workspace}): {e}");
                e.to_string()
            }
        };
        crate::request_runs::finish(
            run,
            crate::request_runs::RunState::Failed,
            failure,
            serde_json::Value::Null,
        );
    }

    pub(super) fn install_new_mirror(
        &mut self,
        target: &pending::PendingMirrorInstall,
        prepared: PreparedConnection,
    ) -> anyhow::Result<u32> {
        let previous = self.popup_layout_before_mirror(Some(target.engine));
        let install = || -> anyhow::Result<_> {
            let PreparedConnection {
                port,
                remote_workspace: workspace,
                client_id,
                name,
                surfaces,
                tree,
                resize_acks,
                transport,
            } = prepared;
            let transport = tasty_remote::client_session::InstallGuard::new(transport);
            let frame_tx = transport.transport().frame_tx.clone();
            let local_ws_id;
            let remote_to_local: HashMap<u32, u32>;
            let markdown_locals: HashSet<u32>;
            let html_locals: HashSet<u32>;
            let mut structure_ids = MirrorStructureIds::default();
            {
                let Some(window) = target.window else {
                    anyhow::bail!("mirror View was retired");
                };
                let Some((main, mut engine)) = engines_mut!(self).window_pair(window) else {
                    anyhow::bail!("no focused window to host mirror workspace");
                };
                let ids = lease_mirror_ids(
                    &engine.runtime.ids,
                    &engine.runtime.waker,
                    &tree,
                    surfaces.len(),
                    true,
                )?;

                // 세션은 아래에서 workspace를 넣은 뒤 생기므로 빈 매핑으로 연다. 실패하면 지역 매핑이 버려지므로
                // 마무리는 빈 매핑으로 나눈다.
                let mut objects = MirrorObjects::open(&engine, &HashMap::new());
                // 짓는 동안의 선택은 작업판에 쓰고, 성공·실패 모두 마무리 뒤 트리에 저장한다.
                let mut scratch = SelectionScratch::load(&engine.workspaces());
                let installed = (|| -> anyhow::Result<_> {
                    let mut mapping = merge_survivor_mapping(
                        &HashMap::new(),
                        &surfaces,
                        &ids,
                        &frame_tx,
                        &mut objects,
                        &mut engine,
                    )?;
                    let markdown_locals = mapping.markdown_ids();
                    let html_locals = mapping.html.clone();
                    let remote_to_local = std::mem::take(&mut mapping.remote_to_local);

                    // 저장된 원격 행에 처음 붙으면 그 행 자리에 내용을 넣는다. 아니면 새 행을 만든다.
                    let local_ws_id = match target.row {
                        Some(row) => row,
                        None => ids.next_workspace()?,
                    };
                    let mut ws = build_mirror_workspace(
                        &mut structure_ids,
                        &mut scratch,
                        local_ws_id,
                        &name,
                        &tree,
                        &ids,
                        &remote_to_local,
                        &mapping.terminals,
                        &mapping.mesh,
                        &mapping.explorer,
                        &mut mapping.markdown,
                    )?;
                    if target.row.is_some() && !engine.has_workspace(local_ws_id) {
                        anyhow::bail!("saved remote row {local_ws_id} is gone");
                    }
                    install_mirror_fallbacks(&ws, &mut objects, &mut engine);
                    ws.mirror = true;
                    if target.row.is_some() {
                        // 행의 이름·카테고리·연결 대상은 replace가 남긴다.
                        objects.place(&mut engine, &mut ws);
                        match engine.replace_mirror_workspace(ws) {
                            Ok(rest) => objects.absorb(rest),
                            Err(ws) => {
                                objects.reclaim(ws);
                                anyhow::bail!("saved remote row {local_ws_id} is gone");
                            }
                        }
                    } else {
                        // 사용자가 원격 연결 팝업에서 붙인 workspace만 저장된 원격 행이 된다.
                        if target.user
                            && let Some(profile) = &target.profile
                        {
                            ws.remote_row = Some(crate::model::RemoteBinding {
                                profile: profile.clone(),
                                remote_workspace: workspace,
                            });
                        }
                        objects.place(&mut engine, &mut ws);
                        engine.push_mirror_workspace(ws);
                    }
                    Ok((local_ws_id, remote_to_local, markdown_locals, html_locals))
                })();
                let failed = HashMap::new();
                let mapped = installed
                    .as_ref()
                    .map_or(&failed, |(_, mapping, _, _)| mapping);
                objects.finish(&mut engine, mapped);
                main.state.navigation.store(&engine.workspaces(), scratch);
                (local_ws_id, remote_to_local, markdown_locals, html_locals) = installed?;
                main.state.reconcile_presentation(engine.core);
                main.mark_dirty();
            }

            self.remote.sessions.push(AttachClientSession {
                transport: transport.into_installed(),
                state: ClientSessionState {
                    structure_ids,
                    local_workspace: local_ws_id,
                    remote_to_local,
                    phase: SessionState::Connected,
                    client_id,
                    remote_workspace: workspace,
                    bulk_port: port,
                    saved_row: (target.row.is_some() || (target.user && target.profile.is_some()))
                        .then_some(local_ws_id),
                    op_seq: 0,
                    created_workspaces: Vec::new(),
                    pending_op_focus: HashMap::new(),
                    agent_requests: Default::default(),
                    next_delta_focus: None,
                    resize_sync: ResizeSync::for_connection(resize_acks),
                    resize_origin: if target.user || target.user_connect {
                        tasty_model::banner_kind::BannerOrigin::User
                    } else if target.row.is_some() && !target.explicit {
                        tasty_model::banner_kind::BannerOrigin::System
                    } else {
                        tasty_model::banner_kind::BannerOrigin::Agent
                    },
                    markdown_requests: Default::default(),
                    remote_label: format!("127.0.0.1:{port}"),
                    notification_sounds: 0,
                    profile: target.profile.clone(),
                    pending_list_dir_consumers: HashMap::new(),
                    git_query_requesters: HashMap::new(),
                    capture_uploads: HashMap::new(),
                    markdown_locals,
                    html_locals,
                    resync_pending: None,
                    resync_awaiting_window: false,
                    workspace_close: Default::default(),
                    sent_surface_closes: HashSet::new(),
                    observed_end: None,
                    stop_after_events: None,
                },
            });
            tracing::info!("gui attach: mirror workspace {local_ws_id} (remote ws {workspace})");
            self.probe_remote_home(local_ws_id);
            if target.row.is_none() && target.user && target.profile.is_some() {
                self.journal
                    .admit_remote_row(target.engine, local_ws_id, false);
            }
            Ok(local_ws_id)
        };
        let result = install();
        self.finish_mirror_popup_layout(previous);
        result
    }

    /// 기존 mirror의 로컬 ID·scrollback·포커스를 보존하며 새 연결의 구조를 반영한다.
    /// A prepared connection retains its snapshot tail until the original engine can install it.
    pub(crate) fn reconnect_session(
        &mut self,
        sess_idx: usize,
        port: u16,
        endpoint: Option<tasty_remote::transport::AttachEndpoint>,
    ) -> anyhow::Result<()> {
        let target = match self.mirror_install_target(None, None, Some(sess_idx), false) {
            Ok(target) => target,
            Err(error) => {
                self.remote.retire_endpoint(endpoint);
                return Err(error);
            }
        };
        let workspace = self
            .remote
            .sessions
            .get(sess_idx)
            .ok_or_else(|| anyhow::anyhow!("reconnect session missing"))?
            .state
            .remote_workspace;
        self.queue_mirror_connection(target, port, workspace, endpoint)
    }

    pub(super) fn install_reconnected_mirror(
        &mut self,
        sess_idx: usize,
        target: &pending::PendingMirrorInstall,
        prepared: PreparedConnection,
    ) -> anyhow::Result<()> {
        let previous = self.popup_layout_before_mirror(Some(target.engine));
        let install = || -> anyhow::Result<_> {
            let PreparedConnection {
                port,
                remote_workspace: workspace,
                client_id,
                name,
                surfaces,
                tree,
                resize_acks,
                transport,
                ..
            } = prepared;
            let transport = tasty_remote::client_session::InstallGuard::new(transport);
            let shared_frame_tx = transport.transport().frame_tx.clone();
            let local_workspace = target
                .reconnect
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("reconnect target missing"))?
                .0;
            let wid = self.engines.window_of(target.engine).ok_or_else(|| {
                anyhow::anyhow!("reconnect View is parked; retain the pending resource")
            })?;
            let removed_documents;
            let unsent_markdown;
            {
                let sess = &mut self.remote.sessions[sess_idx];

                let Some((main, mut engine)) = engines_mut!(self).window_pair(wid) else {
                    anyhow::bail!("window {wid:?} 가 더 이상 MainView 가 아님 — 재연결 취소");
                };
                let ids = lease_mirror_ids(
                    &engine.runtime.ids,
                    &engine.runtime.waker,
                    &tree,
                    surfaces.len(),
                    false,
                )?;

                // 짓는 동안의 선택은 작업판에 쓰고, 성공·실패 모두 마무리 뒤 트리에 저장한다.
                let mut scratch = SelectionScratch::load(&engine.workspaces());
                let old_focused_remote: Option<u32> = engine
                    .workspaces()
                    .into_iter()
                    .find(|w| w.id == local_workspace)
                    .and_then(|ws| {
                        capture_focused_remote(&scratch, ws, &sess.state.remote_to_local)
                    });

                unsent_markdown = engine.remote.discard_connection_requests(
                    &sess.state.remote_to_local,
                    sess.state.local_workspace,
                );
                // 매핑을 바꾼 뒤 실패해도 마무리가 그 시점 세션 매핑으로 객체를 나눈다.
                let mut objects = MirrorObjects::open(&engine, &sess.state.remote_to_local);
                let installed = (|| -> anyhow::Result<_> {
                    let mut mapping = install_reconnected_survivors(
                        &mut sess.state.remote_to_local,
                        &mut sess.state.resize_sync,
                        resize_acks,
                        &surfaces,
                        &ids,
                        &shared_frame_tx,
                        &mut objects,
                        &mut engine,
                    )?;
                    // 연결 사이에 빠진 출력을 연속된 스트림으로 읽지 않도록 표지를 바꾼다.
                    for (&remote, &local) in &sess.state.remote_to_local {
                        if let Some(terminal) = engine.runtime.terminals.get_mut(local) {
                            bind_mirror_input(terminal, remote, &shared_frame_tx, true);
                            terminal.renew_output_stream();
                        }
                    }
                    // 옛 연결의 mesh 캐시와 구독 기록을 비워 full texture를 다시 요청한다.
                    for &local in mapping.mesh.keys() {
                        engine.remote.client.attach_mesh_frames.remove(local);
                        main.attach_mesh_input.remove(&local);
                    }
                    let removed_documents = sess
                        .state
                        .replace_document_ids(mapping.markdown_ids(), mapping.html.clone());

                    let Some(_) = engine
                        .workspaces()
                        .into_iter()
                        .position(|w| w.id == local_workspace)
                    else {
                        anyhow::bail!(
                            "mirror workspace {local_workspace} 를 engine 에서 못 찾음 — 재연결 취소"
                        );
                    };
                    let mut ws = build_mirror_workspace(
                        &mut sess.state.structure_ids,
                        &mut scratch,
                        local_workspace,
                        &name,
                        &tree,
                        &ids,
                        &sess.state.remote_to_local,
                        &mapping.terminals,
                        &mapping.mesh,
                        &mapping.explorer,
                        &mut mapping.markdown,
                    )?;
                    install_mirror_fallbacks(&ws, &mut objects, &mut engine);
                    ws.mirror = true;
                    if !restore_focus_after_delta(
                        &mut scratch,
                        &mut ws,
                        old_focused_remote,
                        &sess.state.remote_to_local,
                    ) {
                        tracing::info!(
                            "gui reconnect: 이전 focus surface 를 재연결 후 트리에서 찾지 못함 — 원격 기본 focus 유지"
                        );
                    }
                    objects.place(&mut engine, &mut ws);
                    let rest = engine
                        .replace_mirror_workspace(ws)
                        .unwrap_or_else(|_| panic!("mirror workspace disappeared"));
                    objects.absorb(rest);
                    Ok(removed_documents)
                })();
                objects.finish(&mut engine, &sess.state.remote_to_local);
                main.state.navigation.store(&engine.workspaces(), scratch);
                removed_documents = installed?;
                main.state.reconcile_presentation(engine.core);
                finish_reconnected_view(&mut main.state, local_workspace);
                main.mark_dirty();
            }
            let (markdown, html) = (removed_documents.markdown, removed_documents.html);
            super::documents::destroy(&mut self.plugin_manager, markdown.into_iter().chain(html));

            let sess = &mut self.remote.sessions[sess_idx];
            // 실패할 수 있는 단계를 모두 지난 소유권 이전 지점이다.
            adopt_reconnected_transport(sess, transport);
            sess.state.client_id = client_id;
            sess.state.bulk_port = port;
            sess.state.pending_op_focus.clear();
            sess.state.created_workspaces.clear();
            sess.state.agent_requests.clear();
            sess.state.next_delta_focus = None;
            // 옛 연결의 목록 요청은 다시 응답하지 않는다. 소비자는 자체 timeout으로 실패 처리한다.
            sess.state.pending_list_dir_consumers.clear();
            // 옛 연결로 올린 캡처의 회신도 오지 않는다.
            let abandoned_captures = std::mem::take(&mut sess.state.capture_uploads);
            sess.state.resync_pending = None;
            sess.state.resync_awaiting_window = false;
            sess.state.phase = SessionState::Connected;
            sess.state.remote_label = format!("127.0.0.1:{port}");
            super::markdown_deadline::end_replaced_connection_requests(
                &mut self.plugin_manager,
                &mut sess.state,
                unsent_markdown,
            );
            tracing::info!(
                "gui attach: mirror workspace {local_workspace} 재연결 성공 (remote ws {workspace})"
            );
            self.abandon_capture_uploads(abandoned_captures);
            self.probe_remote_home(local_workspace);
            Ok(())
        };
        let result = install();
        self.finish_mirror_popup_layout(previous);
        result
    }

    /// 사용자가 연결한 mirror로만 포커스를 옮긴다. IPC·자동 연결은 호출하지 않는다.
    pub(crate) fn focus_mirror_workspace(&mut self, ws_id: u32) {
        for (_, main, engine) in self.engines_mut().window_pairs() {
            if let Some(idx) = engine
                .workspaces()
                .into_iter()
                .position(|ws| ws.id == ws_id)
            {
                main.state.set_active_workspace_index(engine.core, idx);
                main.mark_dirty();
                break;
            }
        }
    }

    /// 새 attach snapshot으로 손실 뒤 화면을 재동기화한다. 빠진 출력 이력을 복구하는 것은 아니다.
    pub(super) fn resync_session(&mut self, idx: usize) -> bool {
        // 같은 끝점(SSH면 같은 터널)에 새 채널을 연다. 터널이 끝났으면 그 실패로 끊김이 된다.
        let (port, endpoint, frames, local_workspace) = {
            let sess = &mut self.remote.sessions[idx];
            let port = sess.state.bulk_port;
            (
                port,
                sess.transport
                    .endpoint
                    .take()
                    .map(|endpoint| tasty_remote::transport::AttachEndpoint::reuse(endpoint, port)),
                sess.state.resync_pending.unwrap_or(0),
                sess.state.local_workspace,
            )
        };
        match self.reconnect_session(idx, port, endpoint) {
            Ok(()) => {
                tracing::info!(
                    "gui attach: mirror workspace {local_workspace} 재동기화 준비 대기 — 프레임 {frames} 장 손실 뒤 재attach"
                );
                true
            }
            Err(e) => {
                tracing::warn!(
                    "gui attach: mirror workspace {local_workspace} 재동기화 실패 — 끊김으로 처리한다: {e}"
                );
                self.remote.sessions[idx].state.resync_pending = None;
                false
            }
        }
    }

    /// 저장된 원격 행의 세션은 연결이 끊겨도 형상을 남기고 재연결 시간 동안 다시 붙기를 시도한다.
    /// 재연결 시간이 0이면 바로 끊긴 행이 된다.
    pub(super) fn enter_reconnecting(&mut self, idx: usize) {
        let (row, local_workspace) =
            self.release_session_connection(idx, SessionState::Reconnecting);
        let window = self.reconnect_window();
        if let Some(row) = row {
            self.remote.active.remove(&row);
            self.remote
                .reconnect
                .insert(row, tasty_remote::outbound::ReconnectSlot::new());
            if window.is_zero() {
                self.enter_disconnected(row);
                return;
            }
        }
        // 저장 행은 toast 대신 행 표지와 연결 팝업이 재연결 중임을 알린다.
        for (_, main, engine) in self.engines_mut().window_pairs() {
            if engine
                .find_workspace_index_for_id(local_workspace)
                .is_some()
            {
                main.mark_dirty();
            }
        }
        tracing::info!(
            "gui attach: mirror workspace {local_workspace} 재연결 대기(Reconnecting) 진입 (row {row:?})"
        );
    }

    /// 세션의 연결을 놓고 형상은 남긴다. 저장된 원격 행 ID와 로컬 workspace를 돌려준다.
    pub(super) fn release_session_connection(
        &mut self,
        idx: usize,
        phase: SessionState,
    ) -> (Option<u32>, u32) {
        let (row, local_workspace, markdown_locals, abandoned_captures) = {
            let sess = &mut self.remote.sessions[idx];
            sess.transport.html.documents.clear();
            for mirror in sess.transport.html.mirrors.values() {
                super::html::lock_mirror(mirror).disconnect();
            }
            sess.state.phase = phase;
            // 옛 소켓을 재연결 성공까지 열어 두면 서버는 그 연결을 살아 있는 점유자로 보고 새 attach 를
            // already_attached 로 거절한다(긴 재시도 간격). 끊겼다고 본 지금 확정하고 닫는다.
            sess.transport.close_locally();
            (
                sess.state.saved_row,
                sess.state.local_workspace,
                sess.state.markdown_locals.clone(),
                std::mem::take(&mut sess.state.capture_uploads),
            )
        };
        // 닫힌 연결의 편집 결과를 새 구독이나 보류 중인 붙여넣기로 넘기지 않는다.
        let locals = &self.remote.sessions[idx].state.remote_to_local;
        for session in self.engines.all_sessions_mut() {
            for &local in locals.values() {
                session
                    .remote
                    .client
                    .attach_mesh_frames
                    .set_edit_support(local, false);
            }
        }
        self.abandon_capture_uploads(abandoned_captures);
        // 기다리던 원문 요청을 request_id=0으로 취소하고 표시 중인 원문도 끊김 상태로 바꾼다.
        for local in markdown_locals {
            push_markdown_content_result(
                &mut self.plugin_manager,
                &markdown_content_failure(local, 0, "mirror workspace disconnected"),
            );
        }
        (row, local_workspace)
    }

    /// mirror 자원을 정리하며 사용자 닫힌 항목 기록에는 넣지 않는다.
    /// 저장된 행의 재연결·재활성화 대기는 from_disconnect와 관계없이 지운다. true일 때만 끊김 toast를
    /// 띄우고, 응답을 받을 수 없는 조회·업로드를 끝낸다.
    pub(super) fn cleanup_mirror_workspace(
        &mut self,
        sess: &AttachClientSession,
        from_disconnect: bool,
    ) {
        let owner = super::output::mirror_engine_host(self, sess.state.local_workspace)
            .and_then(|host| host.engine_id(self));
        let previous = self.popup_layout_before_mirror(owner);
        log_mirror_cleanup(sess, from_disconnect);
        if from_disconnect {
            crate::remote::graph_hop::lost::disconnected(
                sess,
                self.engines.graph_sessions().map(|s| s.as_ref()),
            );
        }
        let saved_row = self.saved_remote_row_engine(sess.state.local_workspace);
        // 행을 없애면 연결 대상을 더 읽을 수 없으므로 표지를 지울 대상을 먼저 잡는다.
        let row_binding = sess
            .state
            .saved_row
            .and_then(|row| self.saved_row_binding(row));
        // 창과 parked engine 모두 정리해야 창 복원 때 끊긴 mirror가 되살아나지 않는다.
        // 창을 순회하는 부분의 범위 일치는 자동 검증하지 않는다.
        // window_access::mirror_workspace_engine_alive의 검사 범위 설명을 참고한다.
        let mut removed = false;
        for (_, main, mut engine) in self.engines_mut().window_pairs() {
            if remove_mirror_workspace_from_engine(
                &mut engine,
                &mut main.state,
                sess.state.local_workspace,
                &sess.state.remote_to_local,
            ) {
                // 사용자가 직접 닫은 경우에는 끊김 toast를 표시하지 않는다.
                if from_disconnect {
                    main.state.toasts.push(
                        crate::i18n::t("attach.toast.mirror_disconnected").to_string(),
                        crate::adapters::ui::ToastKind::Warning,
                        crate::adapters::ui::ToastScope::Window,
                    );
                }
                main.mark_dirty();
                removed = true;
                break;
            }
        }
        if !removed {
            // parked 상태에는 표시할 창이 없어 toast를 쌓거나 redraw를 요청하지 않는다.
            remove_mirror_workspace_from_parked(
                self.engines_mut(),
                sess.state.local_workspace,
                &sess.state.remote_to_local,
            );
        }
        // 응답을 받을 수 없어진 git-viewer 요청을 취소한다.
        if from_disconnect {
            self.notify_git_viewer_mirror_lost(&sess.state.git_query_requesters);
            self.abandon_capture_uploads(sess.state.capture_uploads.clone());
        }
        let (markdown, html) = (&sess.state.markdown_locals, &sess.state.html_locals);
        super::documents::destroy(
            &mut self.plugin_manager,
            markdown.iter().chain(html).copied(),
        );
        if let Err(error) = sess.send_frame(StreamTag::Detach, Vec::new()) {
            tracing::debug!(%error, "detach notice could not reach the closing writer");
        }
        // 정리가 곧 소유권을 놓는 지점이다. 끝을 확정하고 소켓을 바로 닫는다. heartbeat도 멈춘다.
        sess.transport.close_locally();
        if let Some(engine) = saved_row {
            self.journal
                .admit_remote_row(engine, sess.state.local_workspace, true);
        }
        if let Some(row) = sess.state.saved_row {
            crate::app::attach::auto_attach::forget_row(&mut self.remote, row);
        }
        if let Some(binding) = row_binding {
            self.forget_removed_row_mark(&binding);
        }
        self.finish_mirror_popup_layout(previous);
    }

    /// mirror workspace가 임시 engine, 창, parked engine 어디에도 없으면 세션도 정리한다.
    /// 창이 없다는 사실만으로 parked 세션을 고아로 판단하지 않는다.
    pub(crate) fn detach_orphaned_mirror_sessions(&mut self) {
        if self.remote.sessions.is_empty() {
            return;
        }
        let orphaned: Vec<usize> = self
            .remote
            .sessions
            .iter()
            .enumerate()
            .map(|(idx, s)| (idx, s.state.local_workspace))
            .filter(|&(_, ws)| !self.mirror_workspace_engine_alive(ws))
            .map(|(idx, _)| idx)
            .collect();
        for &idx in orphaned.iter().rev() {
            let sess = self.remote.sessions.remove(idx);
            self.cleanup_mirror_workspace(&sess, false);
        }
    }
}

/// 재연결 설치가 새 전송을 세션에 넘긴다. 옛 전송을 여기서 확정하고 소켓을 닫는다. 옛 전송의 관측 기록,
/// 그 전송에 정한 멈춤, op 번호와 서버 닫기 진행은 새 전송의 몫이 아니라 함께 끝낸다.
pub(crate) fn adopt_reconnected_transport(
    sess: &mut AttachClientSession,
    transport: tasty_remote::client_session::InstallGuard,
) {
    sess.transport.close_locally();
    sess.transport = transport.into_installed();
    sess.state.observed_end = None;
    sess.state.stop_after_events = None;
    // op 번호는 전송마다 새로 센다. 옛 전송의 닫기 회신은 오지 않고, 결과를 모르는 요청은 옛 끝을 처리한
    // 단계가 이미 알렸다. 기록도 옛 요청의 것이라 새 전송의 같은 번호 닫기에 남기지 않는다.
    sess.state.op_seq = 0;
    sess.state.workspace_close = Default::default();
    sess.state.sent_surface_closes.clear();
}

/// 재연결(재동기화 포함) 설치를 마친 mirror 를 View 에 알린다. 옛 연결의 목록 요청은 응답하지
/// 않으므로 이 mirror 의 탐색기는 새 연결로 다시 읽는다.
/// 다시 붙었다는 toast 는 없다. 저장 행은 표지가, 에이전트 mirror 는 재연결 자체가 없다.
fn finish_reconnected_view(state: &mut crate::state::MainViewState, local_workspace: u32) {
    state.explorer_views.reload_mirror(local_workspace);
}

/// 이 engine에 해당 workspace가 있으면 mirror 자원을 함께 정리하고 활성 인덱스를 보정한다.
pub(super) fn remove_mirror_workspace_from_engine(
    engine: &mut EngineMut<'_>,
    state: &mut crate::state::MainViewState,
    local_workspace: u32,
    remote_to_local: &HashMap<u32, u32>,
) -> bool {
    let Some(_) = engine
        .workspaces()
        .into_iter()
        .position(|ws| ws.id == local_workspace)
    else {
        return false;
    };
    let _ = engine.task_scope.request_stop_workspace(local_workspace); // RunnerRegistry retains and joins the stop control.
    for &local in remote_to_local.values() {
        drop(engine.take_surface_object(local));
        engine.runtime.terminals.remove(local);
        engine.forget_mirror_surface_busy(local);
        engine.forget_mirror_surface_attention(local);
        engine.forget_mirror_surface_cwd(local);
        engine.forget_mirror_surface_foreground(local);
        engine.remote.client.explorer_sources.remove(local);
        engine.remote.client.attach_mesh_frames.remove(local);
        // 로컬 닫기 정리와 같이 soft 점유 등 이 surface의 점유 기록을 지운다.
        engine.forget_remotely_gone_surface(local);
        super::agent_children::forget_mirror_child(engine, local);
    }
    engine
        .remote
        .client
        .mirror_capture_pastes
        .remove(&local_workspace);
    engine.remove_mirror_workspace(local_workspace);
    state.reconcile_presentation(engine);
    // mirror만 남았다면 원격 끊김 때문에 사용자 창을 닫는 대신 기본 workspace를 만든다.
    state.recreate_workspace_if_empty(&engine.read(), "mirror workspace cleanup");
    true
}

/// 출력 적용·고아 판정과 같은 parked 순회를 사용한다. 첫 항목만 확인해서는 안 된다.
pub(super) fn remove_mirror_workspace_from_parked(
    mut engines: EngineScanMut<'_>,
    local_workspace: u32,
    remote_to_local: &HashMap<u32, u32>,
) -> bool {
    let parked = engines
        .reborrow()
        .parked_sessions_with_ids()
        .map(|(id, _, e)| (id, &*e.core));
    let Some(id) = find_parked_with_workspace(parked, local_workspace) else {
        return false;
    };
    let Some((state, mut engine)) = engines.parked_session(id) else {
        return false;
    };
    remove_mirror_workspace_from_engine(&mut engine, state, local_workspace, remote_to_local)
}

fn log_mirror_cleanup(sess: &AttachClientSession, from_disconnect: bool) {
    if from_disconnect {
        tracing::warn!(
            "attach mirror cleanup: local ws {} (remote ws {}, row {:?}) — 원격발 disconnect 로 정리",
            sess.state.local_workspace,
            sess.state.remote_workspace,
            sess.state.saved_row
        );
    } else {
        tracing::info!(
            "attach mirror cleanup: local ws {} (remote ws {}, row {:?}) — 사용자 close 로 정리",
            sess.state.local_workspace,
            sess.state.remote_workspace,
            sess.state.saved_row
        );
    }
}

/// 출력 적용·정리·고아 판정이 공유하는 parked engine 검색. 워크스페이스를 가진 engine이 나올 때까지 모든 항목을 본다.
pub(in crate::app) fn find_parked_with_workspace<'a>(
    parked: impl IntoIterator<Item = (EngineId, &'a crate::core::CoreState)>,
    local_workspace: u32,
) -> Option<EngineId> {
    parked
        .into_iter()
        .find(|(_, engine)| engine.has_workspace(local_workspace))
        .map(|(id, _)| id)
}

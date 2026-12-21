//! Dispatch ordered mirror events while retaining the session and engine borrows.
use super::*;

fn close_warning(history: tasty_remote::client_session::CloseHistory) -> Option<String> {
    use tasty_remote::client_session::CloseHistory;
    match history {
        CloseHistory::DiskFull => Some(crate::i18n::t("recovery.undo_disk_full_body").to_owned()),
        CloseHistory::Omitted(count) => Some(
            crate::app::journal::notices::close_history_omitted_body(count),
        ),
        CloseHistory::NoWarning => None,
    }
}

fn apply_resize_redraw(
    sess: &AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    remote_id: u32,
    received: std::time::Instant,
) {
    if sess.transport.resize_redraw
        && let Some(&local) = sess.state.remote_to_local.get(&remote_id)
        && let Some(t) = host.engine.runtime.terminals.get_mut(local)
    {
        t.note_resize_redraw_at(received);
    }
}

pub(super) fn apply_one_mirror_event(
    sess: &mut AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    plugin_manager: &mut Option<crate::plugin::PluginManager>,
    ev: MirrorEvent,
) {
    match ev {
        MirrorEvent::OfferQuery(id, action) => super::super::solicit::enqueue(sess, id, action),
        MirrorEvent::Html(reply) => super::super::html::receive(sess, reply),
        MirrorEvent::Http(reply) => {
            #[cfg(all(
                feature = "gui",
                any(target_os = "linux", target_os = "macos", windows)
            ))]
            super::super::html::http::receive(sess, host.engine, reply);
            #[cfg(not(all(
                feature = "gui",
                any(target_os = "linux", target_os = "macos", windows)
            )))]
            sess.transport.html.http_documents.receive(reply);
        }
        MirrorEvent::Desynced { frames } => {
            sess.transport.html.documents.clear();
            sess.transport
                .html
                .http_documents
                .close_all(&sess.transport.frame_tx);
            sess.state.resize_sync.forget_pending();
            // 버린 프레임에 다운로드 결과가 있었을 수 있다. 기다리지 않고 끝낸다.
            crate::remote::file_download::client::client()
                .lost_frames(&sess.transport.frame_tx.epoch());
            begin_resync(sess, host, frames);
        }
        MirrorEvent::Data(remote_id, bytes, received) => {
            // 손실 표지 뒤의 출력은 버린 스트림의 것이다. 재동기화의 새 snapshot이 화면을 되살리고, 그
            // 바이트의 클립보드·알림 효과는 내지 않는다.
            if sess.state.resync_pending.is_none()
                && let Some(&local) = sess.state.remote_to_local.get(&remote_id)
                && let Some(t) = host.engine.runtime.terminals.get_mut(local)
            {
                if let Some(copies) = host.copies.as_deref_mut() {
                    copies.feed(local, &bytes, std::time::Instant::now());
                }
                t.feed_bytes_at(&bytes, received);
                // mirror 터미널은 PTY reader가 없어 파싱이 루프를 깨우지 않는다. 클립보드·알림 사건을
                // 공용 처리로 바로 넘긴다.
                if t.has_pending_events() {
                    (host.engine.runtime.waker)();
                }
            }
        }
        MirrorEvent::ResizeRejected(remote_id, cols, rows) => {
            // 숨은 mirror의 거절은 실패로 올리지 않는다. 보이게 되면 스윕이 다시 요청한다.
            let drawn = sess
                .state
                .remote_to_local
                .get(&remote_id)
                .is_some_and(|&local| host.draws_mirror(local));
            if drawn {
                sess.state.resize_sync.on_rejected(remote_id, cols, rows);
            } else {
                sess.state
                    .resize_sync
                    .abandon_rejected(remote_id, cols, rows);
            }
        }
        MirrorEvent::ResizeRedraw(remote_id, received) => {
            apply_resize_redraw(sess, host, remote_id, received);
        }
        MirrorEvent::Resize(remote_id, cols, rows, received) => {
            sess.state.resize_sync.on_resize(remote_id, cols, rows);
            if let Some(&local) = sess.state.remote_to_local.get(&remote_id)
                && let Some(t) = host.engine.runtime.terminals.get_mut(local)
            {
                // 서버가 정한 크기라 숨은 mirror에서도 grid를 바꾼다. 구 서버에서만 크기 응답으로
                // 재그리기 구간을 연다.
                if t.resize(cols, rows) && !sess.transport.resize_redraw {
                    t.note_resize_redraw_at(received);
                }
                host.engine.runtime.terminals.settle_deferred_size(local);
            }
        }
        MirrorEvent::Activity(remote_id, busy) => {
            if let Some(&local) = sess.state.remote_to_local.get(&remote_id) {
                host.engine.set_mirror_surface_busy(local, busy);
            }
        }
        MirrorEvent::NotificationSound(_) => {
            // 서버는 알림을 만든 순간 한 번 보낸다. 받는 쪽의 소리 설정을 따른다. 손실 표지 뒤에 온
            // 것은 버린 스트림의 소리라 재동기화가 끝날 때까지 내지 않는다.
            if sess.state.resync_pending.is_none()
                && host.engine.runtime.settings.notification.sound
            {
                sess.state.notification_sounds += 1;
            }
        }
        MirrorEvent::Cwd(remote_id, cwd) => {
            if let Some(&local) = sess.state.remote_to_local.get(&remote_id) {
                host.engine.set_mirror_surface_cwd(local, cwd);
            }
        }
        MirrorEvent::Foreground(remote_id, name) => {
            if let Some(&local) = sess.state.remote_to_local.get(&remote_id) {
                host.engine.set_mirror_surface_foreground(local, name);
            }
        }
        MirrorEvent::Attention(remote_id, kind) => {
            // 서버 상태를 반영할 때 로컬 해제 요청을 다시 forward하지 않는다.
            if let Some(&local) = sess.state.remote_to_local.get(&remote_id) {
                host.engine.set_mirror_surface_attention(
                    local,
                    kind.map(crate::core::AttentionKind::from_wire),
                );
            }
        }
        MirrorEvent::StructuralFailed(op_id, reason) => {
            sess.state.pending_op_focus.remove(&op_id);
            sess.state.settle_structural(op_id, false, false);
            let epoch = sess.transport.frame_tx.epoch();
            user_waits::structural_failed(&mut host.state.attach_pending, &epoch, op_id, &reason);
            agent_origin::apply_structural_failed(
                sess,
                |message, kind| host.toast(message, kind),
                op_id,
                reason,
            );
        }
        MirrorEvent::WorkspaceCreated(op_id, ws) => workspace_created(sess, host, op_id, ws),
        MirrorEvent::StructuralSucceeded(op_id, created, history, workspace_closed) => {
            structural_succeeded(
                sess,
                host,
                plugin_manager,
                op_id,
                created,
                history,
                workspace_closed,
            );
        }
        MirrorEvent::StructuralDelta {
            workspace_id,
            tree,
            surfaces,
        } => {
            let new_remote =
                user_waits::unmapped_remote_ids(&surfaces, &sess.state.remote_to_local);
            let pending_focus = sess.state.next_delta_focus.take();
            let removed_markdown = apply_mirror_structural_delta(
                &mut host.state.navigation,
                sess,
                host.engine,
                workspace_id,
                &tree,
                &surfaces,
                pending_focus,
            );
            match removed_markdown {
                Ok(removed) => {
                    let focus = user_waits::structural_applied(
                        host.state,
                        host.engine.core,
                        &sess.transport.frame_tx.epoch(),
                        host.view.as_ref(),
                        (&sess.state.remote_to_local, &new_remote),
                    );
                    host.focus_surface(sess.state.local_workspace, focus);
                    host.state.reconcile_presentation(host.engine);
                    let documents = removed.markdown.into_iter().chain(removed.html);
                    super::super::documents::destroy(plugin_manager, documents);
                }
                Err(error) => {
                    tracing::warn!(
                        "mirror delta could not obtain its fixed identity reservation: {error}"
                    );
                    begin_resync(sess, host, 1);
                }
            }
        }
        MirrorEvent::ExplorerOp(value) => apply_explorer_event(sess, host, value),
        MirrorEvent::AgentChild(msg) => {
            crate::remote::agent_children::client_receive(sess.state.local_workspace, msg)
        }
        MirrorEvent::GraphHop(msg) => {
            if let Some(peer) = crate::remote::graph_hop::mirrors::peer_of(
                sess.state.local_workspace,
                &sess.transport.frame_tx.epoch(),
            ) {
                crate::remote::graph_hop::receive(peer, msg);
            }
        }
        MirrorEvent::TerminalRead {
            request_id,
            outcome,
        } => crate::remote::terminal_read::client::receive(
            &sess.transport.frame_tx.epoch(),
            request_id,
            outcome,
        ),
        MirrorEvent::FileDownload {
            request_id,
            outcome,
        } => crate::remote::file_download::client::client().receive(
            &sess.transport.frame_tx.epoch(),
            request_id,
            outcome,
        ),
        MirrorEvent::CaptureResult {
            upload_id,
            ok,
            path,
            reason,
            image,
            image_reason,
        } => apply_capture_result(
            sess,
            host,
            upload_id,
            MirrorCaptureResult {
                ok,
                path,
                reason,
                image,
                image_reason,
            },
        ),
        ev @ MirrorEvent::ListDirResult { .. } => list_dir::apply(sess, host, ev),
        MirrorEvent::GitQueryResult {
            request_id,
            ok,
            kind,
            data,
            truncated,
            reason,
        } => {
            host.state.attach_pending.query_result(
                &sess.transport.frame_tx.epoch(),
                request_id,
                true,
            );
            apply_git_query_result_event(
                plugin_manager,
                host.state,
                sess.state.git_query_requesters.remove(&request_id),
                MirrorResultEnvelope {
                    request_id,
                    ok,
                    truncated,
                    reason,
                },
                kind,
                data,
            );
        }
        MirrorEvent::MarkdownContentResult {
            request_id,
            surface_id,
            ok,
            file,
            source,
            truncated,
            reason,
        } => {
            host.state.attach_pending.query_result(
                &sess.transport.frame_tx.epoch(),
                request_id,
                false,
            );
            apply_markdown_content_result_event(
                sess,
                host,
                plugin_manager,
                request_id,
                surface_id,
                ok,
                file,
                source,
                truncated,
                reason,
            );
        }
        MirrorEvent::MarkdownChanged { surface_id } => {
            #[cfg(all(
                feature = "gui",
                any(target_os = "linux", target_os = "macos", windows)
            ))]
            super::super::html::http::source_changed(sess, host.engine, surface_id);
            // 이 세션이 mirror하지 않는 문서의 신호는 무시한다.
            if let Some(local) = markdown_mirror_local(sess, surface_id) {
                push_markdown_changed(plugin_manager, local);
            }
        }
        event @ (MirrorEvent::MeshEditSupport(..) | MirrorEvent::MeshEditOutcome { .. }) => {
            apply_edit(sess, host, event)
        }
        MirrorEvent::Mesh(remote_id, generation, frame_seq, full, bytes, cursor) => {
            if let Some(&local) = sess.state.remote_to_local.get(&remote_id) {
                host.engine
                    .remote
                    .client
                    .attach_mesh_frames
                    .update(local, bytes, generation, frame_seq, full, cursor);
            }
        }
    }
}

impl MirrorHost<'_, '_> {
    /// 이 mirror를 창이 지금 그리는가. parked engine은 창이 없어 숨은 것이다.
    /// 창 상태는 View가 마지막으로 읽은 값(`window_drawn`)을 쓴다.
    fn draws_mirror(&self, local: u32) -> bool {
        self.windowed
            && self.state.window_drawn
            && !self.state.fullscreen_stage_active()
            && self.state.draws_surface(self.engine.core, local)
    }
}

fn apply_edit(sess: &AttachClientSession, host: &mut MirrorHost<'_, '_>, event: MirrorEvent) {
    if !sess.transport.mesh_edit_relay
        || !sess.transport.frame_tx.epoch().is_active()
        || sess.state.resync_pending.is_some()
    {
        return;
    }
    match event {
        MirrorEvent::MeshEditSupport(remote, enabled) => {
            if let Some(&local) = sess.state.remote_to_local.get(&remote) {
                host.engine
                    .remote
                    .client
                    .attach_mesh_frames
                    .set_edit_support(local, enabled);
            }
        }
        MirrorEvent::MeshEditOutcome {
            surface_id,
            edit_id,
            acted,
            index,
            last,
            copied,
        } => {
            if let Some(&local) = sess.state.remote_to_local.get(&surface_id)
                && host.draws_mirror(local)
                && let Some(slot) = host
                    .engine
                    .remote
                    .client
                    .attach_mesh_frames
                    .edits
                    .get(&local)
            {
                slot.receive(edit_id, acted, index, last, copied);
                (host.engine.runtime.waker)();
            }
        }
        _ => unreachable!("only mesh edit messages"),
    }
}

fn workspace_created(
    sess: &mut AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    op_id: u64,
    ws: u32,
) {
    if let Some(PendingOpFocus::OpenWorkspace { activate }) =
        sess.state.pending_op_focus.get(&op_id).cloned()
    {
        sess.state.pending_op_focus.remove(&op_id);
        sess.state.settle_structural(op_id, true, false);
        sess.state.agent_requests.forget_structural(op_id);
        let epoch = sess.transport.frame_tx.epoch();
        let activate = activate
            && host.state.attach_pending.permits_legacy_focus(
                &epoch,
                op_id,
                &host.state.navigation,
                host.view.as_ref(),
            );
        host.state.attach_pending.result(&epoch, op_id, None, true);
        sess.state.created_workspaces.push((op_id, ws, activate));
    }
}
fn structural_succeeded(
    sess: &mut AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    plugin_manager: &mut Option<crate::plugin::PluginManager>,
    op_id: u64,
    created: Option<u32>,
    history: tasty_remote::client_session::CloseHistory,
    workspace_closed: bool,
) {
    if matches!(
        sess.state.pending_op_focus.get(&op_id),
        Some(PendingOpFocus::OpenWorkspace { .. })
    ) {
        apply_one_mirror_event(
            sess,
            host,
            plugin_manager,
            MirrorEvent::StructuralFailed(op_id, Some("missing created workspace id".into())),
        );
        return;
    }
    // 서버가 workspace를 닫았다고 회신한 연결만 닫힘으로 표시한다. 정리는 이벤트 적용 뒤 출력 루프가 한다.
    sess.state.settle_structural(op_id, true, workspace_closed);
    // 결과 정산이 receipt를 바꾸기 전에 원 요청 View를 확인한다.
    if let Some(warning) = close_warning(history)
        && let Some(view) = user_waits::unanswered_request_view(
            &host.state.attach_pending,
            &sess.transport.frame_tx.epoch(),
            op_id,
        )
    {
        host.toast_for(&view, warning, crate::adapters::ui::ToastKind::Warning);
    }
    let focus = user_waits::structural_succeeded(
        host.state,
        &sess.transport.frame_tx.epoch(),
        (op_id, created),
        host.view.as_ref(),
        &sess.state.remote_to_local,
    );
    host.focus_surface(sess.state.local_workspace, focus);
    // 성공한 요청의 포커스 의도는 다음 delta가 한 번 소비한다.
    sess.state.agent_requests.forget_structural(op_id);
    if let Some(intent) = sess.state.pending_op_focus.remove(&op_id)
        && host.state.attach_pending.permits_legacy_focus(
            &sess.transport.frame_tx.epoch(),
            op_id,
            &host.state.navigation,
            host.view.as_ref(),
        )
    {
        sess.state.next_delta_focus = Some(intent);
    }
}

fn apply_explorer_event(
    sess: &mut AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    value: serde_json::Value,
) {
    use tasty_ipc::favorites::Reply;
    if value["event"] != tasty_ipc::favorites::RESULT {
        sess.transport.explorer_inbox.push(value);
        return;
    }
    if !sess.transport.favorite_support {
        return;
    }
    let Ok(Reply::ExplorerFavoritesResult { result }) = serde_json::from_value(value) else {
        return;
    };
    match result {
        Ok(rows) => {
            let items = rows
                .into_iter()
                .map(|r| crate::core::explorer_favorites::ExplorerFavorite {
                    label: r.label,
                    path: r.path.into(),
                })
                .collect();
            host.engine
                .remote
                .client
                .remote_favorites
                .insert(sess.state.local_workspace, items);
        }
        Err(reason) => tracing::warn!(%reason,"remote favorites request rejected"),
    }
}

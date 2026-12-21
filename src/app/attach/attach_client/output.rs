//! Apply ordered incoming events to windowed or parked mirror engines.

mod apply_event;
mod copies;

#[cfg(test)]
#[path = "output/tests/capture_tests.rs"]
mod capture_tests;
#[cfg(test)]
#[path = "output/tests/close_history_tests.rs"]
mod close_history_tests;
#[cfg(test)]
#[path = "output/tests/close_order_tests.rs"]
mod close_order_tests;
#[cfg(test)]
#[path = "output/tests/home_probe_tests.rs"]
mod home_probe_tests;
#[cfg(test)]
#[path = "output/tests/http_tests.rs"]
mod http_tests;
#[cfg(test)]
#[path = "output/tests/last_surface_close_tests.rs"]
mod last_surface_close_tests;
mod list_dir;
#[cfg(test)]
#[path = "output/tests/object_lifecycle_tests.rs"]
mod object_lifecycle_tests;
#[cfg(test)]
#[path = "output/tests/popup_boundary_tests.rs"]
mod popup_boundary_tests;
mod remote_entry;
#[cfg(test)]
#[path = "output/tests/remote_entry_tests.rs"]
mod remote_entry_tests;
#[cfg(test)]
pub(super) mod tests;
use super::agent_origin;
use super::connection::find_parked_with_workspace;
use super::deliver_git_query_result;
use super::mirror_objects::MirrorObjects;
use super::navigation::{capture_focused_remote, set_focus_to_surface};
use super::projection::{build_mirror_workspace, lease_mirror_ids, mirror_id_needs};
use super::resources::{
    install_mirror_fallbacks, push_markdown_changed, push_markdown_content_result,
};
use super::round_intake::RoundIntake;
use super::survivors::{keep_terminal_resize_state, merge_survivor_mapping};
use super::user_waits;
use crate::app::App;
use crate::app::window_access::engines_mut;
use crate::ipc::stream::StreamTag;
use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_session::EngineId;
use crate::state::navigation::SelectionScratch;
use crate::view::ui::View as _;
use apply_event::apply_one_mirror_event;
use serde_json::Value;
use tasty_remote::client_session::{
    AttachClientSession, MirrorEvent, PendingOpFocus, SessionState,
};

impl App {
    fn open_created_workspaces(&mut self, idx: usize, engine: EngineId) {
        for (op, ws, activate) in
            std::mem::take(&mut self.remote.sessions[idx].state.created_workspaces)
        {
            if let Err(error) = self.open_created_workspace(idx, engine, op, ws, activate) {
                let epoch = self.remote.sessions[idx].transport.frame_tx.epoch();
                super::op_runs::failed(&epoch, op, Some(&error.to_string()));
                tracing::warn!("workspace {ws} created; mirror failed: {error}");
                if activate
                    && let Ok(target) = self.mirror_install_target(Some(engine), None, None, false)
                {
                    self.toast_attach_failure(&target, &error.to_string());
                }
            }
        }
    }

    fn open_created_workspace(
        &mut self,
        index: usize,
        engine: EngineId,
        op: u64,
        workspace: u32,
        activate: bool,
    ) -> anyhow::Result<()> {
        let session = &self.remote.sessions[index];
        let mut target = self.mirror_install_target(Some(engine), None, None, activate)?;
        target.user = activate;
        target.profile = session.state.profile.clone();
        target.run = super::op_runs::take_for_install(&session.transport.frame_tx.epoch(), op);
        let endpoint = session
            .transport
            .endpoint
            .clone()
            .ok_or_else(|| anyhow::anyhow!("original endpoint unavailable"))?;
        let port = session.state.bulk_port;
        self.queue_mirror_connection(
            target,
            port,
            workspace,
            Some(tasty_remote::transport::AttachEndpoint::reuse(
                endpoint, port,
            )),
        )
    }

    /// 출력 회차 하나: 관측 → 설치 → 이벤트 적용 → 처리.
    ///
    /// 창이 있는 engine, parked engine 순서로 적용 대상을 찾은 뒤 출력 버퍼를 비운다.
    /// 대상이 없으면 버퍼를 유지한다. 정리도 같은 범위에서 찾고, 고아 판정은 임시 engine까지 찾는다.
    pub(crate) fn apply_attach_client_output(&mut self) {
        let intake = self.observe_round();
        self.finish_round(intake);
    }

    /// 관측 뒤의 단계. 같은 회차의 판정은 모두 `intake`와 관측 단계가 쓴 표지·고정 사유를 쓴다.
    pub(crate) fn finish_round(&mut self, intake: RoundIntake) {
        self.poll_pending_mirror_installs(&intake);
        super::op_runs::end_closed_connections();
        if self.remote.sessions.is_empty() {
            return;
        }
        let mut dead: Vec<usize> = Vec::new();
        let mut closed: Vec<usize> = Vec::new();
        let mut unknown_close: Vec<u32> = Vec::new();
        let mut reconnecting: Vec<usize> = Vec::new();
        let mut resyncing: Vec<usize> = Vec::new();
        let mut stopped: Vec<(usize, bool)> = Vec::new();
        for idx in 0..self.remote.sessions.len() {
            let (local_ws, phase, saved_row) = {
                let sess = &self.remote.sessions[idx];
                (
                    sess.state.local_workspace,
                    sess.state.phase,
                    sess.state.saved_row,
                )
            };

            // 막힌 저장 행은 손실 복구로도 다시 붙지 않는다. 이벤트 적용은 복구 안내를 내지 않고, 처리는
            // 재동기화 대신 멈춘다.
            let blocked = saved_row.is_some_and(|row| self.row_blocked(row));
            let host = mirror_engine_host(self, local_ws);
            let previous = self.popup_layout_before_mirror(host.and_then(|h| h.engine_id(self)));
            // delta 뒤의 출력도 갱신된 ID 매핑을 써야 하므로 세션을 복제하지 않고 나눠 빌린다.
            match host {
                Some(MirrorOutputHost::Window(wid)) => {
                    let sess = &mut self.remote.sessions[idx];
                    let mut pair = engines_mut!(self).window_pair(wid);
                    let mut mirror_host = pair.as_mut().map(|(m, engine)| {
                        let view = m.base.state.identity();
                        MirrorHost::windowed(&mut m.state, engine)
                            .for_view(view)
                            .row_blocked(blocked)
                            .with_copies(&mut self.attach_copies)
                    });
                    if let Some(host) = mirror_host.as_mut() {
                        resume_resync_in_window(sess, host);
                    }
                    let applied =
                        apply_pending_mirror_output(sess, mirror_host, &mut self.plugin_manager);
                    if applied && let Some((main, _)) = pair {
                        main.mark_dirty_from(crate::view::RepaintSource::AttachMirror);
                    }
                }
                Some(MirrorOutputHost::Parked(id)) => {
                    let sess = &mut self.remote.sessions[idx];
                    let (state, mut engine) = engines_mut!(self)
                        .parked_session(id)
                        .expect("mirror_output_host가 방금 찾은 parked engine");
                    let host = MirrorHost::parked(state, &mut engine)
                        .row_blocked(blocked)
                        .with_copies(&mut self.attach_copies);
                    apply_pending_mirror_output(sess, Some(host), &mut self.plugin_manager);
                }
                None => {}
            }
            self.finish_mirror_popup_layout(previous);
            if let Some(engine) = host.and_then(|h| h.engine_id(self)) {
                self.open_created_workspaces(idx, engine);
            }
            // 같은 묶음에 손실 통지와 EOF가 올 수 있어 이벤트 적용 뒤 재attach 여부를 확인한다.
            let sess = &mut self.remote.sessions[idx];
            let events_deferred = sess.transport.output.has_pending();
            let (disposition, unknown) = route_session_end(sess, phase, events_deferred, blocked);
            if unknown {
                unknown_close.push(sess.state.local_workspace);
            }
            match disposition {
                DisconnectDisposition::Resync => resyncing.push(idx),
                DisconnectDisposition::Reconnect => reconnecting.push(idx),
                DisconnectDisposition::Stop if saved_row.is_some() => stopped.push((idx, false)),
                DisconnectDisposition::StopThenConnect if saved_row.is_some() => {
                    stopped.push((idx, true))
                }
                DisconnectDisposition::Stop | DisconnectDisposition::StopThenConnect => {
                    dead.push(idx)
                }
                DisconnectDisposition::Cleanup => {
                    if !self.hold_incoming_mirror(idx) {
                        dead.push(idx);
                    }
                }
                DisconnectDisposition::ServerClosed => closed.push(idx),
                DisconnectDisposition::None => {}
            }
        }
        for &idx in &resyncing {
            if !self.resync_session(idx) {
                if self.remote.sessions[idx].state.saved_row.is_some() {
                    reconnecting.push(idx);
                } else {
                    dead.push(idx);
                }
            }
        }
        self.play_attach_notification_sounds();
        // 이번 묶음에서 받은 원격 자식 통지·결과를 세션이 정리되기 전에 적용한다.
        self.pump_agent_children();
        self.pump_terminal_reads();
        self.pump_graph_hops();
        self.pump_file_downloads();
        self.notify_unknown_closes(unknown_close);
        for &idx in &reconnecting {
            self.reconnect_ended_session(idx);
        }
        let restart: Vec<u32> = stopped
            .iter()
            .filter_map(|&(idx, connect_after)| self.stop_saved_row(idx, connect_after))
            .collect();
        self.fail_copies_of_ending_sessions(&[dead.as_slice(), &closed].concat());
        self.end_sessions(&dead, &closed);
        // 멈춤 뒤에 미룬 명시 연결을 지금 시작한다. 세션 인덱스가 바뀐 뒤라 행으로 찾는다.
        for row in restart {
            self.connect_after_stop(row);
        }
    }
}

/// 이벤트를 적용한 뒤 세션의 끝을 정한다. `phase`는 이벤트 적용 전에 읽은 값이다.
/// 두 번째 값은 회신 없이 끝난 서버 닫기가 있어 결과를 모른다고 알려야 하는지다.
///
/// 순서: 서버 닫기 성공 회신 → 관측·설치 단계가 지금 전송에 정한 멈춤 → 관측한 끝(처리하지 않은 것만).
/// 정한 멈춤은 ID 예약을 기다리는 이벤트가 남아 있으면 다음 회차로 미룬다. 그 이벤트에 닫기 회신이
/// 있을 수 있기 때문이다. 미룬 동안 명시적 연결이 와 멈춤에 연결 의사를 남겼으면 `StopThenConnect`다.
/// 서버 닫기 성공 회신이 같은 회차에 있으면 그 의사는 세션과 함께 버려진다. `blocked`는 저장 행이 막혀 있다는 뜻이다. 막힌 행의 손실 복구(재동기화)는
/// 멈춤이 되고, 같은 이유로 남은 이벤트가 있으면 지금 전송의 멈춤으로 미룬다.
fn route_session_end(
    sess: &mut AttachClientSession,
    phase: SessionState,
    events_deferred: bool,
    blocked: bool,
) -> (DisconnectDisposition, bool) {
    let disposition =
        if sess.state.workspace_close == tasty_remote::client_session::WorkspaceClose::Closed {
            DisconnectDisposition::ServerClosed
        } else if sess
            .state
            .stop_after_events
            .as_ref()
            .is_some_and(|stop| stop.is_for(&sess.transport.frame_tx.epoch()))
        {
            if events_deferred {
                DisconnectDisposition::None
            } else {
                match sess.state.stop_after_events.take() {
                    Some(stop) if stop.connect_after => DisconnectDisposition::StopThenConnect,
                    _ => DisconnectDisposition::Stop,
                }
            }
        } else {
            // 다른 전송에 정한 멈춤은 지금 전송의 것이 아니다.
            sess.state.stop_after_events = None;
            match classify_observed_end(sess, phase) {
                DisconnectDisposition::Resync if blocked && events_deferred => {
                    sess.state.stop_after_events =
                        Some(tasty_remote::client_session::DeferredStop::new(
                            sess.transport.frame_tx.epoch(),
                        ));
                    DisconnectDisposition::None
                }
                DisconnectDisposition::Resync if blocked => DisconnectDisposition::Stop,
                observed => observed.after_discard(sess, phase, events_deferred),
            }
        };
    // 결과 불명은 Connected 세션의 끝을 처리하는 이 자리에서 알리고 그 요청에 알렸다고 기록한다. 재연결
    // 중인 세션의 멈춤은 여기서 알리지 않는다. 같은 epoch 에서 다시 처리되는 Connected 세션과 사용자 끊기는
    // 기록을 보고 다시 알리지 않는다.
    let unknown = phase == SessionState::Connected
        && matches!(
            disposition,
            DisconnectDisposition::Resync
                | DisconnectDisposition::Reconnect
                | DisconnectDisposition::Stop
                | DisconnectDisposition::StopThenConnect
                | DisconnectDisposition::Cleanup
        )
        && super::workspace_close::take_unknown_close_notice(sess);
    (disposition, unknown)
}

/// 관측 단계가 기록한 끝을 한 번만 분류한다. 지금 전송의 끝이 아니거나 이미 분류한 끝은 None이다.
/// 강제 끊김은 정식 종료라 재연결·재동기화하지 않는다.
fn classify_observed_end(
    sess: &mut AttachClientSession,
    phase: SessionState,
) -> DisconnectDisposition {
    tasty_remote::driver::Driver {
        phase,
        resync_released: sess.resync_released(),
        reconnect: sess.state.saved_row.is_some(),
    }
    .observe(
        &sess.transport.frame_tx.epoch(),
        sess.state.observed_end.as_mut(),
    )
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MirrorOutputHost {
    Window(winit::window::WindowId),
    Parked(EngineId),
}

impl MirrorOutputHost {
    pub(super) fn engine_id(self, app: &App) -> Option<EngineId> {
        match self {
            Self::Window(window) => app.engines.of_window(window),
            Self::Parked(engine) => Some(engine),
        }
    }
}

/// 창이 있는 engine을 우선하고 없으면 parked engine에서 찾는다. None이면 버퍼를 비우지 않는다.
/// 이 mirror workspace 를 가진 engine. 원격 자식 처리도 출력 적용과 같은 범위를 쓴다.
pub(super) fn mirror_engine_host(app: &App, local_workspace: u32) -> Option<MirrorOutputHost> {
    mirror_output_host(
        app.find_main_with_workspace(local_workspace),
        app.engines().parked_with_ids().map(|(id, e)| (id, e.core)),
        local_workspace,
    )
}

fn mirror_output_host<'a>(
    windowed: Option<winit::window::WindowId>,
    parked: impl IntoIterator<Item = (EngineId, &'a crate::core::CoreState)>,
    local_workspace: u32,
) -> Option<MirrorOutputHost> {
    windowed.map(MirrorOutputHost::Window).or_else(|| {
        find_parked_with_workspace(parked, local_workspace).map(MirrorOutputHost::Parked)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DisconnectDisposition {
    None,
    Resync,
    Reconnect,
    /// 재연결·재동기화하지 않고 멈춘다. 저장된 원격 행은 끊긴 행으로 남고, 에이전트 mirror는 정리한다.
    /// 서버의 강제 끊기와 관측·설치 단계가 정한 멈춤이 여기로 온다.
    Stop,
    /// 정한 멈춤을 적용한 뒤 미룬 동안 받은 명시적 연결을 잇는다(`App::stop_saved_row`).
    StopThenConnect,
    Cleanup,
    /// 서버가 workspace를 닫았다고 회신했다. 재연결 없이 로컬에서 정리한다.
    ServerClosed,
}

impl From<tasty_remote::driver::Command> for DisconnectDisposition {
    fn from(value: tasty_remote::driver::Command) -> Self {
        use tasty_remote::driver::Command;
        match value {
            Command::None => Self::None,
            Command::Stop => Self::Stop,
            Command::Reconnect => Self::Reconnect,
            Command::Resync => Self::Resync,
            Command::Cleanup => Self::Cleanup,
        }
    }
}

#[cfg(test)]
fn disconnect_disposition(
    disconnected: bool,
    state: SessionState,
    resync_released: bool,
    saved_row: bool,
) -> DisconnectDisposition {
    if !disconnected {
        return DisconnectDisposition::None;
    }
    tasty_remote::driver::Driver {
        phase: state,
        resync_released,
        reconnect: saved_row,
    }
    .ended(tasty_remote::transport_end::EndReason::Lost)
    .into()
}

/// 창과 parked 상태의 공통 적용 대상. 창이 있어야 의미 있는 toast만 구별한다.
struct MirrorHost<'a, 'engine> {
    state: &'a mut crate::state::MainViewState,
    engine: &'a mut EngineMut<'engine>,
    windowed: bool,
    /// 창의 View. 요청한 View에만 보내는 안내(캡처 회신)가 대조한다.
    view: Option<std::sync::Weak<()>>,
    /// 저장 행이 막혀 손실 복구가 다시 붙지 않는다. 복구 안내를 내지 않는다.
    row_blocked: bool,
    /// 원격 프로그램의 OSC 52 쓰기 진행. 시험 등 진행 표시가 없는 적용은 `None`이다.
    copies: Option<&'a mut crate::remote::copy_progress::CopyProgress>,
}

impl<'a, 'engine> MirrorHost<'a, 'engine> {
    fn focus_surface(&mut self, workspace: u32, surface: Option<u32>) {
        if let Some(surface) = surface
            && let Some(index) = self.engine.find_workspace_index_for_id(workspace)
            && let Some(workspace) = self.engine.workspace_at(index)
        {
            let workspaces = self.engine.workspaces();
            let mut scratch = SelectionScratch::load(&workspaces);
            set_focus_to_surface(&mut scratch, workspace, surface);
            self.state.navigation.store(&workspaces, scratch);
        }
    }

    fn windowed(
        state: &'a mut crate::state::MainViewState,
        engine: &'a mut EngineMut<'engine>,
    ) -> Self {
        Self {
            state,
            engine,
            windowed: true,
            view: None,
            row_blocked: false,
            copies: None,
        }
    }

    fn for_view(mut self, view: std::sync::Weak<()>) -> Self {
        self.view = Some(view);
        self
    }

    fn row_blocked(mut self, blocked: bool) -> Self {
        self.row_blocked = blocked;
        self
    }

    /// 요청을 만든 View가 지금 이 창의 View 일 때만 안내한다.
    fn toast_for(
        &mut self,
        origin: &std::sync::Weak<()>,
        message: String,
        kind: crate::adapters::ui::ToastKind,
    ) {
        if self.view.as_ref().is_some_and(|view| view.ptr_eq(origin)) {
            self.toast(message, kind);
        } else {
            tracing::debug!("attach mirror: 요청한 View 가 아니라 안내 생략 — {message}");
        }
    }

    fn parked(
        state: &'a mut crate::state::MainViewState,
        engine: &'a mut EngineMut<'engine>,
    ) -> Self {
        Self {
            state,
            engine,
            windowed: false,
            view: None,
            row_blocked: false,
            copies: None,
        }
    }

    /// 적용 대상이 준비된 뒤 버퍼를 비우고 순서대로 적용한다.
    fn drain_and_apply(
        &mut self,
        sess: &mut AttachClientSession,
        plugin_manager: &mut Option<crate::plugin::PluginManager>,
    ) -> bool {
        let drained = sess.transport.output.drain();
        let changed = !drained.is_empty();
        if changed {
            apply_mirror_events(sess, self, plugin_manager, drained);
        }
        super::html::synchronize(sess, self.engine) || changed
    }

    fn toast(&mut self, message: String, kind: crate::adapters::ui::ToastKind) {
        if self.windowed {
            self.state
                .toasts
                .push(message, kind, crate::adapters::ui::ToastScope::Window);
        } else {
            tracing::info!("attach mirror: parked engine 이라 toast 생략 — {message}");
        }
    }
}

/// 적용 대상이 없으면 버퍼를 유지해 다음 수신 이벤트나 주기 확인에서 다시 처리한다.
fn apply_pending_mirror_output(
    sess: &mut AttachClientSession,
    host: Option<MirrorHost<'_, '_>>,
    plugin_manager: &mut Option<crate::plugin::PluginManager>,
) -> bool {
    let Some(mut host) = host else {
        return false;
    };
    let applied = host.drain_and_apply(sess, plugin_manager);
    host.state
        .popups
        .refresh_layout(host.state.window_key.get(), host.engine);
    applied
}

fn apply_mirror_events(
    sess: &mut AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    plugin_manager: &mut Option<crate::plugin::PluginManager>,
    events: Vec<MirrorEvent>,
) {
    let epoch = sess.transport.frame_tx.epoch();
    let mut remaining = events.into_iter();
    while let Some(ev) = remaining.next() {
        if !epoch.is_active() || !epoch.same(&sess.transport.frame_tx.epoch()) {
            break;
        }
        if let MirrorEvent::StructuralDelta { tree, surfaces, .. } = &ev {
            let admission = mirror_id_needs(tree, surfaces.len(), false).and_then(|needed| {
                host.engine
                    .runtime
                    .ids
                    .ensure(&needed)
                    .map_err(anyhow::Error::new)
            });
            if let Err(error) = admission {
                if matches!(
                    error.downcast_ref::<crate::runtime::journaling::id_reservations::ReservationError>(),
                    Some(crate::runtime::journaling::id_reservations::ReservationError::Pending)
                ) {
                    let mut tail = vec![ev];
                    tail.extend(remaining);
                    sess.transport.output.restore_front(tail);
                    (host.engine.runtime.waker)();
                } else {
                    tracing::warn!("mirror structural identity reservation failed: {error}");
                    // 사유만 올린다. 쓰기 스레드가 reader를 기다린 뒤 확정한다.
                    sess.transport.frame_tx.retire();
                    sess.transport
                        .end
                        .raise(tasty_remote::transport_end::EndReason::Lost);
                }
                return;
            }
        }
        apply_one_mirror_event(sess, host, plugin_manager, ev);
    }
}

/// 손실 통지마다 스트림 표지를 바꾼다. 이미 재attach 대기 중이면 손실 수를 누적한다.
/// parked 상태에서는 창을 다시 찾을 때까지 Detach를 미룬다.
fn begin_resync(sess: &mut AttachClientSession, host: &mut MirrorHost<'_, '_>, frames: u64) {
    for &local in sess.state.remote_to_local.values() {
        if let Some(t) = host.engine.runtime.terminals.get_mut(local) {
            // 끊긴 뒤의 바이트는 이어지지 않는다. 스트림 표지를 바꾸고 미완성 시퀀스와 옛 스트림 질의의
            // 늦은 응답을 버린다.
            t.break_stream();
        }
        host.engine
            .remote
            .client
            .attach_mesh_frames
            .set_edit_support(local, false);
        host.break_copies(local);
    }
    if let Some(total) = sess.state.resync_pending.as_mut() {
        *total += frames;
        return;
    }
    sess.state.resync_pending = Some(frames);
    if !host.windowed {
        sess.state.resync_awaiting_window = true;
        tracing::warn!(
            "attach mirror: mirror workspace {} — 서버가 이 연결의 프레임 {frames} 장을 버렸다. 창이 없어(parked) 재attach 를 창이 돌아올 때까지 미룬다",
            sess.state.local_workspace
        );
        return;
    }
    tracing::warn!(
        "attach mirror: mirror workspace {} — 서버가 이 연결의 프레임 {frames} 장을 버렸다. 옛 연결을 놓고 재attach 한다",
        sess.state.local_workspace
    );
    release_for_resync(sess, host);
}

fn resume_resync_in_window(sess: &mut AttachClientSession, host: &mut MirrorHost<'_, '_>) {
    if !sess.state.resync_awaiting_window || !host.windowed {
        return;
    }
    sess.state.resync_awaiting_window = false;
    tracing::info!(
        "attach mirror: mirror workspace {} — 창이 돌아왔다. 미뤄 둔 재attach 를 시작한다(손실 {} 장)",
        sess.state.local_workspace,
        sess.state.resync_pending.unwrap_or(0)
    );
    release_for_resync(sess, host);
}

/// Detach 뒤 EOF를 확인하면 재attach한다. 큐 전송 실패도 끊김 처리를 기다린다.
/// 막힌 저장 행은 처리 단계가 재attach 대신 멈추므로 복구 안내를 내지 않는다. 멈춘 행은 끊긴 행 표시로
/// 보인다.
fn release_for_resync(sess: &mut AttachClientSession, host: &mut MirrorHost<'_, '_>) {
    if let Err(e) = sess.send_frame(StreamTag::Detach, Vec::new()) {
        tracing::warn!("attach mirror: 재동기화용 Detach 를 큐에 못 넣었다 — 끊김을 기다린다: {e}");
    }
    if host.row_blocked {
        tracing::info!(
            "attach mirror: mirror workspace {} — 막힌 저장 행이라 재attach 하지 않아 복구 안내를 생략한다",
            sess.state.local_workspace
        );
        return;
    }
    host.toast(
        crate::i18n::t("attach.toast.mirror_desynced").to_string(),
        crate::adapters::ui::ToastKind::Warning,
    );
}

/// 회신이 말한 범위만 알린다. 이미지 게시 여부를 싣지 않은 옛 서버의 성공은 경로만 쓴 성공이다.
fn show_mirror_capture_result(
    host: &mut MirrorHost<'_, '_>,
    origin: &std::sync::Weak<()>,
    result: MirrorCaptureResult,
) {
    use crate::adapters::ui::ToastKind;
    let MirrorCaptureResult {
        ok,
        path,
        reason,
        image,
        image_reason,
    } = result;
    // 경로·사유는 길이를 모른다. 꼬리가 잘려 파일 이름이 사라지지 않도록 가운데를 줄인다.
    let with_detail = |key: &str, detail: Option<String>| {
        let base = crate::i18n::t(key);
        match detail {
            Some(d) if !d.is_empty() => {
                crate::i18n::fit_fragment(&d, |fragment| format!("{base} ({fragment})"))
            }
            _ => base.to_string(),
        }
    };
    let (msg, kind) = match (ok, image) {
        (false, _) => (
            with_detail("attach.toast.mirror_capture_failed", reason),
            ToastKind::Warning,
        ),
        (true, Some(true)) => (
            with_detail("attach.toast.mirror_capture_saved", path),
            ToastKind::Success,
        ),
        (true, Some(false)) => (
            with_detail("attach.toast.mirror_capture_path_only", image_reason),
            ToastKind::Warning,
        ),
        // 경로는 클립보드에 있다. 붙이면 토스트 길이 한도에 걸려 안내가 잘린다.
        (true, None) => (
            crate::i18n::t("attach.toast.mirror_capture_path_only_old_server").to_string(),
            ToastKind::Info,
        ),
    };
    host.toast_for(origin, msg, kind);
}

/// 기다리는 업로드의 회신만 안내한다. 이미 답한 업로드의 중복 회신이나 끊긴 뒤 정리한
/// 업로드의 늦은 회신을 다른 요청의 결과로 보이지 않게 한다.
fn apply_capture_result(
    sess: &mut AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    upload_id: Option<u64>,
    result: MirrorCaptureResult,
) {
    let Some(origin) = upload_id.and_then(|id| sess.state.capture_uploads.remove(&id)) else {
        tracing::debug!(
            ?upload_id,
            ok = result.ok,
            "attach mirror: 기다리지 않는 캡처 회신이라 안내하지 않는다"
        );
        return;
    };
    // 클립보드 쓰기만 실패한 회신에도 저장 경로가 있으며, 그 경로는 붙여넣을 수 있다.
    if let (Some(paste), Some(path)) = (
        host.engine
            .remote
            .client
            .mirror_capture_pastes
            .get_mut(&sess.state.local_workspace),
        result.path.as_ref(),
    ) {
        paste.remote_path = Some(path.clone());
    }
    show_mirror_capture_result(host, &origin, result);
}

/// `MirrorEvent::CaptureResult` 중 안내에 쓰는 필드.
struct MirrorCaptureResult {
    ok: bool,
    path: Option<String>,
    reason: Option<String>,
    image: Option<bool>,
    image_reason: Option<String>,
}

/// 원격 회신이 공통으로 싣는 결과 봉투.
struct MirrorResultEnvelope {
    request_id: u64,
    ok: bool,
    truncated: bool,
    reason: Option<String>,
}

/// 요청한 plugin에 결과를 전달한다. 요청 기록이 없으면 오래된 회신으로 보고 무시한다.
fn apply_git_query_result_event(
    plugin_manager: &mut Option<crate::plugin::PluginManager>,
    state: &mut crate::state::MainViewState,
    requester: Option<String>,
    envelope: MirrorResultEnvelope,
    kind: String,
    data: Option<Value>,
) {
    let MirrorResultEnvelope {
        request_id,
        ok,
        truncated,
        reason,
    } = envelope;
    let Some(requester) = requester else {
        return;
    };
    let payload = serde_json::json!({
        "request_id": request_id,
        "ok": ok,
        "kind": kind,
        "data": data,
        "truncated": truncated,
        "reason": reason,
    });
    let popups = deliver_git_query_result(plugin_manager, &requester, &payload);
    state.plugin_mesh_popup_pending_repaint.extend(popups);
}

fn markdown_mirror_local(sess: &AttachClientSession, remote_surface_id: u32) -> Option<u32> {
    let &local = sess.state.remote_to_local.get(&remote_surface_id)?;
    sess.state.markdown_locals.contains(&local).then_some(local)
}

/// 원격 ID를 로컬 markdown ID로 바꿔 회신한다. leaf가 사라졌거나 kind가 바뀌었으면 무시한다.
/// 회신 마감 만료 처리로 이미 실패로 끝낸 요청의 늦은 회신도 plugin에 보내지 않는다.
#[allow(clippy::too_many_arguments)] // reason: wire 회신 필드를 풀어 받는다(GitQueryResult 적용과 같은 형태)
fn apply_markdown_content_result_event(
    sess: &mut AttachClientSession,
    host: &mut MirrorHost<'_, '_>,
    plugin_manager: &mut Option<crate::plugin::PluginManager>,
    request_id: u64,
    remote_surface_id: u32,
    ok: bool,
    file: Option<String>,
    source: Option<String>,
    truncated: bool,
    reason: Option<String>,
) {
    let agent_origin = sess.state.agent_requests.take_markdown(request_id);
    if !sess.state.markdown_requests.answer(request_id) {
        tracing::debug!("markdown_content_result {request_id}: 기다리던 요청이 아니라 버린다");
        return;
    }
    let Some(local) = markdown_mirror_local(sess, remote_surface_id) else {
        return;
    };
    let payload = serde_json::json!({
        "surface_id": local,
        "request_id": request_id,
        "ok": ok,
        "file": file,
        "source": source,
        "truncated": truncated,
        "reason": reason,
    });
    push_markdown_content_result(plugin_manager, &payload);
    if ok && truncated {
        agent_origin::notify_markdown_truncated(
            |message, kind| host.toast(message, kind),
            local,
            agent_origin,
        );
    }
}

/// 새 구조를 반영하되 살아남은 surface의 로컬 ID·자원과 사용자의 포커스를 보존한다.
/// 순수 로컬 포커스 이동은 서버에 전달하지 않으므로 원격 포커스를 그대로 덮어쓰지 않는다.
/// 사라진 로컬 markdown ID를 반환해 호출자가 플러그인에 destroy를 보낼 수 있게 한다.
fn apply_mirror_structural_delta(
    navigation: &mut crate::state::navigation::NavigationState,
    sess: &mut AttachClientSession,
    engine: &mut EngineMut<'_>,
    workspace_id: u32,
    tree: &Value,
    surfaces: &[Value],
    pending_focus: Option<PendingOpFocus>,
) -> anyhow::Result<tasty_remote::client_session::RetiredDocuments> {
    let ids = lease_mirror_ids(
        &engine.runtime.ids,
        &engine.runtime.waker,
        tree,
        surfaces.len(),
        false,
    )?;

    // 짓는 동안의 선택은 지금 트리에서 불러온 작업판에 쓰고, 성공·실패 모두 끝에 트리에 저장한다.
    let mut scratch = SelectionScratch::load(&engine.workspaces());
    let old_focused_remote: Option<u32> = engine
        .workspaces()
        .into_iter()
        .find(|w| w.id == sess.state.local_workspace)
        .and_then(|ws| capture_focused_remote(&scratch, ws, &sess.state.remote_to_local));
    // 매핑을 바꾼 뒤 실패하거나 트리 갱신을 건너뛰어도 마무리가 그 시점 세션 매핑으로 객체를 나눈다.
    let mut objects = MirrorObjects::open(engine, &sess.state.remote_to_local);
    let applied = (|| -> anyhow::Result<_> {
        let mut mapping = merge_survivor_mapping(
            &sess.state.remote_to_local,
            surfaces,
            &ids,
            &sess.transport.frame_tx,
            &mut objects,
            engine,
        )?;
        let newly_created_remote_ids = std::mem::take(&mut mapping.newly_created_remote_ids);

        super::html::retain(sess, surfaces);
        sess.state.remote_to_local = std::mem::take(&mut mapping.remote_to_local);
        let state = &mut sess.state;
        keep_terminal_resize_state(&mut state.resize_sync, &state.remote_to_local, &mapping);
        let removed = state.replace_document_ids(mapping.markdown_ids(), mapping.html.clone());

        if let Some(pos) = engine
            .workspaces()
            .into_iter()
            .position(|w| w.id == sess.state.local_workspace)
        {
            let name = engine
                .workspace_at(pos)
                .expect("workspace index is valid")
                .name
                .clone();
            let mut ws = build_mirror_workspace(
                &mut sess.state.structure_ids,
                &mut scratch,
                sess.state.local_workspace,
                &name,
                tree,
                &ids,
                &sess.state.remote_to_local,
                &mapping.terminals,
                &mapping.mesh,
                &mapping.explorer,
                &mut mapping.markdown,
            )?;
            install_mirror_fallbacks(&ws, &mut objects, engine);
            ws.mirror = true;

            // 사용자가 새 surface를 만들었다면 옛 포커스 복원보다 새 surface 선택을 우선한다.
            if matches!(pending_focus, Some(PendingOpFocus::NewResource))
                && newly_created_remote_ids.len() == 1
                && let Some(&new_local) = newly_created_remote_ids
                    .first()
                    .and_then(|rid| sess.state.remote_to_local.get(rid))
            {
                set_focus_to_surface(&mut scratch, &ws, new_local);
            } else if old_focused_remote.is_none()
                && let Some(PendingOpFocus::Close { candidates }) = &pending_focus
            {
                // An unmapped placeholder has no remote focus history. Otherwise the
                // rebuilt local path already selected its surviving neighbour. Looking
                // up the old surface globally would follow a move to another parent.
                for remote in candidates {
                    if let Some(&local) = sess.state.remote_to_local.get(remote)
                        && set_focus_to_surface(&mut scratch, &ws, local)
                    {
                        break;
                    }
                }
            }

            objects.place(engine, &mut ws);
            let rest = engine
                .replace_mirror_workspace(ws)
                .unwrap_or_else(|_| panic!("mirror workspace disappeared"));
            objects.absorb(rest);
        } else {
            tracing::warn!(
                "structural delta: mirror workspace {} (remote {workspace_id}) 를 찾지 못해 갱신을 건너뛴다",
                sess.state.local_workspace
            );
        }
        Ok(removed)
    })();
    objects.finish(engine, &sess.state.remote_to_local);
    navigation.store(&engine.workspaces(), scratch);
    applied
}

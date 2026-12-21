//! Server close and local disconnect of a mirror workspace. Only the server's reply closes it.

// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다(`auto_attach::test_rig`와 같다).
#[cfg(all(test, target_os = "linux"))]
#[path = "workspace_close/tests/last_surface_tests.rs"]
mod last_surface_tests;
#[cfg(test)]
mod tests;

use super::attempts::MirrorAttempts;
use crate::app::App;
use crate::ipc::stream::StructuralOp;
use crate::view::ui::View as _;
use tasty_remote::client_session::{AttachClientSession, SessionState, WorkspaceClose};

/// 서버 workspace 닫기를 보내지 않는 이유. 보내지 않은 요청은 성공으로 표시하지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseRefusal {
    /// 연결이 없거나 재연결 중이라 서버에 닫기를 전달할 수 없다.
    Reconnecting,
    /// 서버가 workspace 닫기 capability를 알리지 않은 구버전이다.
    Unsupported,
    /// 같은 mirror의 닫기 회신을 이미 기다리고 있다.
    Pending,
}

impl CloseRefusal {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Reconnecting => "mirror connection is not live; the server close was not sent",
            Self::Unsupported => "the remote Tasty does not support closing a workspace",
            Self::Pending => "a server close of this workspace is already waiting for its result",
        }
    }

    fn message_key(self) -> &'static str {
        match self {
            Self::Reconnecting => "attach.toast.workspace_close_reconnecting",
            Self::Unsupported => "attach.toast.workspace_close_unsupported",
            Self::Pending => "attach.toast.workspace_close_pending",
        }
    }
}

/// 이 연결로 서버 닫기를 보낼 수 있는지 판정한다. 이미 닫힌 연결도 다시 보내지 않는다.
pub(super) fn refusal_of(session: &AttachClientSession) -> Option<CloseRefusal> {
    if session.state.phase != SessionState::Connected
        || !session.transport.frame_tx.epoch().is_active()
    {
        return Some(CloseRefusal::Reconnecting);
    }
    if !session.transport.workspace_close {
        return Some(CloseRefusal::Unsupported);
    }
    match session.state.workspace_close {
        WorkspaceClose::Idle => None,
        WorkspaceClose::Pending(_) | WorkspaceClose::Unanswered(_) | WorkspaceClose::Closed => {
            Some(CloseRefusal::Pending)
        }
    }
}

/// 준비된 닫기 frame을 실제로 보내기 직전의 판정. 앞서 보낸 닫기가 회신을 기다리거나 이미 성공했으면
/// 보내지 않는다. 보내면 기다리던 op id를 덮어써 그 성공 회신을 잃는다.
pub(crate) fn send_refusal(session: &AttachClientSession) -> Option<CloseRefusal> {
    match session.state.workspace_close {
        WorkspaceClose::Idle => None,
        WorkspaceClose::Pending(_) | WorkspaceClose::Unanswered(_) | WorkspaceClose::Closed => {
            Some(CloseRefusal::Pending)
        }
    }
}

/// 닫기 frame을 보낸 연결이 그 op의 회신을 기다리게 한다.
pub(crate) fn note_sent(session: &mut AttachClientSession, op_id: u64) {
    session.state.workspace_close = WorkspaceClose::Pending(op_id);
}

/// 회신을 받지 못한 채 연결이 끝난 닫기의 결과 불명을 지금 알릴지. 아직 알리지 않은 요청이면 알린
/// 것으로 기록하고(`Unanswered`) 참을 돌려준다. 같은 요청은 다시 참이 되지 않는다. 처리 단계와 사용자
/// 끊기가 같은 기록을 본다.
pub(super) fn take_unknown_close_notice(session: &mut AttachClientSession) -> bool {
    match session.state.workspace_close {
        WorkspaceClose::Pending(op_id) => {
            session.state.workspace_close = WorkspaceClose::Unanswered(op_id);
            true
        }
        WorkspaceClose::Idle | WorkspaceClose::Unanswered(_) | WorkspaceClose::Closed => false,
    }
}

/// 이 mirror의 재연결을 위해 진행 중인 endpoint·connection 시도를 취소한다. 다른 mirror의 시도는 유지한다.
pub(super) fn cancel_mirror_attempts(
    attempts: &mut MirrorAttempts,
    remote: &mut tasty_remote::outbound::Remote,
    local_workspace: u32,
) -> usize {
    cancel_mirror_attempts_for(
        attempts,
        remote,
        local_workspace,
        "the mirror workspace was disconnected by the user",
    )
}

/// mirror 연결 끊기의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MirrorDisconnect {
    /// 이번 호출이 연결이나 진행 중인 시도를 끊었다. 저장된 원격 행이면 호출 전 상태 이름이 있다.
    Disconnected {
        previous_state: Option<&'static str>,
    },
    /// 저장된 원격 행이 이미 끊겨 있었다(연결·시도 없음). 끊음 표지만 남겼다.
    AlreadyDisconnected { previous_state: &'static str },
    /// 저장된 원격 행도, attach 세션이 있는 mirror도 아니다.
    NotMirror,
}

/// 시도가 이 mirror의 재연결이거나 이 저장된 원격 행의 연결인지.
fn attempt_targets(target: &super::pending::PendingMirrorInstall, local_workspace: u32) -> bool {
    target.reconnect.as_ref().map(|(id, _)| *id) == Some(local_workspace)
        || target.row == Some(local_workspace)
}

/// 이 행을 위해 진행 중인 endpoint·connection 시도 수. 취소하지 않고 센다.
fn row_attempt_count(attempts: &MirrorAttempts, row: u32) -> usize {
    let mine = |target: &super::pending::PendingMirrorInstall| attempt_targets(target, row);
    attempts
        .endpoint_snapshot()
        .iter()
        .filter(|(_, target)| mine(target))
        .count()
        + attempts
            .connection_snapshot()
            .iter()
            .filter(|(_, target)| mine(target))
            .count()
}

/// `reason`은 취소한 시도의 run에 남는다. 저장된 원격 행이면 첫 연결 시도도 취소한다.
pub(super) fn cancel_mirror_attempts_for(
    attempts: &mut MirrorAttempts,
    remote: &mut tasty_remote::outbound::Remote,
    local_workspace: u32,
    reason: &str,
) -> usize {
    let mine =
        |target: &super::pending::PendingMirrorInstall| attempt_targets(target, local_workspace);
    let mut cancelled = 0;
    for (token, target) in attempts.endpoint_snapshot() {
        if mine(&target) {
            target.cancel_run(reason);
            attempts.cancel_endpoint(&token, remote);
            cancelled += 1;
        }
    }
    for (ticket, target) in attempts.connection_snapshot() {
        if mine(&target) {
            target.cancel_run(reason);
            attempts.cancel_connection(ticket, remote);
            cancelled += 1;
        }
    }
    cancelled
}

/// 저장된 원격 행 닫기 확인이 어느 형태로 열리는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SavedRowClose {
    pub(crate) row: u32,
    /// 마지막 탭·pane·surface 닫기로 workspace가 비는 경우다. 확인에 그 한 줄을 더한다.
    pub(crate) last: bool,
}

/// 사용자 구조 요청이 저장된 원격 행의 workspace를 원격에서 닫게 되는지 판정한다.
/// workspace 닫기와, 지우는 surface가 그 workspace의 전부인 탭·pane·surface 닫기가 해당한다.
pub(crate) fn saved_row_close(
    core: &crate::core::CoreState,
    intent: &crate::app::command::DomainIntent,
) -> Option<SavedRowClose> {
    use crate::app::command::DomainIntent as D;
    let index = crate::core::state::mirror_workspace_index_for_structural(core, intent)?;
    let workspace = core.workspace_at(index)?;
    if !workspace.is_saved_remote_row() {
        return None;
    }
    let removed: Vec<u32> = match intent {
        D::CloseWorkspace { .. } => {
            return Some(SavedRowClose {
                row: workspace.id,
                last: false,
            });
        }
        D::CloseSurface { surface_id, .. } => vec![*surface_id],
        D::CloseTab { tab_id } => {
            let pane = core.find_pane_by_id(core.find_pane_for_tab(*tab_id)?)?;
            pane.tabs
                .iter()
                .find(|tab| tab.id == *tab_id)?
                .all_surface_ids()
        }
        D::ClosePane { pane_id } => core.find_pane_by_id(*pane_id)?.all_surface_ids(),
        _ => return None,
    };
    empties_saved_row(workspace, &removed)
}

/// 화면이 mirror로 바로 보내는 구조 요청(`Intent::ForwardMirror`)이 저장된 원격 행을 비우는지 판정한다.
/// 그 행의 마지막 surface 닫기만 해당한다. 탭·pane 닫기는 그 부모의 마지막이면 서버가 적용하지 않으므로
/// (workspace까지 넓히는 것은 surface 닫기뿐이다) 묻지 않는다.
pub(crate) fn forwarded_saved_row_close(
    core: &crate::core::CoreState,
    op: &StructuralOp,
) -> Option<SavedRowClose> {
    let StructuralOp::CloseSurface { surface_id } = op else {
        return None;
    };
    let (index, _) = core.find_workspace_index_for_surface(*surface_id)?;
    let workspace = core.workspace_at(index)?;
    if !workspace.is_saved_remote_row() {
        return None;
    }
    empties_saved_row(workspace, &[*surface_id])
}

/// 지우는 surface가 저장된 원격 행 workspace의 전부이면 마지막 닫기 확인이다.
fn empties_saved_row(
    workspace: &crate::model::Workspace,
    removed: &[u32],
) -> Option<SavedRowClose> {
    let all = workspace.all_surface_ids();
    (!all.is_empty() && all.iter().all(|surface| removed.contains(surface))).then_some(
        SavedRowClose {
            row: workspace.id,
            last: true,
        },
    )
}

/// 사용자 요청만 묻는다. 확인에서 다시 온 요청과 에이전트 요청은 바로 보낸다.
fn asks_before_close(origin: &crate::intent::IntentOrigin) -> bool {
    origin.is_user()
        && !crate::adapters::ui::popup::kinds::confirm_close_remote::is_confirmed(origin)
}

impl App {
    /// 저장된 원격 행의 연결·로컬 닫기 요청이면 처리하고 true다.
    pub(crate) fn take_saved_row_intent(&mut self, body: &crate::intent::Intent) -> bool {
        let crate::intent::Intent::SavedRow {
            workspace_id,
            action,
        } = body
        else {
            return false;
        };
        self.apply_saved_row_action(*workspace_id, *action);
        true
    }

    /// 사용자가 저장된 원격 행을 원격에서 닫게 되는 요청이면 확인 대화를 열고 true다. 확인에서 다시 온
    /// 요청과 에이전트 요청은 바로 보낸다.
    pub(crate) fn hold_saved_row_close(
        &mut self,
        id: crate::runtime::engine::engine_session::EngineId,
        origin: &crate::intent::IntentOrigin,
        intent: &crate::app::command::DomainIntent,
    ) -> bool {
        if !asks_before_close(origin) {
            return false;
        }
        let Some(close) = self
            .engines
            .get(id)
            .and_then(|session| saved_row_close(session.core, intent))
        else {
            return false;
        };
        if let Some(context) = self.engines_mut().resolve(id) {
            crate::adapters::ui::popup::kinds::confirm_close_remote::open(
                context.state,
                close,
                intent.clone(),
            );
        }
        true
    }

    /// `hold_saved_row_close`와 같되 화면이 mirror로 바로 보내는 구조 요청(`Intent::ForwardMirror`)을
    /// 판정한다. 확인하면 같은 요청을 같은 포커스 후보와 함께 다시 보낸다.
    pub(crate) fn hold_forwarded_saved_row_close(
        &mut self,
        id: crate::runtime::engine::engine_session::EngineId,
        origin: &crate::intent::IntentOrigin,
        op: &StructuralOp,
        close_focus_candidates: &[u32],
    ) -> bool {
        if !asks_before_close(origin) {
            return false;
        }
        let Some(close) = self
            .engines
            .get(id)
            .and_then(|session| forwarded_saved_row_close(session.core, op))
        else {
            return false;
        };
        if let Some(context) = self.engines_mut().resolve(id) {
            crate::adapters::ui::popup::kinds::confirm_close_remote::open_forward(
                context.state,
                close,
                op.clone(),
                close_focus_candidates.to_vec(),
            );
        }
        true
    }

    /// 서버 workspace 닫기를 보내기 전에 연결 상태를 확인한다. 다른 op에는 None이다.
    pub(crate) fn workspace_close_refusal(&self, op: &StructuralOp) -> Option<CloseRefusal> {
        let StructuralOp::CloseWorkspace { anchor_surface_id } = op else {
            return None;
        };
        match self.remote.sessions.iter().find(|session| {
            session
                .state
                .remote_to_local
                .values()
                .any(|local| local == anchor_surface_id)
        }) {
            Some(session) => refusal_of(session),
            None => Some(CloseRefusal::Reconnecting),
        }
    }

    /// 보내지 않은 서버 닫기를 요청한 창에 알린다. 에이전트 요청은 로그만 남긴다.
    pub(crate) fn report_workspace_close_refusal(
        &mut self,
        engine: crate::runtime::engine::engine_session::EngineId,
        origin: &crate::intent::IntentOrigin,
        refusal: CloseRefusal,
    ) {
        tracing::warn!("remote workspace close refused: {}", refusal.reason());
        if !origin.is_user() {
            return;
        }
        if let Some(context) = self.engines_mut().resolve(engine)
            && let Some(view) = context.view
        {
            context.state.toasts.push(
                crate::i18n::t(refusal.message_key()).to_string(),
                crate::adapters::ui::ToastKind::Warning,
                crate::adapters::ui::ToastScope::Window,
            );
            view.mark_dirty();
        }
    }

    /// 사용자가 mirror 연결을 끊는다. 서버 workspace와 프로세스는 유지한다.
    /// 저장된 원격 행은 형상을 남긴 끊긴 행이 되고 명시적으로 연결할 때까지 자동으로 붙지 않는다.
    /// 시도 중인 행도 시도를 취소하고 같은 상태가 된다. 에이전트 mirror는 로컬 mirror와 세션을 정리한다.
    pub(crate) fn disconnect_mirror_workspace(&mut self, workspace_id: u32) -> MirrorDisconnect {
        if self.saved_row_binding(workspace_id).is_some() {
            return self.disconnect_saved_row(workspace_id);
        }
        let Some(index) = self
            .remote
            .sessions
            .iter()
            .position(|session| session.state.local_workspace == workspace_id)
        else {
            tracing::info!("mirror disconnect: workspace {workspace_id} has no attach session");
            return MirrorDisconnect::NotMirror;
        };
        let cancelled = cancel_mirror_attempts(
            &mut self.state.mirror_attempts,
            &mut self.remote,
            workspace_id,
        );
        if take_unknown_close_notice(&mut self.remote.sessions[index]) {
            self.toast_mirror_window(
                workspace_id,
                "attach.toast.workspace_close_unknown",
                crate::adapters::ui::ToastKind::Warning,
            );
        }
        let session = self.remote.sessions.remove(index);
        tracing::info!(
            "mirror disconnect: local ws {workspace_id} (remote ws {}, phase {:?}, cancelled attempts {cancelled})",
            session.state.remote_workspace,
            session.state.phase
        );
        self.end_mirror_locally(session);
        MirrorDisconnect::Disconnected {
            previous_state: None,
        }
    }

    /// 저장된 원격 행의 연결을 사용자가 끊는다. 연결·시도가 없는 행은 끊음 표지만 남긴다.
    /// 상태는 시도를 취소하기 전에 읽는다. 취소가 `remote.active`를 지워 `connecting`이
    /// `not_connected`로 바뀌기 때문이다.
    fn disconnect_saved_row(&mut self, row: u32) -> MirrorDisconnect {
        let previous_state = self.row_state_name(row);
        let idle = matches!(previous_state, "disconnected" | "failed" | "not_connected");
        if idle && row_attempt_count(&self.state.mirror_attempts, row) == 0 {
            // 이미 끊긴 행은 토큰 교체·닫기 결과 안내·Detach·재연결 표지를 다시 만들지 않는다. 멈춤에 남은
            // 연결 의사는 사용자의 마지막 뜻이 끊기라 버린다.
            self.remote.user_disconnected.insert(row);
            // 사용자가 직접 끊었으니 팝업은 원격 끊음이 아니라 사용자 끊음을 말한다.
            self.remote.force_detached.remove(&row);
            self.drop_connect_after_stop(row);
            tracing::info!(
                "mirror disconnect: saved remote row {row} was already {previous_state}"
            );
            return MirrorDisconnect::AlreadyDisconnected { previous_state };
        }
        let cancelled =
            self.abandon_row_attempts(row, "the mirror workspace was disconnected by the user");
        self.remote.user_disconnected.insert(row);
        self.remote.force_detached.remove(&row);
        if let Some(index) = self
            .remote
            .sessions
            .iter()
            .position(|session| session.state.local_workspace == row)
        {
            if take_unknown_close_notice(&mut self.remote.sessions[index]) {
                self.toast_mirror_window(
                    row,
                    "attach.toast.workspace_close_unknown",
                    crate::adapters::ui::ToastKind::Warning,
                );
            }
            // 사용자가 놓은 전송의 닫기 결과는 방금 알렸거나 처리 단계가 이미 알렸고, 그 전송에 정한 멈춤도
            // 여기서 끝난다. 다음 회차가 같은 안내를 다시 내거나 끊긴 행에 멈춤을 다시 적용하지 않는다.
            let state = &mut self.remote.sessions[index].state;
            state.workspace_close = Default::default();
            state.stop_after_events = None;
            if let Some(end) = state.observed_end.as_mut() {
                end.resync_discarded = false;
            }
            if let Err(error) = self.remote.sessions[index]
                .send_frame(crate::ipc::stream::StreamTag::Detach, Vec::new())
            {
                tracing::debug!(%error, "detach notice could not reach the writer");
            }
            self.enter_disconnected(row);
        }
        tracing::info!(
            "mirror disconnect: saved remote row {row} (cancelled attempts {cancelled})"
        );
        MirrorDisconnect::Disconnected {
            previous_state: Some(previous_state),
        }
    }

    /// 저장된 원격 행의 메뉴·팝업 동작을 적용한다. 행이 이미 없으면 아무것도 하지 않는다.
    pub(crate) fn apply_saved_row_action(
        &mut self,
        row: u32,
        action: crate::intent::SavedRowAction,
    ) {
        if self.saved_row_binding(row).is_none() {
            tracing::info!("saved remote row {row}: gone before {action:?}");
            return;
        }
        match action {
            crate::intent::SavedRowAction::Connect => self.connect_saved_row(row, true),
            crate::intent::SavedRowAction::CloseLocally => self.close_saved_row_locally(row),
        }
    }

    /// 저장된 원격 행을 이 Tasty에서 없앤다. 붙어 있으면 Detach만 보내고 원격 workspace는 남긴다.
    /// 끊긴 상태여도 되고, 진행 중인 시도와 이 행을 기다리던 요청의 연결도 함께 끝난다.
    fn close_saved_row_locally(&mut self, row: u32) {
        let cancelled =
            cancel_mirror_attempts(&mut self.state.mirror_attempts, &mut self.remote, row);
        for session in self.engines.all_sessions_mut() {
            if session.core_state.has_workspace(row) {
                session
                    .remote
                    .client
                    .row_tokens
                    .insert(row, std::sync::Arc::new(()));
            }
        }
        if let Some(index) = self
            .remote
            .sessions
            .iter()
            .position(|session| session.state.local_workspace == row)
        {
            let session = self.remote.sessions.remove(index);
            self.end_mirror_locally(session);
        } else {
            self.remove_unattached_row(row);
        }
        tracing::info!("saved remote row {row} closed locally (cancelled attempts {cancelled})");
    }

    /// 서버 닫기 성공이나 사용자 연결 끊기로 끝난 mirror를 정리한다. 원격발 끊김과 달리 재연결하지 않는다.
    /// 정리로 바뀐 선택을 전환으로 읽지 않도록 직전 활성 workspace를 맞춘다.
    pub(super) fn end_mirror_locally(&mut self, session: AttachClientSession) {
        self.fail_copies_of_ending_session(&session);
        cancel_mirror_attempts(
            &mut self.state.mirror_attempts,
            &mut self.remote,
            session.state.local_workspace,
        );
        self.cleanup_mirror_workspace(&session, false);
        self.remote.last_active_ws = self
            .focused_pair()
            .and_then(|(main, engine)| {
                engine
                    .core
                    .workspace_at(main.state.active_workspace_index(engine.core))
            })
            .map(|workspace| workspace.id);
        // transport drop이 socket·worker·소유 tunnel을 Remote retirement로 넘긴다.
        drop(session);
    }

    /// 회신 전에 끊긴 닫기는 성공으로 단정하지 않고 결과를 모른다고 알린다.
    pub(super) fn notify_unknown_closes(&mut self, workspaces: Vec<u32>) {
        for workspace in workspaces {
            self.toast_mirror_window(
                workspace,
                "attach.toast.workspace_close_unknown",
                crate::adapters::ui::ToastKind::Warning,
            );
        }
    }

    /// 원격발로 끊긴 세션(`dead`)과 서버가 닫은 세션(`closed`)을 정리한다. 두 목록은 겹치지 않으며
    /// 인덱스는 뒤에서부터 지운다.
    pub(super) fn end_sessions(&mut self, dead: &[usize], closed: &[usize]) {
        let mut ended: Vec<(usize, bool)> = dead
            .iter()
            .map(|&idx| (idx, false))
            .chain(closed.iter().map(|&idx| (idx, true)))
            .collect();
        ended.sort_unstable();
        for &(idx, server_closed) in ended.iter().rev() {
            let session = self.remote.sessions.remove(idx);
            if server_closed {
                self.end_server_closed_mirror(session);
            } else {
                self.cleanup_mirror_workspace(&session, true);
            }
        }
    }

    fn end_server_closed_mirror(&mut self, session: AttachClientSession) {
        let workspace = session.state.local_workspace;
        self.toast_mirror_window(
            workspace,
            "attach.toast.workspace_closed_on_server",
            crate::adapters::ui::ToastKind::Success,
        );
        tracing::info!(
            "attach mirror: local ws {workspace} (remote ws {}) closed on the server",
            session.state.remote_workspace
        );
        self.end_mirror_locally(session);
    }

    /// mirror가 있는 창에 안내한다. 창이 없는 parked mirror는 로그만 남긴다.
    pub(super) fn toast_mirror_window(
        &mut self,
        local_workspace: u32,
        key: &'static str,
        kind: crate::adapters::ui::ToastKind,
    ) {
        #[cfg(all(test, target_os = "linux"))]
        notice_log::record(local_workspace, key);
        for (_, main, engine) in self.engines_mut().window_pairs() {
            if engine
                .workspaces()
                .into_iter()
                .any(|workspace| workspace.id == local_workspace)
            {
                main.state.toasts.push(
                    crate::i18n::t(key).to_string(),
                    kind,
                    crate::adapters::ui::ToastScope::Window,
                );
                main.mark_dirty();
                return;
            }
        }
        tracing::info!("mirror {local_workspace}: no window for notice {key}");
    }
}

/// 시험 전용: 이 스레드에서 `toast_mirror_window`가 받은 안내. App 시험 장치는 창 View가 없어 토스트를
/// 직접 볼 수 없으므로 안내 경로의 호출을 센다. 그 시험처럼 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod notice_log {
    use std::cell::RefCell;

    thread_local! {
        static NOTICES: RefCell<Vec<(u32, &'static str)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(local_workspace: u32, key: &'static str) {
        NOTICES.with(|log| log.borrow_mut().push((local_workspace, key)));
    }

    /// `local_workspace`에 낸 `key` 안내의 수.
    pub(crate) fn count(local_workspace: u32, key: &str) -> usize {
        NOTICES.with(|log| {
            log.borrow()
                .iter()
                .filter(|(workspace, k)| *workspace == local_workspace && *k == key)
                .count()
        })
    }
}

//! 출력 회차의 관측 단계. 회차마다 한 번, 설치·이벤트 적용·처리보다 먼저 돈다.
//!
//! 관측은 연결 결과를 거두고, 만료된 재연결 구간을 끝내고, 등록된 연결 시도의 스냅샷을 찍은 뒤 세션
//! 전송의 확정된 끝을 한 번씩 읽는다. 연결을 준비하는 동안 서버가 점유를 강제로 풀어 보낸 거절도
//! 준비된 연결의 강제 끊김과 같이 여기서 거둔다. 강제 끊김 표지는 여기(만료로 버린 시도의 늦은 거절 포함)와,
//! 버리는 시도의 거절과 강제 끊김을 남기는 재연결 시간의 만료(`end_expired_reconnect_windows`)에서만 쓴다. 만료는 끝낼 행이 있으면 도착한 연결
//! 결과를 스스로 거두며, 관측의 스냅샷 전이나 회차 밖(재연결 예약·endpoint 결과 소비)에서만 돈다. 그래서 같은
//! 회차의 설치 검사와 처리는 같은 관측 결과(표지와 고정 사유)를 본다. 관측 뒤에 확정된 끝은 다음 회차의
//! 몫이다. 관측 뒤 같은 회차에 반납하는 준비된 전송의 끝은 표지 근거로 쓰지 않는다.

use super::pending::PendingMirrorInstall;
use crate::app::App;
use std::collections::HashSet;
use tasty_remote::client_session::{ObservedEnd, SessionState, WorkspaceClose};
use tasty_remote::pending_connection::ConnectionTicket;
use tasty_remote::transport_end::EndReason;

/// 관측 단계가 설치 단계에 넘기는 것.
pub(crate) struct RoundIntake {
    /// 관측 시점에 등록된 연결 시도 전부. 설치 단계는 이 목록만 돈다. 같은 회차의 처리 단계가 새로
    /// 등록한 시도(재동기화 handshake)는 다음 회차의 스냅샷에 든다.
    pub(crate) tickets: Vec<(ConnectionTicket, PendingMirrorInstall)>,
    /// 관측 단계가 설치 전 강제 끊김(준비 중 강제 끊김 거절 포함)으로 이미 끝낸 시도. 설치 단계는 건너뛴다.
    pub(crate) ended_before_install: HashSet<ConnectionTicket>,
}

/// 준비된 연결이 설치 전에 강제로 끊긴 시도의 run 결과. 저장 행이 아닌 대상(팝업의 새 mirror 등)만 쓴다.
/// 저장 행의 run 은 그 행을 쓰는 요청의 거절과 같은 `server_detached` 문장으로 끝난다.
pub(crate) const FORCE_DETACHED_BEFORE_INSTALL: &str =
    "the remote workspace was force-detached before the connection was installed";

impl App {
    /// 회차의 관측 단계. 결과는 설치 단계(`poll_pending_mirror_installs`)에 넘긴다.
    pub(crate) fn observe_round(&mut self) -> RoundIntake {
        self.collect_connection_results();
        self.end_expired_reconnect_windows();
        let mut tickets = self.state.mirror_attempts.connection_snapshot();
        tickets.retain(|(_, target)| !self.journal.moving_row(target.row));
        let mut forced_rows = Vec::new();
        for session in &mut self.remote.sessions {
            let Some(reason) = session.transport.end.settled() else {
                continue;
            };
            let epoch = session.transport.frame_tx.epoch();
            if session
                .state
                .observed_end
                .as_ref()
                .is_some_and(|end| end.epoch.same(&epoch))
            {
                continue;
            }
            session.state.observed_end = Some(ObservedEnd {
                epoch,
                reason,
                routed: false,
                resync_discarded: false,
            });
            if reason == EndReason::Forced
                && session.state.phase == SessionState::Connected
                && session.state.workspace_close != WorkspaceClose::Closed
                && let Some(row) = session.state.saved_row
            {
                forced_rows.push(row);
            }
        }
        // 준비된 연결 가운데 지금도 유효한 시도의 전송이 강제 끊김으로 확정됐거나, 서버가 연결을 준비하는
        // 동안 점유를 강제로 풀어 첫 Control로 거절했다(문구가 아니라 첫 Control에서 읽은 거절로 판정). 유효하지 않은 시도는 차단 근거로 삼지 않고 설치 단계의 폐기
        // 경로에 맡긴다.
        let forced_ready: Vec<(ConnectionTicket, PendingMirrorInstall)> = tickets
            .iter()
            .filter(|(ticket, target)| {
                self.connection_was_force_detached(*ticket)
                    && self.mirror_install_target_is_current(target)
            })
            .cloned()
            .collect();
        forced_rows.extend(
            forced_ready
                .iter()
                .filter(|(_, target)| target.binding.is_some())
                .filter_map(|(_, target)| target.row),
        );
        for row in forced_rows {
            self.mark_force_detached_target(row);
        }
        let mut ended_before_install = HashSet::new();
        for (ticket, target) in forced_ready {
            self.end_force_detached_before_install(ticket, &target);
            ended_before_install.insert(ticket);
        }
        RoundIntake {
            tickets,
            ended_before_install,
        }
    }

    /// 설치 전 연결을 서버가 강제로 끊었는지. 준비된 연결의 전송 끝이 강제 끊김으로 확정됐거나 첫 Control이
    /// 강제 끊김 거절이었다.
    pub(in crate::app::attach) fn connection_was_force_detached(
        &self,
        ticket: ConnectionTicket,
    ) -> bool {
        self.remote
            .prepared_connection(ticket)
            .is_some_and(|prepared| prepared.transport.end.settled() == Some(EndReason::Forced))
            || self.remote.connection_refused_as_force_detached(ticket)
    }

    /// 준비된 연결이 설치 전에 강제로 끊겼다. 설치하지 않고 연결을 반납하며, 원 run과 그 행에 합류한
    /// run을 같은 실패(저장 행이면 `server_detached` 거절 문장)로 바로 끝낸다. 일반 실패 경로(백오프,
    /// 재연결 실패 처리)는 타지 않는다. 옛 세션의 멈춤과 해제는 같은 회차의 이벤트 적용 뒤 처리 단계가 한다.
    fn end_force_detached_before_install(
        &mut self,
        ticket: ConnectionTicket,
        target: &PendingMirrorInstall,
    ) {
        self.state
            .mirror_attempts
            .cancel_connection(ticket, &mut self.remote);
        tracing::info!(
            row = ?target.row,
            "gui attach: 준비된 연결이 설치 전에 강제로 끊겨 설치하지 않는다"
        );
        let result = target.row.map_or_else(
            || FORCE_DETACHED_BEFORE_INSTALL.to_owned(),
            crate::app::attach::auto_attach::row_use::server_detached_message,
        );
        target.fail_run(result.clone());
        if let Some(row) = target.row {
            for run in self.row_waits.take_runs(row) {
                crate::request_runs::finish(
                    run,
                    crate::request_runs::RunState::Failed,
                    result.clone(),
                    serde_json::json!({ "workspace_id": row }),
                );
            }
            self.remote.active.remove(&row);
        }
        if target.user {
            let reason = crate::i18n::t("cli.attach.force_detached").to_string();
            self.toast_attach_failure(target, &reason);
        }
        if let Some((workspace, epoch)) = &target.reconnect
            && let Some(session) = self.remote.sessions.iter_mut().find(|session| {
                session.state.local_workspace == *workspace
                    && session.transport.frame_tx.epoch().same(epoch)
            })
        {
            session.state.stop_after_events = Some(
                tasty_remote::client_session::DeferredStop::new(session.transport.frame_tx.epoch()),
            );
        }
    }
}

//! 연결 대상이 막히는 순간 같은 대상의 다른 저장 행이 진행하던 자동 연결을 거둔다.
//! docs/dev-guide/attach-behavior.md 의 "client 의 재연결 금지" 참조.

use crate::app::App;
use crate::app::attach::attach_client::saved_row::DropSite;
use std::collections::BTreeSet;
use tasty_model::RemoteBinding;
use tasty_remote::client_session::SessionState;

impl App {
    /// 막힌 대상 `binding`의 행 가운데 `except` 밖의 막힌 행이 진행하던 자동 시도와 재연결 예약을 거둔다. 대상의
    /// 보류를 쓴 뒤에 부른다. 다음 회차까지 두면 이미 큐에 든 시도의 worker가 서버에 attach 요청을 보낼 수 있다.
    ///
    /// `except`는 거절을 받은 행이다. 그 행의 결과와 안내는 부른 쪽이 정한다. 명시적 연결로 풀린 행과 사용자가
    /// 요청한 시도가 진행 중인 행은 남긴다. 서버가 이미 받아들인 자동 연결은 설치하지 않고 반납한다. 설치 단계
    /// 도중에 불려도 된다. 그 단계는 취소된 시도를 건너뛴다.
    pub(super) fn stop_other_rows_of_target(&mut self, binding: &RemoteBinding, except: u32) {
        let attempts = &self.state.mirror_attempts;
        let mut rows: BTreeSet<u32> = attempts
            .endpoint_snapshot()
            .into_iter()
            .map(|(_, target)| target)
            .chain(
                attempts
                    .connection_snapshot()
                    .into_iter()
                    .map(|(_, target)| target),
            )
            .filter(|target| target.binding.as_ref() == Some(binding))
            .filter_map(|target| target.row)
            .collect();
        rows.extend(
            self.remote
                .sessions
                .iter()
                .filter(|session| session.state() == SessionState::Reconnecting)
                .filter_map(|session| session.saved_row())
                .filter(|&row| self.saved_row_binding(row).as_ref() == Some(binding)),
        );
        rows.remove(&except);
        for row in rows {
            if self.row_blocked(row) {
                self.stop_blocked_attempts(row);
            }
        }
    }

    /// 막힌 행의 자동 시도와 재연결 예약을 거둔다. 붙어 있는 행은 연결을 유지하고 재동기화 연결만 거둔다.
    pub(super) fn stop_blocked_attempts(&mut self, row: u32) {
        if self.row_session_phase(row) == Some(SessionState::Connected) {
            self.stop_blocked_resync(row);
        } else {
            self.stop_blocked_row(row);
        }
    }

    /// 막힌 행의 자동 재동기화 연결을 거둔다. 세션은 옛 전송이 이미 받은 이벤트를 적용한 뒤 처리 단계가 멈춘다.
    fn stop_blocked_resync(&mut self, row: u32) {
        let attempts = &self.state.mirror_attempts;
        if attempts
            .row_attempts(row)
            .any(|target| !self.auto_attempt_blocked(target))
        {
            return;
        }
        for (ticket, target) in attempts.connection_snapshot() {
            if target.row == Some(row)
                && target.resync
                && self.drop_attempt_for_force_detached_target(&target, DropSite::InstallStage)
            {
                self.state
                    .mirror_attempts
                    .cancel_connection(ticket, &mut self.remote);
            }
        }
    }
}

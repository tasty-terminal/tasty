//! 구조 저널이 중단된 뒤 원격의 결과를 기다리는 쪽을 끝낸다. 중단된 회차는 원격 연결의 결과와 원격이 보낸
//! 메시지를 적용하지 않으므로, 두면 실행 중이거나 응답 기한이 지날 때까지 기다린다.
use super::op_runs;
use crate::app::App;
use crate::request_runs::{RunState, finish};
use serde_json::Value;

impl App {
    /// 아직 적용하지 않은 연결 요청은 실패로, 원격이 적용했을 수 있는 요청은 결과를 모르는 것으로 끝낸다. 연결
    /// 시도는 run이 없어도 모두 취소해 원격에 점유가 남지 않게 한다. 저장 행의 자동 시도에 합류한 run은
    /// `row_waits`가 따로 실패시킨다.
    pub(crate) fn end_remote_waits_while_halted(&mut self) {
        let Some(refusal) = self.journal.halted_refusal() else {
            return;
        };
        self.state
            .mirror_attempts
            .fail_all(&refusal, &mut self.remote);
        for session in self.engines.all_sessions_mut() {
            for (_, _, run, _) in std::mem::take(&mut session.remote.client.pending_gui_attach) {
                finish(run, RunState::Failed, refusal.clone(), Value::Null);
            }
        }
        op_runs::end_unanswered(&refusal);
        self.services.requests.end_waiting(&refusal);
        crate::remote::terminal_read::client::client().fail_waiting(&refusal);
        crate::remote::agent_children::client::client().end_waiting(&refusal);
    }
}

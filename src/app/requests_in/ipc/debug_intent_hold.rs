//! `debug.intent.hold_completions` — 사용자가 낸 구조 변경의 완료 처리를 붙잡았다가 놓는다.
//! 변경은 그대로 확정되고, 그 결과를 화면에 잇는 처리(새 탭으로 포커스를 옮기는 것 등)만 미뤄진다.

use crate::app::App;
use crate::app::requests_in::ipc::IpcStep;
use crate::ipc::protocol::JsonRpcResponse;
use crate::ipc::server::{IpcCommand, send_response};

impl App {
    pub(super) fn ipc_handle_debug_intent_hold(&mut self, cmd: &IpcCommand) -> IpcStep {
        let id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let response = match cmd.request.params.get("hold").map(|hold| hold.as_bool()) {
            Some(None) => JsonRpcResponse::invalid_params(id, "'hold' must be a boolean"),
            hold => {
                if let Some(hold) = hold.flatten() {
                    self.journal.set_intent_completion_hold(hold);
                }
                let held = self.journal.held_intent_completions();
                JsonRpcResponse::success(id, serde_json::json!({ "held": held }))
            }
        };
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }
}

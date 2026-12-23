//! 호스트가 저절로 만드는 workflow workspace 의 생성 요청.
//!
//! 그 workspace 의 첫 터미널은 사용자가 연 것이 아니므로 `general.startup_command` 를 보내지 않는다.
//! 사용자가 그 안에서 직접 연 터미널은 다른 터미널과 같다.

use crate::runtime::engine::engine_session::EngineSession;

/// engine 의 첫 workspace 가 갖는 터미널에 보낼 시작 명령. workflow workspace 를 담는 engine 이면 없다.
pub(in crate::app::journal) fn first_terminal_startup_command(session: &EngineSession) -> String {
    if session.persistence.is_workflow() {
        return String::new();
    }
    session.runtime.settings.general.startup_command.clone()
}

impl super::create::Request {
    /// 만들 터미널에 시작 명령을 보내지 않게 한다.
    pub(super) fn without_startup_command(&mut self) {
        if let Some(shell) = self.input.as_mut().and_then(|input| input.shell.as_mut()) {
            shell.startup_command.clear();
        }
    }
}

#[cfg(not(feature = "gui"))]
impl crate::app::journal::JournalApplication {
    /// workflow workspace 를 만드는 `workspace.create` 요청을 접수한다. engine 하나가 workspace 여러
    /// 개를 가진 호스트가 쓴다.
    pub(crate) fn admit_workflow_workspace(
        &mut self,
        command: &crate::ipc::server::IpcCommand,
    ) -> bool {
        let ticket = self.next_ticket;
        if !self.admit_ipc(command, &crate::ipc::caller::CallerContext::local()) {
            return false;
        }
        if let Some(pending) = self.commands.pending.get_mut(&ticket) {
            pending.workflow_workspace = true;
        }
        true
    }
}

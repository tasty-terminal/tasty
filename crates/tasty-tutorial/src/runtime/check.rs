//! Asking the chosen profile's host whether it is a configured master.
use super::TutorialRuntime;
use crate::network::MasterState;
use crate::request::{CheckFailure, CheckState, RemoteAnswer};

impl TutorialRuntime {
    pub fn check_state(&self) -> &CheckState {
        &self.check
    }

    /// 고른 프로필의 확인을 시작한다. 쓸 수 있는 프로필을 고르지 않았으면 `None`이다. 앞 확인으로 만든 연습 공간은
    /// 버린다.
    pub fn begin_check(&mut self) -> Option<std::sync::Weak<()>> {
        if self.requirement() != Some(crate::Requirement::ConfirmMaster)
            || !self.profile_is_usable(self.profile.as_deref()?)
        {
            return None;
        }
        self.forget_master();
        self.check = CheckState::Running;
        Some(self.check_ticket.issue())
    }

    /// 진행 중인 확인을 버린다. 끝난 확인의 결과는 그대로 둔다.
    pub fn cancel_check(&mut self) {
        self.check_ticket.cancel();
        if self.check == CheckState::Running {
            self.check = CheckState::Idle;
        }
    }

    pub fn matches_check(&self, ticket: &std::sync::Weak<()>) -> bool {
        self.check_ticket.matches(ticket)
    }

    /// 확인의 결과를 받는다. 취소했거나 떠난 확인의 늦은 결과면 버리고 거짓을 돌려준다.
    pub fn finish_check(
        &mut self,
        ticket: &std::sync::Weak<()>,
        result: Result<RemoteAnswer, CheckFailure>,
    ) -> bool {
        if !self.matches_check(ticket) {
            return false;
        }
        self.check_ticket.cancel();
        self.check = match result {
            Err(failure) => CheckState::Failed(failure),
            Ok(RemoteAnswer { role: None, .. }) => CheckState::Failed(CheckFailure::OldVersion),
            Ok(RemoteAnswer {
                role: Some(role),
                device,
                connected,
            }) => match MasterState::of(role, &connected) {
                MasterState::NotMaster => CheckState::Failed(CheckFailure::NotMaster),
                MasterState::NoConnectedNode => CheckState::Failed(CheckFailure::NoConnectedNode),
                MasterState::Configured => {
                    self.master_device = device;
                    CheckState::Succeeded { connected }
                }
            },
        };
        true
    }

    /// 확인된 원격 마스터의 프로필 이름. 없으면 이 컴퓨터에서 진행한다.
    pub fn remote_master(&self) -> Option<&str> {
        match self.check {
            CheckState::Succeeded { .. } => self.profile.as_deref(),
            CheckState::Idle | CheckState::Running | CheckState::Failed(_) => None,
        }
    }

    /// 확인된 원격 마스터의 기기 ID.
    pub fn remote_master_device(&self) -> Option<&str> {
        self.remote_master().and(self.master_device.as_deref())
    }

    /// 마스터를 정한 결과와 그 위에 만든 것(연습 공간, 마친 실습, 실행 기준 목록)을 잊는다.
    pub(super) fn forget_master(&mut self) {
        self.check_ticket.cancel();
        self.check = CheckState::Idle;
        self.practice = None;
        self.known_runs = None;
        self.fulfilled.fill(false);
    }
}

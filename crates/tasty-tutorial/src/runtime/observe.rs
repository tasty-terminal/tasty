//! Judging the steps that read the current network state.
use super::TutorialRuntime;
use crate::catalog::Requirement;
use crate::network::{Judgement, NetworkObservation, RunObservation};
use crate::request::CheckState;

impl TutorialRuntime {
    pub fn network(&self) -> &NetworkObservation {
        &self.network
    }

    pub fn observe_network(&mut self, network: NetworkObservation) {
        self.network = network;
        self.remember_runs();
    }

    /// 상태를 읽어 판정하는 단계의 지금 결과. 그 밖의 단계는 `None`이다.
    pub fn judgement(&self) -> Option<Judgement> {
        self.network
            .judge(self.requirement()?, self.known_runs.as_deref())
    }

    /// 실습에서 낸 새 실행. 여러 번 냈으면 가장 나중 것이다.
    pub fn practice_run(&self) -> Option<&RunObservation> {
        self.network.new_run(self.known_runs.as_deref())
    }

    /// 이미 있던 실행을 알아 새 실행을 가릴 수 있는지.
    pub(crate) fn knows_earlier_runs(&self) -> bool {
        self.known_runs.is_some()
    }

    /// 진행하는 마스터에 연결된 다른 노드의 이름. 원격 마스터면 확인할 때 받은 이름이다.
    pub fn connected_nodes(&self) -> &[String] {
        match &self.check {
            CheckState::Succeeded { connected } => connected,
            CheckState::Idle | CheckState::Running | CheckState::Failed(_) => self
                .network
                .connected
                .ready()
                .map_or(&[], |names| names.as_slice()),
        }
    }

    /// 새 실행을 기다리는 단계에 처음 들어온 때의 실행 목록을 기준으로 남긴다. 아직 읽지 못했으면 처음 읽은 목록이
    /// 기준이다. 뒤로 갔다 돌아와도 처음 기준을 쓴다.
    pub(super) fn remember_runs(&mut self) {
        if self.known_runs.is_none() && self.requirement() == Some(Requirement::NewRun) {
            self.known_runs = self
                .network
                .runs
                .ready()
                .map(|runs| runs.iter().map(|run| run.id.clone()).collect());
        }
    }
}

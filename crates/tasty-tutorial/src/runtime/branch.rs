//! Moving inside one branch of a topic, and choosing the branch or the profile.
use super::{ActiveTutorial, TutorialRuntime};
use crate::catalog::{Requirement, segment};
use crate::network::{MasterState, Reading};
use crate::request::CheckState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceMove {
    Up,
    Down,
}

/// 지금 구간 안에서의 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepPosition {
    /// 1부터 센다.
    pub number: usize,
    pub total: usize,
    /// 돌아갈 앞 단계가 없다. 갈래의 첫 단계에서는 갈래를 고르는 단계로 돌아갈 수 있어 거짓이다.
    pub first: bool,
    /// 다음을 누르면 주제가 끝난다.
    pub last: bool,
}

impl TutorialRuntime {
    /// 지금 단계의 요구. 본체는 이 값으로 어떤 상태를 읽을지 정한다.
    pub fn requirement(&self) -> Option<Requirement> {
        self.active
            .map(|active| self.entry(active.topic).steps[active.step].requirement)
    }

    pub fn position(&self) -> Option<StepPosition> {
        let active = self.active?;
        let topic = self.entry(active.topic);
        let segment = segment(topic.steps, topic.branches, active.step);
        Some(StepPosition {
            number: active.step - segment.start + 1,
            total: segment.len(),
            first: self.previous_step(active).is_none(),
            last: self.requirement() != Some(Requirement::ChooseBranch)
                && self.next_step(active).is_none(),
        })
    }

    pub fn selected_branch(&self) -> Option<usize> {
        self.branch
    }

    /// 갈래를 고르는 단계에서만 받는다. `branch`는 `Entry::branches`의 번호다.
    pub fn choose_branch(&mut self, branch: usize) {
        if self.requirement() == Some(Requirement::ChooseBranch)
            && self
                .active
                .is_some_and(|active| branch < self.entry(active.topic).branches.len())
        {
            self.branch = Some(branch);
        }
    }

    pub fn selected_profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    /// 프로필을 고르는 단계에서, 쓸 수 있는 프로필만 받는다. 다른 프로필로 바꾸면 앞 프로필로 한 확인과 연습
    /// 공간을 버린다. 확인하는 동안에는 바꾸지 않는다.
    pub fn choose_profile(&mut self, name: &str) {
        if self.requirement() == Some(Requirement::ConfirmMaster)
            && self.check != CheckState::Running
            && self.profile.as_deref() != Some(name)
            && self.profile_is_usable(name)
        {
            self.forget_master();
            self.keep_created_through(name);
            self.profile = Some(name.to_owned());
        }
    }

    pub(super) fn profile_is_usable(&self, name: &str) -> bool {
        self.network.profiles.ready().is_some_and(|profiles| {
            profiles
                .iter()
                .any(|profile| !profile.inactive && profile.name == name)
        })
    }

    /// 지금 단계의 목록에서 `row`번째 항목을 고른다. 고를 수 없는 항목이면 그대로 둔다.
    pub(crate) fn choose_row(&mut self, row: usize) {
        match self.requirement() {
            Some(Requirement::ChooseBranch) => self.choose_branch(row),
            Some(Requirement::ConfirmMaster) => {
                let name = self
                    .network
                    .profiles
                    .ready()
                    .and_then(|profiles| profiles.get(row))
                    .map(|profile| profile.name.clone());
                if let Some(name) = name {
                    self.choose_profile(&name);
                }
            }
            _ => {}
        }
    }

    /// 지금 단계의 목록에서 선택을 한 칸 옮긴다. 끝에서는 머물고, 고른 것이 없으면 첫 항목을 고른다. 고를 수 없는
    /// 프로필은 건너뛴다. 고를 목록이 없는 단계면 거짓이다.
    pub fn move_choice(&mut self, direction: ChoiceMove) -> bool {
        let step = |current: Option<usize>, len: usize| match (current, direction) {
            (None, _) => 0,
            (Some(at), ChoiceMove::Up) => at.saturating_sub(1),
            (Some(at), ChoiceMove::Down) => (at + 1).min(len - 1),
        };
        match (self.active, self.requirement()) {
            (Some(active), Some(Requirement::ChooseBranch)) => {
                let len = self.entry(active.topic).branches.len();
                self.choose_branch(step(self.branch, len));
                true
            }
            (Some(_), Some(Requirement::ConfirmMaster)) => {
                let names: Vec<&str> = self
                    .network
                    .profiles
                    .ready()
                    .into_iter()
                    .flatten()
                    .filter(|profile| !profile.inactive)
                    .map(|profile| profile.name.as_str())
                    .collect();
                if names.is_empty() {
                    return false;
                }
                let current = names
                    .iter()
                    .position(|name| Some(*name) == self.profile.as_deref());
                let name = names[step(current, names.len())].to_owned();
                self.choose_profile(&name);
                true
            }
            _ => false,
        }
    }

    /// 지금 단계에 위아래 키로 고를 목록이 있는지. 말풍선이 그 키를 받을지 본체가 정할 때 본다.
    pub fn has_choices(&self) -> bool {
        match self.requirement() {
            Some(Requirement::ChooseBranch) => true,
            Some(Requirement::ConfirmMaster) => self
                .network
                .profiles
                .ready()
                .is_some_and(|profiles| profiles.iter().any(|profile| !profile.inactive)),
            _ => false,
        }
    }

    pub(super) fn local_is_master(&self) -> bool {
        self.network.master_state() == Reading::Ready(MasterState::Configured)
    }

    fn skipped(&self, topic: usize, step: usize) -> bool {
        self.entry(topic).steps[step].requirement == Requirement::ConfirmMaster
            && self.local_is_master()
    }

    /// 다음 단계. 없으면 지금이 마지막이거나 아직 갈래를 고르지 않았다.
    pub(super) fn next_step(&self, active: ActiveTutorial) -> Option<usize> {
        let topic = self.entry(active.topic);
        if topic.steps[active.step].requirement == Requirement::ChooseBranch {
            return self.branch.map(|branch| topic.branches[branch].start);
        }
        (active.step + 1..segment(topic.steps, topic.branches, active.step).end)
            .find(|step| !self.skipped(active.topic, *step))
    }

    pub(super) fn previous_step(&self, active: ActiveTutorial) -> Option<usize> {
        let topic = self.entry(active.topic);
        let start = segment(topic.steps, topic.branches, active.step).start;
        (start..active.step)
            .rev()
            .find(|step| !self.skipped(active.topic, *step))
            .or((start > 0).then_some(0))
    }

    /// 단계를 옮긴다. 떠난 단계가 보낸 요청은 버리고, 갈래를 고르는 단계로 돌아가면 그 갈래에서 만든 것도 잊는다.
    pub(super) fn move_to(&mut self, topic: usize, step: usize) {
        if self.active != Some(ActiveTutorial { topic, step }) {
            // 전에 원격 마스터를 골랐어도 이 컴퓨터가 마스터면 여기서 진행한다.
            let local_takes_over = self.requirement() == Some(Requirement::FindMaster)
                && self.local_is_master()
                && self.remote_master().is_some();
            let check_again = self
                .setup_error
                .take()
                .is_some_and(|error| error.needs_new_check());
            self.cancel_preparation();
            self.cancel_check();
            self.active = Some(ActiveTutorial { topic, step });
            if local_takes_over || self.requirement() == Some(Requirement::ChooseBranch) {
                self.forget_master();
            }
            if check_again {
                // 고른 프로필은 남겨 확인 단계에서 바로 다시 확인하게 한다.
                self.forget_master();
            }
            self.remember_runs();
        }
        self.progress[topic].resume = step;
        self.progress[topic].dirty = true;
    }
}

//! Observed network state and the pure judgement of the steps that read it. The host fills the values in.
use crate::catalog::Requirement;

/// 실습에서 내는 실행의 이름.
pub const PRACTICE_RUN_NAME: &str = "tutorial-where";

/// 본체가 읽어 넣는 값 하나.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reading<T> {
    #[default]
    Loading,
    /// 읽을 수 없다. 값은 까닭이다.
    Unavailable(String),
    Ready(T),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkRole {
    Master,
    Hub,
    #[default]
    Leaf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunnerObservation {
    pub on: bool,
    /// 러너가 켜지면 함께 시작될, 대기 중인 task 수.
    pub waiting: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Waiting,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    /// 끝났는지 확인할 수 없다. 종결이 아니다.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunObservation {
    pub id: String,
    pub name: String,
    pub state: RunState,
    /// 맡은 머신의 이름. 마스터가 스스로 맡았거나 아직 머신을 고르지 않았으면 없다. 마스터의 ID를 몰라 둘을 가릴 수
    /// 없는 동안에는 `Ready`가 아니다.
    pub placed_on: Reading<Option<String>>,
}

/// 화면에 보이는 attach 프로필 하나.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachProfile {
    pub name: String,
    /// 없으면 비어 있다.
    pub label: String,
    /// 표시용 접속 대상.
    pub target: String,
    /// 꺼졌거나 참조한 ssh 프로필이 없어 고를 수 없다.
    pub inactive: bool,
}

/// 네트워크 단계가 판정에 쓰는 값. `role`·`connected`·`profiles`·`machines`는 이 컴퓨터의 것이고,
/// `runner`·`runs`는 연습 공간이 있는 호스트의 것이다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkObservation {
    pub role: NetworkRole,
    /// 자기를 뺀, 상태가 `connected`인 노드의 이름. 마스터가 아니면 판정에 쓰지 않는다.
    pub connected: Reading<Vec<String>>,
    /// attach 프로필. 고를 수 없는 것도 들어 있고, 화면에 보이는 순서다.
    pub profiles: Reading<Vec<AttachProfile>>,
    /// 이 컴퓨터가 아닌, 등록된 머신의 이름.
    pub machines: Reading<Vec<String>>,
    pub runner: Reading<RunnerObservation>,
    /// 만든 순서(오래된 것부터). 이름이 다른 실행이 섞여 있어도 된다.
    pub runs: Reading<Vec<RunObservation>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MasterState {
    NotMaster,
    NoConnectedNode,
    /// 역할이 마스터이고 연결된 다른 노드가 하나 이상 있다.
    Configured,
}

impl MasterState {
    pub(crate) fn of(role: NetworkRole, connected: &[String]) -> Self {
        if role != NetworkRole::Master {
            Self::NotMaster
        } else if connected.is_empty() {
            Self::NoConnectedNode
        } else {
            Self::Configured
        }
    }
}

/// 상태를 읽어 판정하는 단계의 지금 결과.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Judgement {
    Loading,
    Waiting,
    Met,
    /// 새 실행이 실패했거나 취소됐다. 다시 내면 새 실행으로 다시 판정한다.
    RunFailed,
    /// 확인할 수 없다. 값은 까닭이다.
    Unavailable(String),
}

impl<T> Reading<T> {
    pub(crate) fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Loading | Self::Unavailable(_) => None,
        }
    }

    fn judge(&self, judge: impl FnOnce(&T) -> Judgement) -> Judgement {
        match self {
            Self::Loading => Judgement::Loading,
            Self::Unavailable(reason) => Judgement::Unavailable(reason.clone()),
            Self::Ready(value) => judge(value),
        }
    }
}

fn met(condition: bool) -> Judgement {
    if condition {
        Judgement::Met
    } else {
        Judgement::Waiting
    }
}

impl NetworkObservation {
    /// 이 컴퓨터가 구성된 마스터인가. 마스터가 아니면 그래프를 기다리지 않는다.
    pub fn master_state(&self) -> Reading<MasterState> {
        if self.role != NetworkRole::Master {
            return Reading::Ready(MasterState::NotMaster);
        }
        match &self.connected {
            Reading::Loading => Reading::Loading,
            Reading::Unavailable(reason) => Reading::Unavailable(reason.clone()),
            Reading::Ready(connected) => Reading::Ready(MasterState::of(self.role, connected)),
        }
    }

    /// `known`에 없는 [`PRACTICE_RUN_NAME`] 실행 가운데 가장 나중 것.
    pub(crate) fn new_run(&self, known: Option<&[String]>) -> Option<&RunObservation> {
        let known = known?;
        self.runs
            .ready()?
            .iter()
            .rfind(|run| run.name == PRACTICE_RUN_NAME && !known.contains(&run.id))
    }

    /// 상태로 판정하지 않는 단계는 `None`이다.
    pub(crate) fn judge(
        &self,
        requirement: Requirement,
        known: Option<&[String]>,
    ) -> Option<Judgement> {
        Some(match requirement {
            Requirement::FindMaster => match self.master_state() {
                Reading::Loading => Judgement::Loading,
                Reading::Unavailable(reason) => Judgement::Unavailable(reason),
                // 마스터가 이 컴퓨터이므로 다른 마스터를 고르러 가지 않는다. 이전으로 돌아가 다른 갈래를 고른다.
                Reading::Ready(MasterState::NoConnectedNode) => Judgement::Waiting,
                Reading::Ready(MasterState::NotMaster | MasterState::Configured) => Judgement::Met,
            },
            Requirement::AttachProfile => self
                .profiles
                .judge(|profiles| met(profiles.iter().any(|profile| !profile.inactive))),
            Requirement::RegisteredMachine => self.machines.judge(|names| met(!names.is_empty())),
            Requirement::MasterRole => met(self.role == NetworkRole::Master),
            Requirement::ConfiguredNetwork => self
                .master_state()
                .judge(|state| met(*state == MasterState::Configured)),
            Requirement::RunnerOn => self.runner.judge(|runner| met(runner.on)),
            Requirement::NewRun => self.runs.judge(|_| met(self.new_run(known).is_some())),
            Requirement::RunSucceeded => self.runs.judge(|_| match self.new_run(known) {
                Some(run) => match run.state {
                    // 어디서 돌았는지 보이는 단계라, 그것을 알아야 끝난다.
                    RunState::Succeeded => run.placed_on.judge(|_| Judgement::Met),
                    RunState::Failed | RunState::Cancelled => Judgement::RunFailed,
                    RunState::Waiting | RunState::Running | RunState::Unknown => Judgement::Waiting,
                },
                None => Judgement::Waiting,
            }),
            Requirement::Read
            | Requirement::Prepare
            | Requirement::SplitSurface
            | Requirement::NewTab
            | Requirement::SwitchTab
            | Requirement::SplitPane
            | Requirement::OpenPalette
            | Requirement::ChooseBranch
            | Requirement::ConfirmMaster => return None,
        })
    }
}

//! task 의 입력 대기를 화면 데이터로 바꾼다. 화면에는 답 입력란이 없고 기다리는 내용과 답할 명령만 보인다.

use tasty_agent::task::input_wait::{WaitClosed, WaitSource};
use tasty_agent::{Task, TaskCommand, TaskState};

use crate::i18n::t;

/// 대기를 연 쪽. provider 대기(세션 자체의 입력 요청)는 여기 없고 [`super::NodePhase`] 가 가진다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitFrom {
    /// human_input task 자체.
    Node,
    /// agent task 의 세션이 선언했다. `surface_id` 는 그 세션이다.
    DeclaredAgent {
        provider: String,
        surface_id: Option<u32>,
    },
    /// run task 의 명령이 선언했다.
    DeclaredRun,
}

/// 열려 있는 대기.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputWaitData {
    pub from: WaitFrom,
    /// 기다리기 시작한 시각(epoch ms).
    pub since: u64,
    pub prompt: String,
    /// 선택지 `(key, label)`.
    pub choices: Vec<(String, Option<String>)>,
    pub deadline_ms: Option<u64>,
    /// 받은 그대로 보이는 답 명령 한 줄.
    pub answer_command: String,
}

impl InputWaitData {
    pub fn from_task(task: &Task) -> Option<Self> {
        if !matches!(task.state, TaskState::Running) {
            return None;
        }
        let attempt = task.attempt.as_ref()?;
        let wait = attempt.input_wait.as_ref()?;
        let from = match (&wait.source, &task.command) {
            (WaitSource::Node, _) => WaitFrom::Node,
            (WaitSource::Declared, TaskCommand::Agent { provider, .. }) => {
                WaitFrom::DeclaredAgent {
                    provider: provider.clone(),
                    surface_id: attempt.agent.as_ref().map(|link| link.surface_id),
                }
            }
            (WaitSource::Declared, _) => WaitFrom::DeclaredRun,
        };
        Some(Self {
            from,
            since: wait.opened_at,
            prompt: wait.prompt.clone(),
            choices: wait
                .choices
                .iter()
                .flatten()
                .map(|c| (c.key.clone(), c.label.clone()))
                .collect(),
            deadline_ms: wait.deadline_ms,
            answer_command: tasty_agent::task::input_wait::answer_command(task, wait),
        })
    }

    /// 기한이 지났는데 아직 아무 쓰기도 대기를 닫지 않았다. 답은 거절된다.
    pub fn deadline_passed(&self, now_ms: u64) -> bool {
        self.deadline_ms.is_some_and(|deadline| now_ms >= deadline)
    }
}

/// 답 없이 닫힌 대기의 이유. 실패·취소한 task 의 상세와 호버에 적는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitClosedWhy {
    InputTimeout,
    Cancelled,
    HostRestart,
}

impl WaitClosedWhy {
    /// 실패·취소로 끝난 task 의 마지막 대기가 답 없이 닫혔으면 그 이유.
    pub fn from_task(task: &Task) -> Option<Self> {
        if !matches!(task.state, TaskState::Failed { .. } | TaskState::Cancelled) {
            return None;
        }
        match task.attempt.as_ref()?.input_waits_closed.last()?.closed {
            WaitClosed::InputTimeout => Some(WaitClosedWhy::InputTimeout),
            WaitClosed::Cancelled => Some(WaitClosedWhy::Cancelled),
            WaitClosed::HostRestart => Some(WaitClosedWhy::HostRestart),
            WaitClosed::Answered | WaitClosed::AttemptEnded => None,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            WaitClosedWhy::InputTimeout => t("workflow.input.closed.input_timeout"),
            WaitClosedWhy::Cancelled => t("workflow.input.closed.cancelled"),
            WaitClosedWhy::HostRestart => t("workflow.input.closed.host_restart"),
        }
    }
}

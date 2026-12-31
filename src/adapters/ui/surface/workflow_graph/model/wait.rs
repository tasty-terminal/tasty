//! task 의 입력 대기를 화면 데이터로 바꾼다.

use tasty_agent::TaskState;
use tasty_agent::task::input_wait::{Handoff, WaitClosed, WaitSource};
use tasty_task_runtime::question_watch::{AnswerSession, Answerer, answering_session};
use tasty_task_runtime::run_card::{TaskRunCard, TogetherTask};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitOwner {
    User,
    Agent {
        role: String,
        session: AnswerSession,
    },
}

impl WaitOwner {
    pub fn role(&self) -> Option<&str> {
        match self {
            Self::User => None,
            Self::Agent { role, .. } => Some(role),
        }
    }
}

/// 열려 있는 대기.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputWaitData {
    pub wait_id: String,
    pub owner: WaitOwner,
    pub handoff: Option<Handoff>,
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
    pub fn from_card(
        card: &TaskRunCard,
        together: Option<&TogetherTask>,
        answerer: Option<&Answerer>,
    ) -> Option<Self> {
        let (wait, provider, surface_id, command) = match together {
            Some(one) => (
                one.input_wait.as_ref()?,
                &one.provider,
                one.surface_id,
                &one.answer_command,
            ),
            None => (
                card.input_wait.as_ref()?,
                &card.provider,
                card.surface_id,
                &card.answer_command,
            ),
        };
        let from = match (wait.source, provider) {
            (WaitSource::Node, _) => WaitFrom::Node,
            (WaitSource::Declared, Some(provider)) => WaitFrom::DeclaredAgent {
                provider: provider.clone(),
                surface_id,
            },
            (WaitSource::Declared, None) => WaitFrom::DeclaredRun,
        };
        Some(Self {
            wait_id: wait.wait_id.clone(),
            owner: answering_session(wait, answerer).map_or(WaitOwner::User, |(a, session)| {
                WaitOwner::Agent {
                    role: a.role.clone(),
                    session: session.clone(),
                }
            }),
            handoff: wait.handoff.clone(),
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
            answer_command: command.clone().unwrap_or_default(),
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
    AttemptEnded,
}

impl WaitClosedWhy {
    /// 실패·취소로 끝난 task 의 마지막 대기가 답 없이 닫혔으면 그 이유.
    pub fn from_card(card: &TaskRunCard) -> Option<Self> {
        if !matches!(card.state, TaskState::Failed { .. } | TaskState::Cancelled) {
            return None;
        }
        match card.wait_closed? {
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
            WaitClosedWhy::AttemptEnded => t("workflow.input.closed.attempt_ended"),
            WaitClosedWhy::HostRestart => t("workflow.input.closed.host_restart"),
        }
    }
}

//! 예산 게이트가 미룬 Ready task 의 표시 데이터.
//!
//! task 는 Ready 그대로다. 카드는 ready 모양을 유지하고 라벨만 바뀌며, 호버와 상세가 이유를 적는다.

use tasty_agent::budget::{HeldFor, TaskWaitWhy};
use tasty_task_runtime::run_card::TaskRunCard;

use crate::i18n::t;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetWaitData {
    /// 비어 있지 않다. 장부가 붙인 순서다.
    pub whys: Vec<TaskWaitWhy>,
    /// 몫이 잡혀 있는 상대 요청(`protected_for` 일 때).
    pub held_for: Option<HeldFor>,
}

impl BudgetWaitData {
    pub fn from_card(card: &TaskRunCard) -> Option<Self> {
        card.budget_wait.as_ref().map(|w| Self {
            whys: w.whys.clone(),
            held_for: w.held_for.clone(),
        })
    }

    /// 기다리는 이유마다 한 문장.
    pub fn why_texts(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.whys.iter().map(|why| match why {
            TaskWaitWhy::InsufficientCpu => t("workflow.budget.why.insufficient_cpu"),
            TaskWaitWhy::InsufficientMemory => t("workflow.budget.why.insufficient_memory"),
            TaskWaitWhy::InsufficientBoth => t("workflow.budget.why.insufficient_both"),
            TaskWaitWhy::ProtectedFor => t("workflow.budget.why.protected_for"),
            TaskWaitWhy::NoCandidate => t("workflow.budget.why.no_candidate"),
            TaskWaitWhy::MemoryPressure => t("workflow.budget.why.memory_pressure"),
            TaskWaitWhy::BlockedByDirect => t("workflow.budget.why.blocked_by_direct"),
        })
    }
}

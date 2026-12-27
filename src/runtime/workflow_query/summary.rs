//! 실행의 행과 자리를 화면의 상태로 옮긴다. workflow 목록, 그래프, child graph 가 함께 쓴다. 세는 일은 화면이 없는
//! holder 도 하므로 `run_rows` 에 있다.

use tasty_ui_widgets::WorkflowStatus;
use tasty_workflow_runtime::view::SlotView;

pub(crate) use crate::remote::graph_hop::run_rows::{Cards, RunRow, SlotCounts, card_of, run_name};
use crate::remote::graph_hop::run_rows::{SlotStage, slot_stage};

/// 노드가 보이는 상태.
pub(crate) fn slot_status(slot: &SlotView, cards: &Cards) -> WorkflowStatus {
    match slot_stage(slot, cards) {
        SlotStage::Waiting => WorkflowStatus::Waiting,
        SlotStage::Ready => WorkflowStatus::Ready,
        SlotStage::Running => WorkflowStatus::Running,
        SlotStage::Succeeded => WorkflowStatus::Succeeded,
        SlotStage::Failed => WorkflowStatus::Failed,
        SlotStage::Cancelled => WorkflowStatus::Cancelled,
        SlotStage::Skipped => WorkflowStatus::Skipped,
        SlotStage::Unknown => WorkflowStatus::Unknown,
    }
}

impl SlotCounts {
    /// 실행의 대표 상태. 판정 순서는 화면의 상태 표시와 직결되므로 고정이다.
    ///
    /// 저절로 진행할 수 있는 자리가 있으면 실패가 섞여 있어도 진행 상태다: 실행 중 → 준비 → 막히지 않은
    /// 대기. 더 진행할 수 없으면 취소로 끝난 job 이 있을 때 취소다. 그다음 대신하지 못한 실패가 있으면 부분
    /// 실패(끝까지 성공한 갈래가 있음) 또는 실패다. 취소도 실패도 없이 막힌 대기나 결과를 모르는 자리가
    /// 남으면 대기다(끝난 것으로 보이면 개입이 필요한 자리가 가려진다). 나머지는 모두 끝났으며, 성공과
    /// 선택되지 않은 경로뿐이면 성공이고 아니면 건너뜀이다.
    pub(crate) fn rollup(&self) -> WorkflowStatus {
        if self.running > 0 {
            WorkflowStatus::Running
        } else if self.ready > 0 {
            WorkflowStatus::Ready
        } else if self.waiting > self.blocked {
            WorkflowStatus::Waiting
        } else if self.cancelled_jobs > 0 {
            WorkflowStatus::Cancelled
        } else if self.failed > self.recovered {
            if self.succeeded_ends > 0 {
                WorkflowStatus::PartiallyFailed
            } else {
                WorkflowStatus::Failed
            }
        } else if self.blocked > 0 || self.unknown > 0 {
            WorkflowStatus::Waiting
        } else if self.cancelled == 0 && self.skipped <= self.not_selected {
            WorkflowStatus::Succeeded
        } else {
            WorkflowStatus::Skipped
        }
    }
}

#[cfg(test)]
#[path = "tests/summary_tests.rs"]
mod tests;

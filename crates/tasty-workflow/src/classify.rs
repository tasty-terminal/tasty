//! 자리가 모두 끝난 job 의 상태.

use std::collections::BTreeMap;

use crate::definition::OnFailure;
use crate::plan::Slot;
use crate::record::{JobState, SkipReason, SlotRecord, SlotState};

/// 대신하지 못한 실패가 남으면 failed, 취소되거나 건너뛴 자리가 있으면 cancelled 다. 경로가 선택되지
/// 않아 건너뛴 자리는 성공을 막지 않는다. 여기서 돌지 않는 자리는 세지 않는다.
pub(crate) fn job_state(slots: &[Slot], records: &BTreeMap<String, SlotRecord>) -> JobState {
    let mut state = JobState::Succeeded;
    for slot in slots.iter().filter(|s| !s.is_given()) {
        let Some(rec) = records.get(&slot.id) else {
            continue;
        };
        match rec.state {
            SlotState::Succeeded => {}
            SlotState::Skipped if rec.skip == Some(SkipReason::BranchNotSelected) => {}
            SlotState::Failed if recovered(slot, slots, records) => {}
            SlotState::Failed => return JobState::Failed,
            _ => state = JobState::Cancelled,
        }
    }
    state
}

/// 대신할 자리가 성공했는가. 그 자리도 실패했으면 그 자리의 대신할 자리를 따라간다.
pub(crate) fn recovered(
    slot: &Slot,
    slots: &[Slot],
    records: &BTreeMap<String, SlotRecord>,
) -> bool {
    let mut at = slot;
    // 고리가 없는 정의만 받으므로 자리 수보다 길게 이어지지 않는다.
    for _ in 0..slots.len() {
        let OnFailure::Fallback { task } = &at.on_failure else {
            return false;
        };
        let Some(next) = slots.iter().find(|s| s.id == *task) else {
            return false;
        };
        match records.get(&next.id).map(|r| r.state) {
            Some(SlotState::Succeeded) => return true,
            Some(SlotState::Failed) => at = next,
            _ => return false,
        }
    }
    false
}

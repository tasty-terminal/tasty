//! 자리를 누가 돌리는지 고르는 곳.

use crate::plan::Slot;
use crate::ports::TaskRuns;

/// 자리를 돌릴 수 있는 곳의 모음. 지금은 이 머신 하나다.
#[derive(Clone, Copy)]
pub struct Runners<'a> {
    here: &'a dyn TaskRuns,
}

impl<'a> Runners<'a> {
    pub fn this_machine(here: &'a dyn TaskRuns) -> Self {
        Self { here }
    }

    /// 이 자리들을 돌릴 곳. 엔진의 요청·조회·취소·재시도·회수는 모두 여기서 고른 곳으로 간다.
    pub fn for_slots(&self, _slots: &[&Slot]) -> &'a dyn TaskRuns {
        self.here
    }

    /// task 정의를 읽고 저장하는 곳.
    pub fn definitions(&self) -> &'a dyn TaskRuns {
        self.here
    }
}

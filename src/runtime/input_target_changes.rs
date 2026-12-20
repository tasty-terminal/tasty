//! surface ID는 그대로인데 입력을 받는 대상이 바뀐 기록. 종류가 바뀐 surface는 앞 대상의 조합을 이어받지 않는다.
//! 기록은 모든 창의 조합을 확인하는 발행 한 회차 동안만 남으므로 닫힌 surface의 것이 쌓이지 않는다.
use crate::model::SurfaceId;

#[derive(Default)]
pub(crate) struct InputTargetChanges {
    /// 지금까지 적은 수. 기록을 비워도 되돌리지 않는다.
    count: u64,
    recent: Vec<(SurfaceId, u64)>,
}

impl InputTargetChanges {
    pub(crate) fn note(&mut self, surface: SurfaceId) {
        self.count += 1;
        self.recent.push((surface, self.count));
    }

    /// 조합이 시작한 때를 나중에 [`Self::since`]로 비교할 값.
    pub(crate) fn mark(&self) -> u64 {
        self.count
    }

    /// `mark` 뒤에 `surface`의 입력 대상이 바뀌었는가.
    pub(crate) fn since(&self, surface: SurfaceId, mark: u64) -> bool {
        self.recent
            .iter()
            .any(|&(changed, at)| changed == surface && at > mark)
    }

    /// 모든 창의 조합을 확인한 뒤 부른다.
    pub(crate) fn clear(&mut self) {
        self.recent.clear();
    }
}

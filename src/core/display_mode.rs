//! Surface별 공통 표시 모드. 종류별 본문과 따로 있는 휘발 상태이고 저장하지 않는다. 재시작하면 모두 일반이다.
//! 축의 정의는 `docs/concepts/state-model/surface.md` "상태 축"에 있다.

use std::collections::HashMap;

/// surface 하나의 공통 표시 모드.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no entry sets a minimized mode until the debug entry lands"
    )
)]
pub(crate) enum SurfaceDisplayMode {
    /// 종류별 본문을 그리고 로컬 입력을 받는다.
    #[default]
    Normal,
    /// 로컬 본문 그리기와 로컬 본문 입력만 끊는다. 실행·원격 전송·레이아웃은 그대로다.
    Minimized,
}

/// 일반이 아닌 surface만 기록한다. 기록이 없으면 일반이다.
#[derive(Default)]
pub(crate) struct DisplayModes {
    modes: HashMap<u32, SurfaceDisplayMode>,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no entry sets or reads a mode until the debug entry lands"
    )
)]
impl DisplayModes {
    pub(crate) fn get(&self, surface_id: u32) -> SurfaceDisplayMode {
        self.modes.get(&surface_id).copied().unwrap_or_default()
    }

    /// 모드를 바꾸고 바뀌었는지 돌려준다. 일반으로 돌리면 기록을 지운다.
    pub(crate) fn set(&mut self, surface_id: u32, mode: SurfaceDisplayMode) -> bool {
        let previous = match mode {
            SurfaceDisplayMode::Normal => self.modes.remove(&surface_id),
            other => self.modes.insert(surface_id, other),
        };
        previous.unwrap_or_default() != mode
    }

    /// 닫힌 surface의 기록을 지운다.
    pub(crate) fn forget(&mut self, surface_id: u32) {
        self.modes.remove(&surface_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_without_a_record_is_normal_and_normal_drops_the_record() {
        let mut modes = DisplayModes::default();
        assert_eq!(modes.get(7), SurfaceDisplayMode::Normal);
        assert!(modes.set(7, SurfaceDisplayMode::Minimized));
        assert_eq!(modes.get(7), SurfaceDisplayMode::Minimized);
        assert_eq!(
            modes.get(8),
            SurfaceDisplayMode::Normal,
            "다른 surface는 그대로"
        );
        assert!(
            !modes.set(7, SurfaceDisplayMode::Minimized),
            "같은 값은 바뀐 것이 아니다"
        );
        assert!(modes.set(7, SurfaceDisplayMode::Normal));
        assert!(modes.modes.is_empty(), "일반은 기록하지 않는다");
        assert!(!modes.set(7, SurfaceDisplayMode::Normal));
    }

    #[test]
    fn forgetting_a_closed_surface_returns_it_to_normal() {
        let mut modes = DisplayModes::default();
        modes.set(3, SurfaceDisplayMode::Minimized);
        modes.forget(3);
        assert_eq!(modes.get(3), SurfaceDisplayMode::Normal);
    }
}

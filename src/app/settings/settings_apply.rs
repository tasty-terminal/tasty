//! 설정 변경 하나의 메모리 적용과 저장 접수.

use tasty_settings::Settings;

use crate::app::App;
use crate::intent::IntentOrigin;

impl App {
    /// 창과 parked 상태에 새 설정을 적용하고 저장을 file writer에 넣는다. 저장을 기다리지 않는다.
    /// 저장 결과는 메인 루프가 거두어 `done`과 사용자 출처의 토스트로 알린다([`Self::settle_settings_saves`]).
    pub(crate) fn apply_settings_after_structure(
        &mut self,
        new_settings: Settings,
        origin: &IntentOrigin,
        done: Option<crate::app::settings::settings_change::SettingsDone>,
    ) {
        self.apply_settings_in_memory(&new_settings, origin);
        self.services
            .submit_settings_save(new_settings, Some(origin.clone()), done);
        // 접수 거절이나 writer 없는 구성의 결과는 바로 나와 있다.
        self.settle_settings_saves();
    }
}

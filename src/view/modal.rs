use crate::view::ViewAction;
use crate::view::ui::View;

/// 모달 계열 윈도우가 공유하는 동작.
///
/// 모달 공통 특성:
/// - 엔진 전역에 최대 1개
/// - 활성 시 다른 윈도우의 입력을 차단
/// - 생성 직후엔 invisible, 첫 프레임 렌더 이후 show (깜빡임 방지)
///
/// Esc로 닫히는지는 공통 특성이 아니다. 기본 [`ModalView::on_escape`]는 `ViewAction::Close`지만
/// 이를 부르는 것은 종료 확인 창(`QuitView`)과 계정 창(`AccountsView`)이다. 설정 창(`SettingsView`)과 플러그인 창
/// (`PluginsView`)은 `on_escape`를 부르지 않으므로 Esc로 닫히지 않는다. 그 창들의 Esc는
/// 창 안의 팝업·확인·편집이 쓴다. 설정 창을 닫는 키는 `toggle_settings` 바인딩뿐이라, 사용자가
/// 그 바인딩에 Esc를 걸었을 때만 Esc로 닫힌다. 마법사 창은 Esc로 경고를 취소하거나,
/// 닫기가 잠기지 않았을 때 마법사를 취소한다.
pub(crate) trait ModalView: View {
    /// 첫 프레임이 렌더되었는지.
    fn shown(&self) -> bool;
    fn set_shown(&mut self, v: bool);

    /// 첫 렌더 후 윈도우를 가시화한다. 렌더 메서드 끝에서 호출한다.
    fn reveal_after_first_render(&mut self) {
        if !self.shown() {
            self.base().winit.set_visible(true);
            self.set_shown(true);
        }
    }

    /// Esc 키가 눌렸을 때의 기본 동작. 구현체가 override 가능.
    fn on_escape(&mut self) -> ViewAction {
        ViewAction::Close
    }
}

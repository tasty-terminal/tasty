//! 본창이 포인터 사건을 더 받지 못하게 되는 전환(전체화면 무대, 모달)에서 진행 중인 포인터 동작을 끝낸다.
//! 뗌이 오지 않으므로 그 자리에서 끝내지 않으면 막힘이 풀린 뒤 팝업이 버튼 없이 포인터를 따라다닌다.
use super::MainView;
use crate::runtime::engine_read::EngineRead;
use crate::view::ui::View as _;

impl MainView {
    /// 분할선은 마지막 유효 비율을 확정하고 나머지 포인터 제스처를 끝낸다. 막힌 동안 갱신되지 않는 hover도 비운다.
    pub(super) fn end_pointer_gestures(&mut self, engine: &EngineRead<'_>) {
        self.finish_divider_drag(engine);
        self.left_mouse_down = false;
        self.left_select_bypass = false;
        self.state.popups.cancel_pointer_interactions();
        self.hovered_link = None;
        self.state.pending_resize_cursor = None;
        self.cancel_outbound_drag();
    }

    /// 모달이 열리면 본창의 포인터 사건은 egui 앞에서 막힌다. 진행 중인 동작을 끝내고 egui에 포인터가 떠났다고
    /// 알린다. 그 프레임의 egui 출력이 기본 커서라 직전 모양이 남지 않고, 모달이 닫힌 뒤의 첫 이동이 새 hover다.
    /// 터미널 앱에 보고한 누름과 mesh leaf의 누름만 예외로, 다음 누름이나 뗌까지 이동을 계속 가져간다.
    pub(crate) fn end_pointer_on_modal_entry(&mut self, engine: &EngineRead<'_>) {
        self.end_pointer_gestures(engine);
        // 탭과 카드는 놓을 자리를 확정하지 않고 버린다.
        self.state.dialogs.tab_drag = None;
        self.state.dialogs.ws_drag = None;
        for button in self.state.pointer_grabs.forget_untold() {
            self.cancel_button(button);
        }
        self.base.gpu.end_egui_pointer(&mut self.state.popups);
        self.mark_dirty();
    }
}

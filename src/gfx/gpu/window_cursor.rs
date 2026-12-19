//! egui를 거치지 않고 바꾼 창 커서를 egui-winit의 기억과 맞춘다.
use super::GpuState;
use winit::window::Window;

impl GpuState {
    /// 창 커서를 직접 기본으로 되돌린다. egui-winit은 이 설정을 모르고, 자기가 마지막으로 설정한 커서와 같으면 다시
    /// 설정하지 않는다. 다음 egui 출력에서 그 기억을 맞춘다([`Self::after_cursor_reset`]).
    pub(crate) fn reset_window_cursor(&mut self, window: &Window) {
        window.set_cursor(winit::window::CursorIcon::Default);
        self.window_cursor_reset = true;
    }

    /// egui-winit에 차례대로 넘길 출력. 창 커서를 직접 되돌렸으면 `output` 앞에 기본 커서를 설정하는 출력을 둔다.
    /// 그래서 되돌린 뒤 어떤 포인터 사건이 먼저 오든 `output`의 커서가 창에 설정된다. 앞 출력에도 같은 IME 출력을 실어
    /// 허용 상태를 바꾸지 않는다.
    pub(super) fn after_cursor_reset(
        &mut self,
        output: egui::PlatformOutput,
    ) -> impl Iterator<Item = egui::PlatformOutput> + use<> {
        let reset = std::mem::take(&mut self.window_cursor_reset).then(|| egui::PlatformOutput {
            ime: output.ime,
            ..Default::default()
        });
        reset.into_iter().chain([output])
    }
}

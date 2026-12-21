//! 타이틀바 위 좌버튼 누름을 사건 좌표로 가린다. egui 의 소비 판정(`wants_pointer_input`)은 직전 패스의 포인터
//! 위치를 보므로, 포인터를 옮기자마자 누른 타이틀바 버튼은 egui 판정만으로는 터미널 클릭(선택·클릭 커서 이동)으로도
//! 처리된다. 규칙은 `docs/architecture/input-layer.md` 의 '타이틀바 좌클릭 press' 단락에 있다.

use super::super::MainView;
use crate::model::{PhysicalPx, PhysicalRect};
use crate::state::pointer::popup_pointer::PointerLayer;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton};

impl MainView {
    /// 이 버튼 사건의 대상 층(누름 버블의 창 층 표지 `PointerFacts::over_window`가 읽는다). 사건 층(`layer`)이 아래 내용이어도 직전 패스에 그린
    /// 타이틀바 위의 좌버튼 누름이면 egui 크롬이다.
    pub(in super::super) fn press_layer(
        &self,
        button: MouseButton,
        state: ElementState,
        layer: PointerLayer,
    ) -> PointerLayer {
        layer.or_chrome(self.left_press_on_titlebar(button, state))
    }

    /// 이 버튼 사건이 직전 패스에 그린 타이틀바 위의 좌버튼 누름인지. 지금 포인터 좌표(물리)로 본다.
    fn left_press_on_titlebar(&self, button: MouseButton, state: ElementState) -> bool {
        press_on_titlebar(
            button,
            state,
            self.cursor_position,
            self.state.titlebar_rect,
            || self.base.winit.inner_size(),
        )
    }
}

/// 배율이 바뀌면 저장된 타이틀바 영역(옛 배율의 물리 좌표)을 버린다. 다음 패스가 새 배율로 다시 적을 때까지는
/// egui 판정만 쓴다. 옛 영역이 남으면 배율이 내려간 뒤 작업 영역 첫 줄의 누름을 타이틀바로 잘못 본다.
pub(in super::super) fn titlebar_rect_after_rescale(
    rect: Option<PhysicalRect>,
    scale_changed: bool,
) -> Option<PhysicalRect> {
    if scale_changed { None } else { rect }
}

/// 직전 패스에 그린 타이틀바 패널 위의 좌버튼 누름인지. 좌표·영역은 물리 좌표이고 경계는 위·왼쪽 포함, 아래·오른쪽
/// 제외다(패널 아래 변은 작업 영역의 첫 줄). 창이 줄어든 뒤 첫 패스 전에는 저장된 영역이 창보다 넓을 수 있어 지금 창
/// 크기도 본다. 창 크기 조회는 X11 에서 서버 왕복이라 패널 안 누름일 때만 부른다.
fn press_on_titlebar(
    button: MouseButton,
    button_state: ElementState,
    pos: Option<PhysicalPosition<f64>>,
    titlebar: Option<PhysicalRect>,
    window_size: impl FnOnce() -> PhysicalSize<u32>,
) -> bool {
    if button != MouseButton::Left || button_state != ElementState::Pressed {
        return false;
    }
    let (Some(pos), Some(titlebar)) = (pos, titlebar) else {
        return false;
    };
    let (x, y) = (PhysicalPx(pos.x as f32), PhysicalPx(pos.y as f32));
    if !titlebar.contains(x, y) {
        return false;
    }
    let size = window_size();
    let window = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(size.width as f32),
        height: PhysicalPx(size.height as f32),
    };
    window.contains(x, y)
}

/// 직전 패스에 그린 타이틀바 위 좌버튼 누름을 사건 좌표로 가리는 판정을 확인한다.
#[cfg(test)]
mod titlebar_press_tests {
    use super::{press_on_titlebar, titlebar_rect_after_rescale};
    use crate::model::{PhysicalPx, PhysicalRect};
    use std::cell::Cell;
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::event::ElementState::{Pressed, Released};
    use winit::event::MouseButton;

    /// 창 1600x1000, 타이틀바는 위 36px.
    const BAR: PhysicalRect = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(1600.0),
        height: PhysicalPx(36.0),
    };
    const WINDOW: PhysicalSize<u32> = PhysicalSize::new(1600, 1000);

    fn left_press_at(x: f64, y: f64) -> bool {
        press_on_titlebar(
            MouseButton::Left,
            Pressed,
            Some(PhysicalPosition::new(x, y)),
            Some(BAR),
            || WINDOW,
        )
    }

    /// Given 타이틀바 패널, When 그 안(닫기 버튼 자리 포함)에서 좌버튼을 누르면, Then 위에 남는다.
    /// 위·왼쪽 변은 패널에 든다.
    #[test]
    fn a_left_press_on_the_titlebar_stays_above() {
        assert!(left_press_at(1580.0, 18.0));
        assert!(left_press_at(0.0, 0.0));
        assert!(left_press_at(1599.0, 35.0));
    }

    /// 패널 아래 변은 작업 영역의 첫 줄이고 오른쪽 변은 창 밖이다. 패널 아래는 터미널이다.
    #[test]
    fn the_bottom_and_right_edges_and_below_are_not_the_titlebar() {
        assert!(!left_press_at(100.0, 36.0));
        assert!(!left_press_at(1600.0, 10.0));
        assert!(!left_press_at(100.0, 500.0));
    }

    /// Given 창이 줄어든 뒤 첫 패스 전이라 저장된 패널이 창보다 넓을 때, When 창 밖 좌표면, Then 가리지 않는다.
    #[test]
    fn a_press_outside_the_current_window_is_not_the_titlebar() {
        let narrowed = PhysicalSize::new(800, 1000);
        assert!(!press_on_titlebar(
            MouseButton::Left,
            Pressed,
            Some(PhysicalPosition::new(1200.0, 18.0)),
            Some(BAR),
            || narrowed,
        ));
        assert!(!left_press_at(-1.0, 18.0));
    }

    /// 좌버튼 누름만 본다. 뗌·다른 버튼, 위치나 패널을 모르는 경우는 가리지 않는다.
    #[test]
    fn only_a_known_left_press_on_a_drawn_titlebar_counts() {
        let pos = Some(PhysicalPosition::new(100.0, 18.0));
        for (button, state) in [
            (MouseButton::Left, Released),
            (MouseButton::Right, Pressed),
            (MouseButton::Middle, Pressed),
        ] {
            assert!(!press_on_titlebar(button, state, pos, Some(BAR), || WINDOW));
        }
        assert!(!press_on_titlebar(
            MouseButton::Left,
            Pressed,
            None,
            Some(BAR),
            || WINDOW
        ));
        assert!(!press_on_titlebar(
            MouseButton::Left,
            Pressed,
            pos,
            None,
            || WINDOW
        ));
    }

    /// 창 크기는 패널 안 좌버튼 누름일 때만 조회한다(X11 에서는 서버 왕복이다).
    #[test]
    fn the_window_size_is_read_only_for_a_candidate() {
        let reads = Cell::new(0);
        let size = || {
            reads.set(reads.get() + 1);
            WINDOW
        };
        let below = Some(PhysicalPosition::new(100.0, 500.0));
        assert!(!press_on_titlebar(
            MouseButton::Left,
            Pressed,
            below,
            Some(BAR),
            size
        ));
        assert_eq!(reads.get(), 0);
        let on_bar = Some(PhysicalPosition::new(100.0, 18.0));
        let size = || {
            reads.set(reads.get() + 1);
            WINDOW
        };
        assert!(press_on_titlebar(
            MouseButton::Left,
            Pressed,
            on_bar,
            Some(BAR),
            size
        ));
        assert_eq!(reads.get(), 1);
    }

    /// egui 가 소비하지 않은 누름이라도 타이틀바 누름이면 위에 남는다. 이 항이 빠지면 닫기 버튼 누름이 터미널
    /// 클릭으로 내려가 셸에 방향키가 간다.
    #[test]
    fn a_titlebar_press_alone_keeps_the_press_above() {
        use crate::state::pointer::popup_pointer::PointerLayer;
        assert!(!PointerLayer::Content.or_chrome(true).is_content());
        assert!(PointerLayer::Content.or_chrome(false).is_content());
        // 위 층은 타이틀바 판정과 관계없이 그대로다.
        assert!(matches!(
            PointerLayer::Banner.or_chrome(true),
            PointerLayer::Banner
        ));
        assert!(matches!(
            PointerLayer::Modal.or_chrome(false),
            PointerLayer::Modal
        ));
    }

    /// Given 배율 2 에서 그린 타이틀바(물리 72px), When 배율이 1 로 내려간 뒤 첫 패스 전에 작업 영역 첫 줄(y=40)을
    /// 누르면, Then 타이틀바로 보지 않는다. 배율이 그대로면 저장된 영역을 쓴다.
    #[test]
    fn a_rescale_drops_the_titlebar_drawn_at_the_old_scale() {
        let drawn_at_2x = PhysicalRect {
            height: PhysicalPx(72.0),
            ..BAR
        };
        let row = Some(PhysicalPosition::new(100.0, 40.0));
        let kept = titlebar_rect_after_rescale(Some(drawn_at_2x), false);
        assert!(press_on_titlebar(
            MouseButton::Left,
            Pressed,
            row,
            kept,
            || WINDOW
        ));
        let dropped = titlebar_rect_after_rescale(Some(drawn_at_2x), true);
        assert!(!press_on_titlebar(
            MouseButton::Left,
            Pressed,
            row,
            dropped,
            || WINDOW
        ));
    }
}

//! OS 창 테두리 리사이즈가 가져간 버튼 사건의 기록. 장식 없는 창(메인·Linux 설정창)이 함께 쓴다. 메인 창은 창의 포인터
//! 잡기 표(`state::pointer_grabs::PointerGrabs`)에, 설정창은 버튼 목록에 적는다.

#[cfg(not(target_os = "macos"))]
use winit::event::ElementState;
#[cfg(not(target_os = "macos"))]
use winit::event::MouseButton;

/// 테두리 리사이즈가 가져간 버튼을 적는 곳.
#[cfg(not(target_os = "macos"))]
pub(crate) trait ResizeButtons {
    /// 그 버튼의 새 누름이다. 그 버튼의 지난 리사이즈 기록을 지운다.
    fn forget_button(&mut self, button: MouseButton);
    /// 그 버튼의 누름으로 리사이즈를 시작했다.
    fn record_resize(&mut self, button: MouseButton);
    /// 그 버튼의 뗌이다. 리사이즈 기록이면 꺼내고 참이다.
    fn take_resize(&mut self, button: MouseButton) -> bool;
}

/// 리사이즈만 적는 버튼 목록(Linux 설정창).
#[cfg(not(target_os = "macos"))]
impl ResizeButtons for Vec<MouseButton> {
    fn forget_button(&mut self, button: MouseButton) {
        take_button(self, button);
    }

    fn record_resize(&mut self, button: MouseButton) {
        self.push(button);
    }

    fn take_resize(&mut self, button: MouseButton) -> bool {
        take_button(self, button)
    }
}

/// OS 테두리 리사이즈가 가져간 버튼 사건이면 참이다. 누름은 `begin`(테두리 리사이즈를 시작했는지)으로 정하고 그
/// 버튼을 적는다. 뗌은 적힌 버튼이면 꺼내고 참이다. OS 가 리사이즈 중 뗌을 삼켜 오지 않았으면 같은 버튼의 다음
/// 누름이 그 기록을 지워, 그 누름의 뗌을 잘못 삼키지 않는다. 메뉴를 닫는 클릭으로 삼킨 사건(`swallowed`)은
/// 리사이즈를 시작하지 않고 거짓이지만, 같은 버튼의 기록은 똑같이 지운다.
#[cfg(not(target_os = "macos"))]
pub(crate) fn os_resize_owns(
    owned: &mut impl ResizeButtons,
    button_state: ElementState,
    button: MouseButton,
    swallowed: bool,
    begin: impl FnOnce() -> bool,
) -> bool {
    match button_state {
        ElementState::Pressed => {
            owned.forget_button(button);
            let began = !swallowed && begin();
            if began {
                owned.record_resize(button);
            }
            began
        }
        ElementState::Released => owned.take_resize(button) && !swallowed,
    }
}

/// 목록에 있는 버튼이면 빼고 참이다.
#[cfg(not(target_os = "macos"))]
fn take_button(list: &mut Vec<MouseButton>, button: MouseButton) -> bool {
    let Some(i) = list.iter().position(|b| *b == button) else {
        return false;
    };
    list.swap_remove(i);
    true
}

/// OS 테두리 리사이즈가 가져간 누름의 뗌을 함께 가져가는지 확인한다.
#[cfg(all(test, not(target_os = "macos")))]
mod os_resize_button_tests {
    use super::os_resize_owns;
    use winit::event::{ElementState, MouseButton};

    /// Given 테두리에서 왼쪽을 눌러 리사이즈를 시작했을 때, When 왼쪽을 떼면, Then 그 뗌도 리사이즈 것이라
    /// 아래(egui·팝업·surface)로 가지 않는다. When 테두리가 아닌 곳의 누름·뗌이면, Then 아래로 간다.
    #[test]
    fn the_release_of_a_border_press_stays_with_the_resize() {
        let mut owned = Vec::<MouseButton>::new();
        let left = MouseButton::Left;
        assert!(os_resize_owns(
            &mut owned,
            ElementState::Pressed,
            left,
            false,
            || true
        ));
        assert!(os_resize_owns(
            &mut owned,
            ElementState::Released,
            left,
            false,
            || { unreachable!("뗌은 리사이즈를 시작하지 않는다") }
        ));
        assert!(!os_resize_owns(
            &mut owned,
            ElementState::Pressed,
            left,
            false,
            || false
        ));
        assert!(!os_resize_owns(
            &mut owned,
            ElementState::Released,
            left,
            false,
            || false
        ));
    }

    /// Given OS 가 리사이즈 중 뗌을 삼켜 기록이 남았을 때, When 같은 버튼의 누름·뗌을 메뉴 닫기 클릭으로 삼킨 뒤 앱이
    /// 누름을 보지 못한 그 버튼의 뗌이 오면, Then 그 뗌은 옛 리사이즈 것이 아니다. 삼킨 사건 자체도 리사이즈 것이
    /// 아니다(창 경로와 debug 주입 경로가 같은 함수를 쓴다).
    #[test]
    fn a_menu_dismiss_click_clears_a_lost_resize_release() {
        let mut owned = Vec::<MouseButton>::new();
        let left = MouseButton::Left;
        assert!(os_resize_owns(
            &mut owned,
            ElementState::Pressed,
            left,
            false,
            || true
        ));
        assert!(!os_resize_owns(
            &mut owned,
            ElementState::Pressed,
            left,
            true,
            || unreachable!("삼킨 누름은 리사이즈를 시작하지 않는다")
        ));
        assert!(!os_resize_owns(
            &mut owned,
            ElementState::Released,
            left,
            true,
            || false
        ));
        assert!(!os_resize_owns(
            &mut owned,
            ElementState::Released,
            left,
            false,
            || false
        ));
    }

    /// Given OS 가 리사이즈 중 뗌을 삼켜 기록이 남았을 때, When 같은 버튼을 테두리 밖에서 다시 누르면, Then 기록이
    /// 지워져 그 누름의 뗌은 아래로 간다.
    #[test]
    fn a_lost_release_does_not_swallow_the_next_one() {
        let mut owned = Vec::<MouseButton>::new();
        let left = MouseButton::Left;
        assert!(os_resize_owns(
            &mut owned,
            ElementState::Pressed,
            left,
            false,
            || true
        ));
        assert!(!os_resize_owns(
            &mut owned,
            ElementState::Pressed,
            left,
            false,
            || false
        ));
        assert!(!os_resize_owns(
            &mut owned,
            ElementState::Released,
            left,
            false,
            || false
        ));
    }
}

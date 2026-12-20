//! egui가 한 프레임의 패스를 다시 돌릴 때 첫 패스에서 누른 푸터 버튼이 남는지 확인한다.

use super::setup_test_window::Window;
use super::*;

/// 첫 패스에 푸터의 `button`을 누르고 두 번째 패스까지 그린 결과와, 저장한 스크롤백 줄 수.
fn click_in_the_first_pass(button: &str) -> (Option<bool>, usize) {
    let mut window = Window::open();
    window.settings.general.scrollback_lines = 14;
    window.pass(Vec::new());
    let draft = window.state.draft.as_mut().expect("draft");
    draft.general.scrollback_lines = 21;
    let at = window.text_at(t(button));
    let release = window.press(at);
    window.two_passes = true;
    let (out, closed) = window.draw(vec![release]);
    assert_eq!(out.platform_output.num_completed_passes, 2);
    (closed, window.settings.general.scrollback_lines)
}

#[test]
fn a_cancel_in_a_redrawn_frame_closes_without_saving() {
    assert_eq!(click_in_the_first_pass("button.cancel"), (Some(false), 14));
}

#[test]
fn a_save_in_a_redrawn_frame_closes_with_the_draft() {
    assert_eq!(click_in_the_first_pass("button.save"), (Some(true), 21));
}

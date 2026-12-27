//! 화면 좌표의 변환과, 재생한 우클릭 뒤에 온 실제 사건의 판정.

use super::*;
use winit::event::DeviceId;

fn right(state: ElementState) -> WindowEvent {
    WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Right,
    }
}

fn left_window() -> WindowEvent {
    WindowEvent::CursorLeft {
        device_id: DeviceId::dummy(),
    }
}

#[test]
fn a_screen_point_maps_into_the_window_or_is_dropped() {
    let map = |x, y| {
        in_window(
            (x, y),
            PhysicalPosition::new(100, -20),
            PhysicalSize::new(300, 200),
        )
    };
    assert_eq!(map(100.0, -20.0), Some(PhysicalPosition::new(0.0, 0.0)));
    assert_eq!(map(399.0, 179.0), Some(PhysicalPosition::new(299.0, 199.0)));
    for (x, y) in [(99.0, 0.0), (400.0, 0.0), (150.0, -21.0), (150.0, 180.0)] {
        assert_eq!(map(x, y), None, "{x},{y}");
    }
}

#[test]
fn a_late_release_after_a_full_replay_is_dropped_once() {
    let mut reopen = MenuReopen::default();
    reopen.released();
    assert_eq!(reopen.step(&left_window()), ReplayStep::Pass);
    let release = right(ElementState::Released);
    assert_eq!(reopen.step(&release), ReplayStep::Drop);
    assert_eq!(reopen.step(&release), ReplayStep::Pass);
}

#[test]
fn a_new_press_ends_the_wait_for_a_late_release() {
    let mut reopen = MenuReopen::default();
    reopen.released();
    assert_eq!(reopen.step(&right(ElementState::Pressed)), ReplayStep::Pass);
    assert_eq!(
        reopen.step(&right(ElementState::Released)),
        ReplayStep::Pass
    );
}

#[test]
fn a_held_button_is_finished_by_the_real_release() {
    let mut reopen = MenuReopen::default();
    reopen.await_release();
    let release = right(ElementState::Released);
    assert_eq!(reopen.step(&release), ReplayStep::Pass);
    assert_eq!(reopen.step(&release), ReplayStep::Pass);
}

#[test]
fn a_held_button_that_leaves_the_window_is_released_first() {
    for event in [left_window(), right(ElementState::Pressed)] {
        let mut reopen = MenuReopen::default();
        reopen.await_release();
        assert_eq!(reopen.step(&event), ReplayStep::ReleaseFirst);
        assert_eq!(reopen.step(&event), ReplayStep::Pass);
    }
}

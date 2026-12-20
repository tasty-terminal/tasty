//! 창 등록 후 포커스는 요청 주체에 따라 결정한다.

use winit::window::WindowId;

use super::focus_after_register;
use crate::app::event::WindowRequestOrigin;

const USER_WINDOW: u64 = 1;
const NEW_WINDOW: u64 = 2;

#[test]
fn an_agent_window_leaves_the_focused_window_alone() {
    let focused = Some(WindowId::from(USER_WINDOW));
    let after = focus_after_register(
        focused,
        WindowId::from(NEW_WINDOW),
        WindowRequestOrigin::Agent,
    );
    assert_eq!(after, focused);
}

#[test]
fn a_user_window_takes_the_focus() {
    let after = focus_after_register(
        Some(WindowId::from(USER_WINDOW)),
        WindowId::from(NEW_WINDOW),
        WindowRequestOrigin::User,
    );
    assert_eq!(after, Some(WindowId::from(NEW_WINDOW)));
}

#[test]
fn an_agent_window_takes_the_focus_when_no_window_had_it() {
    let after = focus_after_register(None, WindowId::from(NEW_WINDOW), WindowRequestOrigin::Agent);
    assert_eq!(after, Some(WindowId::from(NEW_WINDOW)));
}

/// 에이전트가 연 창은 OS 포커스를 받기 전까지 대상으로만 쓰이고 포커스로 보고되지 않는다.
/// 이벤트 루프를 X11로 만들어 Linux에서만 컴파일한다.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_window_is_not_reported_focused_before_the_os_focuses_it() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_agent_window_is_not_reported_focused_before_the_os_focuses_it",
    ) {
        return;
    }
    let event_loop = crate::x11_test_loop::x11_event_loop();
    let mut views = crate::view::ViewRegistry::new(event_loop.create_proxy());
    let (first, second) = (WindowId::from(USER_WINDOW), WindowId::from(NEW_WINDOW));
    views.focus_registered(first, WindowRequestOrigin::Agent);
    assert_eq!(views.focused_view_id, Some(first));
    assert!(!views.reports_focus(first));
    // 뒤이어 연 에이전트 창도 포커스를 가져가지 않고, 앞 창의 표시도 바꾸지 않는다.
    views.focus_registered(second, WindowRequestOrigin::Agent);
    assert_eq!(views.focused_view_id, Some(first));
    assert!(!views.reports_focus(first));
    views.note_os_focus(first);
    assert!(views.reports_focus(first));
    assert!(!views.reports_focus(second));
    // 앞 창이 닫혀 대상이 된 창도 OS 포커스를 받은 적이 없으면 포커스로 보고하지 않는다.
    views.forget_closed_window(first);
    views.focused_view_id = Some(second);
    assert!(!views.reports_focus(second));
    // 닫힌 창의 ID를 다시 쓴 사용자 창은 바로 포커스로 보고한다.
    views.focused_view_id = None;
    views.focus_registered(second, WindowRequestOrigin::Agent);
    assert!(!views.reports_focus(second));
    views.focus_registered(second, WindowRequestOrigin::User);
    assert!(views.reports_focus(second));
}

#[test]
fn an_agent_window_is_created_hidden_and_inactive() {
    let attrs = super::origin_window_attributes(
        winit::window::WindowAttributes::default(),
        WindowRequestOrigin::Agent,
    );
    assert!(!attrs.visible);
    assert!(!attrs.active);
}

#[test]
fn a_user_window_is_created_visible_and_active() {
    let attrs = super::origin_window_attributes(
        winit::window::WindowAttributes::default(),
        WindowRequestOrigin::User,
    );
    assert!(attrs.visible);
    assert!(attrs.active);
}

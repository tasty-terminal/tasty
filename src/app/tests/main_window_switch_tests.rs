//! 창 목록·번호 지정·포커스 대상 판정을 실제 MainView 창으로 잰다. 창은 보이지 않게 열어 OS 포커스가 움직이는지는
//! 보지 않는다. 시험마다 새 프로세스에서 혼자 도는 이유는 `window_access_role_tests`와 같다.

use winit::window::WindowId;

use crate::app::App;
use crate::app::engine_registry::WindowAttachment;
use crate::app::window_access::role_tests::with_windows;
use crate::state::main_window_switch::{Roster, Switch, WindowNumber};
use crate::view::main::MainView;
use crate::view::main::role::WindowRole;

const MAIN: WindowRole = WindowRole::Main;
const DISPLAY: WindowRole = WindowRole::Display;

fn n(number: u8) -> Option<WindowNumber> {
    WindowNumber::new(number)
}

fn main(app: &App, id: WindowId) -> &MainView {
    app.view.views[&id].as_main().expect("a MainView")
}

fn number(app: &App, id: WindowId) -> Option<WindowNumber> {
    main(app, id).state.window_switch.number
}

fn roster(app: &App, id: WindowId) -> Option<&Roster> {
    main(app, id).state.window_switch.roster.as_ref()
}

fn at(app: &App, id: WindowId) -> WindowAttachment {
    app.engines.attached_window(id).expect("an attached window")
}

fn set(app: &mut App, id: WindowId, number: Option<WindowNumber>) {
    app.set_window_switch_number(at(app, id), number);
}

/// 메인 창 셋(7·미지정·2) 사이에 플러그인 창과 디스플레이 윈도우를 섞어도 셋만 생성 순서로 돈다.
#[test]
fn main_window_switch_visits_only_ordinary_main_windows() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "main_window_switch_visits_only_ordinary_main_windows",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, DISPLAY, MAIN, MAIN], 1, |app, ids, _| {
        let [a, plugin, display, b, c, _other] = *ids else {
            unreachable!()
        };
        app.plugin_windows.own_for_test(plugin, Some(a));
        set(app, a, n(7));
        set(app, c, n(2));
        // 플러그인 창과 디스플레이 윈도우에는 지정할 수 없다.
        set(app, plugin, n(1));
        set(app, display, n(1));
        assert_eq!((number(app, plugin), number(app, display)), (None, None));
        assert_eq!(number(app, b), None);

        for focused in [a, b, c] {
            // 포커스가 옮겨져도 순서는 같다.
            app.view.focused_view_id = Some(focused);
            app.refresh_main_window_switch();
            for (from, next) in [(a, b), (b, c), (c, a)] {
                let next_at = Switch::Focus(at(app, next));
                assert_eq!(roster(app, from).unwrap().step(true), next_at);
                let from_at = Switch::Focus(at(app, from));
                assert_eq!(roster(app, next).unwrap().step(false), from_at);
            }
        }
        let from_b = roster(app, b).unwrap();
        assert_eq!(from_b.goto(n(7).unwrap()), Switch::Focus(at(app, a)));
        assert_eq!(from_b.goto(n(2).unwrap()), Switch::Focus(at(app, c)));
        assert_eq!(from_b.goto(n(1).unwrap()), Switch::Pass);
        for outside in [plugin, display] {
            assert!(roster(app, outside).is_none());
            assert!(!main(app, outside).state.window_keys().window_switch);
            assert!(!app.can_focus_main_window(at(app, outside)));
        }
        assert!(main(app, a).state.modifier_hint.keys.window_switch);
    });
}

#[test]
fn main_window_switch_numbers_are_unique_and_survive_other_windows() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "main_window_switch_numbers_are_unique_and_survive_other_windows",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, MAIN], 0, |app, ids, _| {
        let [a, b, c] = *ids else { unreachable!() };
        set(app, a, n(7));
        set(app, c, n(2));
        // 쓰는 번호는 거절하고 두 창의 값을 그대로 둔다.
        set(app, b, n(7));
        assert_eq!([a, b, c].map(|id| number(app, id)), [n(7), None, n(2)],);
        assert_eq!(main(app, b).state.toasts.len(), 1);
        assert!(main(app, b).state.toasts.messages()[0].contains('7'));
        assert_eq!(main(app, a).state.toasts.len(), 0);

        // 다른 창이 닫혀도 번호를 당기지 않고, 닫힌 창의 번호는 다시 쓸 수 있다.
        let closed = at(app, a);
        app.close_main_window(a, tasty_plugin_protocol::LifecycleReason::Ipc);
        app.refresh_main_window_switch();
        assert_eq!((number(app, b), number(app, c)), (None, n(2)));
        assert!(!app.can_focus_main_window(closed));
        let focused = app.view.focused_view_id;
        app.focus_main_window(closed);
        assert_eq!(app.view.focused_view_id, focused);
        set(app, b, n(7));
        assert_eq!(number(app, b), n(7));

        // 해제한 번호도 다시 쓸 수 있다.
        set(app, b, None);
        set(app, c, n(7));
        assert_eq!((number(app, b), number(app, c)), (None, n(7)));
    });
}

/// 포커스 요청은 내부 포커스를 직접 옮기지 않는다. OS가 `Focused`를 보내야 옮긴다. 모달이 있으면 요청하지 않는다.
#[test]
fn main_window_switch_leaves_the_internal_focus_to_the_os() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "main_window_switch_leaves_the_internal_focus_to_the_os",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN], 1, |app, ids, _| {
        let [a, b, other] = *ids else { unreachable!() };
        app.view.focused_view_id = Some(a);
        let target = at(app, b);
        assert!(app.can_focus_main_window(target));
        app.focus_main_window(target);
        assert_eq!(app.view.focused_view_id, Some(a));
        let modal = app.view.views.remove(&other).expect("the stand-in window");
        app.open_modal(modal, other, crate::view::ModalKind::Settings);
        assert!(!app.can_focus_main_window(target));
    });
}

/// 보관한 창은 번호와 생성 순서를 지키고, 보관된 동안 다른 창이 그 번호를 가져가지 못한다.
#[test]
fn main_window_switch_number_survives_park_and_restore() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "main_window_switch_number_survives_park_and_restore",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN], 0, |app, ids, active| {
        let [a, b] = *ids else { unreachable!() };
        set(app, a, n(7));
        let view = app.view.views.remove(&a).expect("an open window");
        let view = crate::view::unbox_main(view).expect("a MainView");
        app.park_main_window(a, view);
        app.refresh_main_window_switch();
        assert_eq!(roster(app, b).unwrap().step(true), Switch::Pass);
        assert_eq!(roster(app, b).unwrap().goto(n(7).unwrap()), Switch::Pass);
        set(app, b, n(7));
        assert_eq!(number(app, b), None);

        let a = crate::app::attach::auto_attach::test_rig::restore_hidden_window(app, active);
        assert_eq!(number(app, a), n(7));
        assert!(roster(app, a).is_none(), "the parked list is stale");
        app.refresh_main_window_switch();
        // 다시 연 창이 여전히 첫 번째다.
        let windows: Vec<_> = app.ordinary_main_windows();
        assert_eq!(windows, [(at(app, a), n(7)), (at(app, b), None)]);
    });
}

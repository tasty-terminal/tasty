//! 메뉴가 열린 채 다른 곳을 우클릭하면 그 한 번으로 새 자리의 메뉴가 열린다. GTK 메뉴가 누름을 가져간 경로와
//! 누름이 winit에 온 경로를 App의 창 입구로 확인한다.

use super::*;
use crate::platform::native_menu::{MenuHandle, OutsideSecondaryPress};
use crate::view::main::menus::plugin_menu::Entry;
use std::cell::Cell;
use winit::application::ApplicationHandler as _;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;

const CLOSE: u32 = 6;

fn right(state: ElementState) -> WindowEvent {
    WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Right,
    }
}

/// 열려 있는 메뉴를 둔다. 닫힌 결과를 받으면 돌려준 칸이 참이 된다.
fn open_menu(app: &mut App, window: WindowId, handle: MenuHandle) -> Rc<Cell<bool>> {
    let closed = Rc::new(Cell::new(false));
    let seen = Rc::clone(&closed);
    main_view(app, window).pending_menu = Some((
        handle,
        Box::new(move |_, _, choice| {
            assert_eq!(choice, None);
            seen.set(true);
        }),
    ));
    closed
}

/// 다음에 열리는 메뉴에서 workspace 닫기를 고른다. 열렸으면 돌려준 칸이 참이 된다.
fn close_from_next_menu(app: &mut App, window: WindowId) -> Rc<Cell<bool>> {
    let opened = Rc::new(Cell::new(false));
    let seen = Rc::clone(&opened);
    main_view(app, window).menu_stub = Some(Box::new(move |items| {
        assert!(items.iter().any(|item| item.id == CLOSE), "workspace menu");
        seen.set(true);
        MenuOutcome::Ready(Some(CLOSE))
    }));
    opened
}

/// `widget`의 가운데를 창 안의 물리 좌표로 돌려준다.
fn physical_center(app: &mut App, window: WindowId, widget: egui::Id) -> PhysicalPosition<f64> {
    let at = hover(app, window, widget);
    let scale = main_view(app, window).base.gpu.egui_pixels_per_point();
    PhysicalPosition::new(f64::from(at.x * scale), f64::from(at.y * scale))
}

fn move_to(
    app: &mut App,
    active: &ActiveEventLoop,
    window: WindowId,
    position: PhysicalPosition<f64>,
) {
    let device_id = DeviceId::dummy();
    let moved = WindowEvent::CursorMoved {
        device_id,
        position,
    };
    app.window_event(active, window, moved);
}

#[test]
fn a_right_press_a_menu_grabbed_opens_the_menu_under_it() {
    alone!("a_right_press_a_menu_grabbed_opens_the_menu_under_it");
    with_event_loop(|app, active, window| {
        for held in [false, true] {
            let ids = workspace_ids(app);
            let at = physical_center(app, window, workspace_card(ids[1]));
            let origin = main_view(app, window)
                .base
                .winit
                .inner_position()
                .expect("X11 window position");
            let press = OutsideSecondaryPress {
                x: at.x + f64::from(origin.x),
                y: at.y + f64::from(origin.y),
                held,
            };
            let closed = open_menu(app, window, MenuHandle::debug_closed_by(press));
            let opened = close_from_next_menu(app, window);

            app.poll_pending_native_menus();
            assert!(closed.get());
            app.replay_menu_reopens(active);
            if held {
                present(app, window);
                assert!(!opened.get(), "the button is still down");
                app.window_event(active, window, right(ElementState::Released));
            }
            draw_until(app, window, |_| opened.get());
            settle(app, window);
            let left: Vec<u32> = ids.iter().copied().filter(|id| *id != ids[1]).collect();
            assert_eq!(workspace_ids(app), left, "held={held}");
        }
    });
}

#[test]
fn a_right_click_outside_an_open_menu_closes_it_and_opens_the_next() {
    alone!("a_right_click_outside_an_open_menu_closes_it_and_opens_the_next");
    with_event_loop(|app, active, window| {
        let ids = workspace_ids(app);
        let at = physical_center(app, window, workspace_card(ids[1]));
        let closed = open_menu(app, window, MenuHandle::debug_simulated(u32::MAX, Some(1)));
        let opened = close_from_next_menu(app, window);

        move_to(app, active, window, at);
        app.window_event(active, window, right(ElementState::Pressed));
        app.window_event(active, window, right(ElementState::Released));
        draw_until(app, window, |_| opened.get());
        assert!(closed.get(), "the open menu ends before the next one opens");
        settle(app, window);
        assert_eq!(workspace_ids(app), [ids[0], ids[2]]);
    });
}

/// 메뉴가 열린 채 요청한 플러그인 화면 메뉴는 그 메뉴의 닫힘을 회수한 뒤 열린다. 같은 클릭이 만든 일반 surface
/// 메뉴는 남지 않는다.
#[test]
fn a_plugin_menu_asked_for_under_an_open_menu_opens_after_it_closes() {
    alone!("a_plugin_menu_asked_for_under_an_open_menu_opens_after_it_closes");
    with_window(|app, window| {
        const OWNER: &str = "com.example.probe";
        enlarge(app, window);
        let engines = app.engines_mut();
        let (_, main, engine) = engines.window_pairs().next().expect("window");
        let surface = engine
            .core
            .workspace_at(0)
            .expect("workspace")
            .all_surface_ids()[0];
        // 셸 없이 플러그인이 가진 화면을 흉내 낸다.
        let mut kind = crate::runtime::surfaces::surface_registry::test_definition("terminal");
        kind.source = crate::runtime::surfaces::surface_registry::KindSource::Plugin(OWNER.into());
        engine.runtime.surface_registry.register(kind);
        main.state.dialogs.surface_menus = vec![Entry::for_test(OWNER, "terminal")];

        let closed = open_menu(app, window, MenuHandle::debug_simulated(u32::MAX, Some(1)));
        let asked = {
            let engines = app.engines_mut();
            let (_, main, engine) = engines.window_pairs().next().expect("window");
            main.open_plugin_menu(&engine.read(), surface, egui::pos2(400.0, 300.0))
        };
        assert!(asked, "the request is taken");
        let main = main_view(app, window);
        assert!(main.state.dialogs.fallback_menu.is_none() && !closed.get());
        main.state.dialogs.pending_native_menu = Some(PendingNativeMenu::Surface {
            surface_id: surface,
            x: 400.0,
            y: 300.0,
        });
        draw_until(app, window, |app| {
            main_view(app, window).state.dialogs.fallback_menu.is_some()
        });
        assert!(closed.get());
        assert!(
            main_view(app, window)
                .state
                .dialogs
                .pending_native_menu
                .is_none()
        );
    });
}

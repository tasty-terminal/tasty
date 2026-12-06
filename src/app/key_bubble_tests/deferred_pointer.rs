//! A queued press and drag from one tab must not replay on its replacement.
use super::{P, S, open_rig, select};
use crate::app::publication_input::DeferredEvent;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_queued_press_and_drag_stay_off_the_new_tab() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(S);
    let window = rig.window;
    let start = PhysicalPosition::new(320.0, 280.0);
    let end = PhysicalPosition::new(380.0, 300.0);
    let motion = |position| WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position,
    };
    for event in [
        motion(start),
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        },
        motion(end),
    ] {
        let target = rig
            .app
            .capture_publication_input(window, &event)
            .expect("old tab");
        rig.app.defer_publication_event(DeferredEvent::Window {
            window,
            event,
            target: Some(target),
        });
    }
    rig.with_state(|state, read| select(state, read, P));
    rig.frame();
    let main = rig.app.view.views[&window].as_main().unwrap();
    assert_ne!(main.cursor_position, Some(end));
    assert!(!main.left_mouse_down);
    assert!(rig.app.publication_inputs.pop().is_none());
    // The same motion captured on the current tab takes the normal window event path.
    let event = motion(end);
    let target = rig
        .app
        .capture_publication_input(window, &event)
        .expect("new tab");
    rig.app.defer_publication_event(DeferredEvent::Window {
        window,
        event,
        target: Some(target),
    });
    rig.frame();
    assert_eq!(
        rig.app.view.views[&window]
            .as_main()
            .unwrap()
            .cursor_position,
        Some(end)
    );
}

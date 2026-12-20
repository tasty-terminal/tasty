use super::{AppEvent, DeferredEvent, MAX_EVENTS, PublicationInputs};
use std::time::{Duration, Instant};
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, Ime, MouseButton, WindowEvent};
use winit::window::WindowId;

fn repaint(window_id: WindowId) -> DeferredEvent {
    DeferredEvent::App(AppEvent::EguiRepaint { window_id })
}

fn input(window: WindowId) -> DeferredEvent {
    DeferredEvent::Window {
        window,
        event: WindowEvent::Ime(Ime::Commit("a".into())),
        target: None,
    }
}

#[test]
fn repaint_burst_reserves_only_one_slot_per_window() {
    let mut queue = PublicationInputs::default();
    let first = WindowId::from(1);
    let second = WindowId::from(2);
    assert!(queue.push(repaint(first)).is_ok());
    assert!(queue.push(input(first)).is_ok());
    for _ in 0..MAX_EVENTS * 10 {
        assert!(queue.push(repaint(first)).is_ok());
        assert!(queue.push(repaint(second)).is_ok());
    }
    assert!(
        matches!(queue.pop(), Some(DeferredEvent::App(AppEvent::EguiRepaint { window_id })) if window_id == first)
    );
    assert!(matches!(
        queue.pop(),
        Some(DeferredEvent::Window {
            event: WindowEvent::Ime(_),
            ..
        })
    ));
    assert!(
        matches!(queue.pop(), Some(DeferredEvent::App(AppEvent::EguiRepaint { window_id })) if window_id == second)
    );
    assert!(queue.pop().is_none());
    assert_eq!(queue.bytes, 0);
    assert_eq!(queue.rejected, 0);
}

#[test]
fn timed_repaint_keeps_earliest_deadline_alongside_immediate_request() {
    let mut queue = PublicationInputs::default();
    let window_id = WindowId::from(1);
    let now = Instant::now();
    assert!(queue.push(repaint(window_id)).is_ok());
    for delay in [3, 1, 2] {
        assert!(
            queue
                .push(DeferredEvent::App(AppEvent::EguiRepaintAfter {
                    window_id,
                    at: now + Duration::from_secs(delay),
                }))
                .is_ok()
        );
    }
    assert!(matches!(
        queue.pop(),
        Some(DeferredEvent::App(AppEvent::EguiRepaint { .. }))
    ));
    assert!(
        matches!(queue.pop(), Some(DeferredEvent::App(AppEvent::EguiRepaintAfter { at, .. })) if at == now + Duration::from_secs(1))
    );
    assert!(queue.pop().is_none());
}

#[test]
fn only_lost_input_triggers_the_input_warning() {
    let mut queue = PublicationInputs::default();
    let window = WindowId::from(1);
    for _ in 0..MAX_EVENTS {
        assert!(queue.push(input(window)).is_ok());
    }
    assert!(queue.push(repaint(window)).is_err());
    assert!(
        queue
            .push(DeferredEvent::App(AppEvent::SessionOutputReady))
            .is_err()
    );
    assert_eq!(queue.rejected, 0);
    assert!(queue.rejected_windows.is_empty());
    assert!(queue.push(input(window)).is_err());
    assert_eq!(queue.rejected, 1);
    assert!(queue.rejected_windows.contains(&window));
}

fn window_event(window: WindowId, event: WindowEvent) -> DeferredEvent {
    DeferredEvent::Window {
        window,
        event,
        target: None,
    }
}

fn motion(window: WindowId, x: f64) -> DeferredEvent {
    window_event(
        window,
        WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, 0.0),
        },
    )
}

fn press(window: WindowId) -> DeferredEvent {
    window_event(
        window,
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        },
    )
}

/// Drains the queue as the pointer positions and presses it would replay.
fn replayed(queue: &mut PublicationInputs) -> Vec<Option<f64>> {
    std::iter::from_fn(|| queue.pop())
        .map(|event| match event {
            DeferredEvent::Window {
                event: WindowEvent::CursorMoved { position, .. },
                ..
            } => Some(position.x),
            _ => None,
        })
        .collect()
}

#[test]
fn pointer_motion_never_fills_the_queue() {
    let mut queue = PublicationInputs::default();
    let window = WindowId::from(1);
    for step in 0..MAX_EVENTS * 10 {
        assert!(queue.push(motion(window, step as f64)).is_ok());
        for axis in 0..2 {
            let axis = WindowEvent::AxisMotion {
                device_id: DeviceId::dummy(),
                axis,
                value: 1.0,
            };
            assert!(queue.push(window_event(window, axis)).is_ok());
        }
    }
    assert_eq!(replayed(&mut queue), [Some((MAX_EVENTS * 10 - 1) as f64)]);
    assert_eq!(queue.bytes, 0);
    assert_eq!(queue.rejected, 0);
}

#[test]
fn a_press_keeps_the_pointer_position_it_was_made_at() {
    let mut queue = PublicationInputs::default();
    let window = WindowId::from(1);
    for event in [
        motion(window, 1.0),
        motion(window, 2.0),
        press(window),
        motion(window, 3.0),
        motion(window, 4.0),
    ] {
        assert!(queue.push(event).is_ok());
    }
    assert_eq!(replayed(&mut queue), [Some(2.0), None, Some(4.0)]);
}

#[test]
fn motion_of_different_windows_stays_separate() {
    let mut queue = PublicationInputs::default();
    for (window, x) in [(1, 1.0), (2, 2.0), (1, 3.0)] {
        assert!(queue.push(motion(WindowId::from(window), x)).is_ok());
    }
    assert_eq!(replayed(&mut queue), [Some(1.0), Some(2.0), Some(3.0)]);
}

/// 로그에 남기는 이벤트 이름에는 입력한 글자가 들어가지 않는다.
#[test]
fn a_window_event_is_named_without_its_content() {
    for (event, name) in [
        (WindowEvent::Ime(Ime::Commit("secret".into())), "Ime"),
        (WindowEvent::Focused(true), "Focused"),
        (WindowEvent::RedrawRequested, "RedrawRequested"),
    ] {
        assert_eq!(super::window_event_name(&event), name);
    }
}

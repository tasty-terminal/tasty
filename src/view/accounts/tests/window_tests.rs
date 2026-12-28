//! 저널이 멈춘 동안 머리의 닫기 버튼.

use tasty_model::PhysicalPx;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

use super::HaltedClose;

fn moved(x: f64, y: f64) -> WindowEvent {
    WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    }
}

fn button(state: ElementState) -> WindowEvent {
    WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Left,
    }
}

fn click_from_to(halted: &mut HaltedClose, from: (f64, f64), to: (f64, f64)) -> bool {
    halted.click(&moved(from.0, from.1));
    assert!(!halted.click(&button(ElementState::Pressed)));
    halted.click(&moved(to.0, to.1));
    halted.click(&button(ElementState::Released))
}

#[test]
fn only_a_press_and_release_on_the_button_closes() {
    let drawn = || HaltedClose {
        button: Some(tasty_model::PhysicalRect {
            x: PhysicalPx(700.0),
            y: PhysicalPx(10.0),
            width: PhysicalPx(28.0),
            height: PhysicalPx(28.0),
        }),
        ..Default::default()
    };
    let (on, off) = ((710.0, 20.0), (100.0, 100.0));
    assert!(click_from_to(&mut drawn(), on, on));
    assert!(!click_from_to(&mut drawn(), on, off));
    assert!(!click_from_to(&mut drawn(), off, on));
    assert!(
        !click_from_to(&mut HaltedClose::default(), on, on),
        "a window with an OS close button draws none"
    );
}

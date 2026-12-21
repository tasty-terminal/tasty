//! Exercise the main-window event entry with a real X11 key and a fixed terminal target.
#![cfg(target_os = "linux")]
#[path = "../../../../src/x11_test_loop.rs"]
mod x11_test_loop;
use tasty_view::edit_key::EditKey;
use tasty_view::main_input::{HeldRoute, MainInputPort};
use tasty_view::main_view::{MainInput, MainView};
use tasty_view::surface_key::{InputDestination, KeyTarget, SurfaceKeyPort};
use tasty_view::terminal_key::{KeyPayload, KeyboardReadState, decide_key_to_terminal};
use winit::event::{ElementState, Event, Ime, KeyEvent, WindowEvent};
use winit::keyboard::ModifiersState;

#[derive(Default)]
struct InputHost {
    view: MainView,
    dirty: bool,
    pointer: Option<winit::dpi::PhysicalPosition<f64>>,
    bytes: Vec<u8>,
    receivers: Vec<(&'static str, u32)>,
}
impl SurfaceKeyPort for InputHost {
    fn surface_destination(&self, id: u32) -> InputDestination {
        InputDestination::Terminal(id)
    }
    fn focused_destination(&self, _: bool) -> (InputDestination, Option<u32>) {
        panic!("fixed key consulted current focus")
    }
    fn note_press(&mut self, id: u32, _: &KeyEvent) {
        self.receivers.push(("press", id));
    }
    fn terminal(&mut self, id: u32, key: &KeyEvent) {
        self.receivers.push(("terminal", id));
        let policy = KeyboardReadState {
            shift_enter_newline: false,
            app_cursor: false,
            is_alt_screen: false,
            scroll_offset: 0,
            rows: 4,
            option_as_meta: false,
            win32_console: false,
        };
        for payload in
            decide_key_to_terminal(policy, &key.logical_key, &key.text, ModifiersState::empty())
                .payloads
        {
            match payload {
                KeyPayload::Bytes(bytes) => self.bytes.extend(bytes),
                KeyPayload::Text(s) => self.bytes.extend(s.bytes()),
            }
        }
    }
    fn local_mesh(&mut self, _: u32, _: &KeyEvent) {
        panic!("local mesh received terminal input")
    }
    fn remote_mesh(&mut self, _: u32, _: &KeyEvent) {
        panic!("remote mesh received terminal input")
    }
    fn record_typing(&mut self, id: u32) {
        self.receivers.push(("typing", id));
    }
    fn body_input_closed(&self, _: u32) -> bool {
        false
    }
}
impl MainInputPort for InputHost {
    type AppEvent = ();
    fn presentation(&mut self) -> &mut MainView {
        &mut self.view
    }
    fn outbound_drag(&mut self, _: &WindowEvent, _: bool) -> bool {
        false
    }
    fn settle_key_event(&mut self, _: &WindowEvent) {}
    fn held_route(&self) -> HeldRoute {
        HeldRoute::Fresh
    }
    fn edit_replay(&self) -> bool {
        false
    }
    fn run_node_editor(&mut self, _: &WindowEvent) -> Option<Option<EditKey>> {
        Some(None)
    }
    fn continue_popup_edit(&mut self, _: bool, _: bool) -> bool {
        true
    }
    fn intercept_ime(&mut self, _: &WindowEvent) -> bool {
        false
    }
    fn dispatch_settled_bindings(&mut self, _: &KeyEvent, _: bool) -> bool {
        false
    }
    fn pointer_ownership(&mut self, _: &WindowEvent) -> (bool, bool) {
        (false, false)
    }
    fn feed_keyboard(&mut self, _: &WindowEvent, _: bool) -> (bool, bool) {
        (false, false)
    }
    fn feed_modifiers(&mut self, _: &WindowEvent) -> bool {
        false
    }
    fn feed_pointer(&mut self, _: &WindowEvent) -> (bool, bool) {
        (false, false)
    }
    fn dirty(&self) -> bool {
        self.dirty
    }
    fn mark_dirty(&mut self) {
        self.dirty = true;
    }
    fn request_redraw(&self) {}
    fn deliver(&mut self, event: MainInput, _: Option<EditKey>, _: bool, _: bool) {
        match event {
            MainInput::Key(key) if key.state == ElementState::Pressed => {
                MainView::deliver_key(self, KeyTarget::Surface(7), false, &key)
            }
            MainInput::Ime(Ime::Commit(text)) => self.view.commit_text(&text, Some((1, 2))),
            MainInput::MovePointer(position) => self.pointer = Some(position),
            _ => {}
        }
    }
}

#[test]
#[ignore = "requires an isolated X11 display and xdotool"]
#[allow(deprecated)]
fn native_key_pointer_and_ime_reach_the_same_crate_entry_without_app_state() {
    use std::time::{Duration, Instant};
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let display = std::env::var("TASTY_E2E_DISPLAY").unwrap();
    assert_eq!(std::env::var("DISPLAY").unwrap(), display);
    let mut event_loop = x11_test_loop::x11_event_loop::<()>();
    let window = event_loop
        .create_window(winit::window::Window::default_attributes())
        .unwrap();
    let mut host = InputHost::default();
    let id = u64::from(window.id()).to_string();
    let status = std::process::Command::new("xdotool")
        .args(["windowfocus", "--sync", &id, "key", "a"])
        .status()
        .unwrap();
    assert!(status.success());
    let deadline = Instant::now() + Duration::from_secs(5);
    while host.bytes.is_empty() && Instant::now() < deadline {
        event_loop.pump_events(Some(Duration::from_millis(20)), |event, _| {
            if let Event::WindowEvent {
                window_id, event, ..
            } = event
                && window_id == window.id()
            {
                let _window_action = MainView::handle_event(&mut host, event, false, false);
            }
        });
    }
    assert_eq!(host.bytes, b"a");
    assert_eq!(
        host.receivers,
        [("press", 7), ("terminal", 7), ("typing", 7)]
    );
    let pos = winit::dpi::PhysicalPosition::new(17., 9.);
    let action = MainView::handle_event(
        &mut host,
        WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: pos,
        },
        false,
        false,
    );
    assert!(matches!(action, tasty_view::key_event::ViewAction::None));
    assert_eq!(host.pointer, Some(pos));
    let action = MainView::handle_event(
        &mut host,
        WindowEvent::Ime(Ime::Commit("한".into())),
        false,
        false,
    );
    assert!(matches!(action, tasty_view::key_event::ViewAction::None));
    assert_eq!(host.view.echo_anchor(1, 2, 10), (3, 2));
    assert_eq!(host.view.echo_anchor(3, 2, 10), (3, 2));
}

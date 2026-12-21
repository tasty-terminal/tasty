//! The boot window's surface: an occlusion met while the window is still hidden is opened by the
//! events and moments that make the window visible, and by the main window taking the surface
//! over.
//! Run each test separately on an isolated X11 server: winit allows one loop per process.
use super::GpuState;
use crate::gpu::SurfaceError;
use std::sync::Arc;
use winit::dpi::PhysicalSize;
use winit::event::{Ime, WindowEvent};

const PHASE: &str = "boot.phase_gpu_init";

pub(super) type Loop = winit::event_loop::EventLoop<crate::AppEvent>;

/// The loop is returned so that it outlives the window: a window's redraw request needs it.
pub(super) fn x11_gpu(
    attributes: winit::window::WindowAttributes,
) -> (Loop, Arc<winit::window::Window>, GpuState) {
    let display = std::env::var("TASTY_E2E_DISPLAY").expect("isolated test display");
    assert_eq!(std::env::var("DISPLAY").unwrap(), display);
    let events = crate::x11_test_loop::x11_event_loop();
    #[allow(deprecated)]
    let window = Arc::new(events.create_window(attributes).unwrap());
    let settings = crate::settings::Settings::default();
    let instance = Arc::new(crate::app::new_gpu_instance());
    let gpu = pollster::block_on(async {
        let adapter = Arc::new(
            crate::app::select_gpu_adapter(&instance, &window)
                .await
                .unwrap(),
        );
        GpuState::new_shared(
            &instance,
            &adapter,
            window.clone(),
            &settings.appearance,
            settings.theme_runtime(),
            settings.general.wheel_line_scroll,
            events.create_proxy(),
        )
        .await
        .unwrap()
    });
    (events, window, gpu)
}

/// The boot loading frame meets an occluded surface. On X11 the wait has no time: it waits for an
/// event alone.
fn occlude(gpu: &mut GpuState, window: &winit::window::Window) {
    gpu.debug_fail_next_acquire(SurfaceError::Occluded);
    assert_eq!(
        gpu.render_loading(window, PHASE),
        Err(SurfaceError::Occluded)
    );
    assert!(!gpu.surface_ready());
    assert_eq!(gpu.surface_recovery.next_wake(), None);
}

#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn a_boot_window_occlusion_opens_on_showing_events_and_on_handover() {
    let _home = crate::test_support::IsolatedHome::new();
    let (mut events, window, mut gpu) =
        x11_gpu(winit::window::Window::default_attributes().with_visible(false));

    // Events that do not show the window leave the wait in place.
    occlude(&mut gpu, &window);
    for event in [WindowEvent::Occluded(true), WindowEvent::Focused(false)] {
        gpu.note_surface_event(&event);
        assert!(!gpu.surface_ready(), "{event:?}");
    }
    // Being shown, a size and input open it.
    gpu.note_surface_event(&WindowEvent::Occluded(false));
    assert!(gpu.surface_ready());
    for event in [
        WindowEvent::Resized(PhysicalSize::new(640, 480)),
        WindowEvent::Ime(Ime::Enabled),
        WindowEvent::Focused(true),
    ] {
        occlude(&mut gpu, &window);
        gpu.note_surface_event(&event);
        assert!(gpu.surface_ready(), "{event:?}");
    }

    // Showing the hidden window opens the occlusion met while it was hidden.
    occlude(&mut gpu, &window);
    gpu.show_first_window(&window);
    assert!(gpu.surface_ready());
    // winit learns that the window is mapped from the server's event.
    for _ in 0..100 {
        if window.is_visible() == Some(true) {
            break;
        }
        pump(&mut events);
    }
    assert_eq!(window.is_visible(), Some(true));

    // The main window takes over a visible boot window's surface: no unocclude event follows, so
    // the handover opens the wait and the first frame is drawn.
    occlude(&mut gpu, &window);
    gpu.surface_taken_over();
    assert!(gpu.surface_ready());
    assert_eq!(gpu.render_loading(&window, PHASE), Ok(()));
}

/// Runs the loop briefly so that winit reads the server's events. Nothing is handled.
fn pump(events: &mut Loop) {
    use winit::platform::pump_events::EventLoopExtPumpEvents as _;
    struct Ignore;
    impl winit::application::ApplicationHandler<crate::AppEvent> for Ignore {
        fn resumed(&mut self, _: &winit::event_loop::ActiveEventLoop) {}
        fn window_event(
            &mut self,
            _: &winit::event_loop::ActiveEventLoop,
            _: winit::window::WindowId,
            _: WindowEvent,
        ) {
        }
    }
    // Only the read events matter; whether the loop asked to exit does not.
    let _ = events.pump_app_events(Some(std::time::Duration::from_millis(10)), &mut Ignore);
}

pub(super) fn pass(gpu: &mut GpuState) -> egui::FullOutput {
    gpu.run_egui(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| ui.label("boot"));
    })
}

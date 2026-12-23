//! The windows of one App draw with one device. Each test runs in its own process: winit allows one
//! loop per process.
use super::GpuState;
use std::sync::Arc;
use winit::event_loop::EventLoop;

pub(super) type Rig = (crate::app::App, EventLoop<crate::AppEvent>);

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
    };
}

pub(super) fn rig() -> Rig {
    let events = crate::x11_test_loop::x11_event_loop();
    let app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    (app, events)
}

pub(super) fn open((app, events): &mut Rig) -> (Arc<winit::window::Window>, GpuState) {
    #[allow(deprecated)]
    let window = Arc::new(
        events
            .create_window(winit::window::Window::default_attributes().with_visible(false))
            .unwrap(),
    );
    let gpu = app
        .create_gpu_state(
            window.clone(),
            &crate::settings::Settings::default().appearance,
        )
        .unwrap();
    (window, gpu)
}

fn devices(app: &crate::app::App) -> usize {
    let report = app.gpu_instance.get().unwrap().generate_report().unwrap();
    report.hub.devices.num_allocated
}

pub(super) fn draws((window, gpu): &mut (Arc<winit::window::Window>, GpuState)) {
    let output = super::boot_surface_tests::pass(gpu);
    let shown = gpu.finish_egui_frame(window, output);
    assert_ne!(shown, tasty_view::window::UiPresent::Missed);
}

/// A second window waits for no device creation, closing one window leaves the other drawing, and
/// the last one gives the device back.
#[test]
fn windows_share_one_device_until_the_last_one_closes() {
    alone!("windows_share_one_device_until_the_last_one_closes");
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = rig();
    let mut first = open(&mut rig);
    let mut second = open(&mut rig);
    assert_eq!(first.1.device, second.1.device);
    assert_eq!(devices(&rig.0), 1);
    draws(&mut first);
    draws(&mut second);

    drop(first);
    draws(&mut second);
    let mut third = open(&mut rig);
    assert_eq!(third.1.device, second.1.device);
    draws(&mut third);

    drop((second, third));
    assert_eq!(devices(&rig.0), 0, "a windowless App holds no device");
    draws(&mut open(&mut rig));
}

/// The GPU memory of a closed window is given back while another window stays open and draws
/// nothing. Freeing a surface waits for the device to go idle, so collecting once at the end is enough.
#[test]
fn a_closed_window_gives_its_memory_back() {
    alone!("a_closed_window_gives_its_memory_back");
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = rig();
    let mut kept = open(&mut rig);
    draws(&mut kept);
    let device = kept.1.device.clone();
    // 할당기를 보고하지 않는 backend에서는 자원 수만 비교한다.
    let held = |app: &crate::app::App| {
        let report = app.gpu_instance.get().unwrap().generate_report().unwrap();
        let memory = device.generate_allocator_report();
        (
            memory.map_or(0, |memory| memory.total_allocated_bytes),
            report.hub.buffers.num_allocated,
            report.hub.textures.num_allocated,
        )
    };
    #[allow(clippy::disallowed_methods)] // reason: 분실되지 않은 device의 제출이 끝나기를 기다린다
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let before = held(&rig.0);
    for _ in 0..3 {
        let mut window = open(&mut rig);
        draws(&mut window);
        assert!(held(&rig.0) > before);
        drop(window);
        assert_eq!(held(&rig.0), before);
    }
}

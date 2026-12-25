//! The window size at the common acquire of the main and secondary windows. A frame laid out
//! before a recovery that changes the surface size acquires no image and is drawn again at the new
//! size. A window with a zero axis acquires no image whatever state its surface is in. Injected
//! acquire errors left pending show that no image was acquired. Run each test separately on an
//! isolated X11 server: winit allows one loop per process.
use super::boot_surface_tests::{pass, x11_gpu};
use crate::gpu::SurfaceError;
use std::time::{Duration, Instant};
use tasty_view::window::UiPresent;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;

fn sleep_to_wake(gpu: &super::GpuState) {
    let wake = gpu.surface_recovery.next_wake().expect("a wake");
    tasty_utils::time::sleep(wake.saturating_duration_since(Instant::now()));
}

#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn a_frame_laid_out_before_a_shrinking_recovery_is_not_drawn() {
    let _home = crate::test_support::IsolatedHome::new();
    let large = PhysicalSize::new(1200, 800);
    let small = PhysicalSize::new(800, 600);
    let (_events, window, mut gpu) = x11_gpu(
        winit::window::Window::default_attributes()
            .with_visible(true)
            .with_inner_size(large),
    );
    assert_eq!(gpu.size, large);
    let first = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, first), UiPresent::Shown);

    // The native window is small before the surface hears of it.
    // The size arrives through the server; the loop below waits for it.
    let _ = window.request_inner_size(small);
    for _ in 0..100 {
        if window.inner_size() == small {
            break;
        }
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert_eq!(window.inner_size(), small);

    // The surface is lost and its recreation failed. The test holds the next try, so a resize
    // keeps the invalid surface at its old size whatever the server's speed.
    gpu.debug_fail_next_acquire(SurfaceError::Lost);
    let lost = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, lost), UiPresent::Missed);
    gpu.surface_recovery
        .create_failed(Instant::now() + Duration::from_secs(3600));
    gpu.resize(small);
    assert_eq!(gpu.size, large);
    assert!(!gpu.take_recovery_resize());

    // The test releases the hold. The next try lays the frame out at the old size, then recreates
    // the surface at the window's size: that frame acquires no image (the pending error stays)
    // and is not drawn. The main window's next frame regrids for the new size.
    gpu.surface_recovery.create_failed(Instant::now());
    sleep_to_wake(&gpu);
    gpu.debug_fail_next_acquire(SurfaceError::Other);
    let stale = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, stale), UiPresent::Missed);
    assert_eq!(gpu.size, small);
    assert_eq!(gpu.debug_pending_faults(), 1);
    assert!(gpu.surface_ready());
    assert!(gpu.take_recovery_resize());
    assert!(!gpu.take_recovery_resize());

    // The next frame is laid out at the new size and acquires: it meets the pending error, then
    // the one after it is shown.
    let next = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, next), UiPresent::Missed);
    assert_eq!(gpu.debug_pending_faults(), 0);
    sleep_to_wake(&gpu);
    let fresh = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, fresh), UiPresent::Shown);
}

#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn a_zero_sized_window_acquires_no_image_in_any_surface_state() {
    let _home = crate::test_support::IsolatedHome::new();
    let size = PhysicalSize::new(640, 480);
    let zero = PhysicalSize::new(0, 480);
    let (_events, window, mut gpu) = x11_gpu(
        winit::window::Window::default_attributes()
            .with_visible(true)
            .with_inner_size(size),
    );
    let first = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, first), UiPresent::Shown);

    // A frame of a zero-sized window does not acquire and waits for a size, with no wake.
    let stays_waiting = |gpu: &mut super::GpuState| {
        let frame = pass(gpu);
        assert_eq!(gpu.finish_egui_frame(&window, frame), UiPresent::Missed);
        assert_eq!(gpu.debug_pending_faults(), 1, "no image was acquired");
        assert!(!gpu.surface_ready());
        assert_eq!(gpu.surface_recovery.next_wake(), None);
        // Another zero size does not open the wait.
        gpu.note_surface_event(&WindowEvent::Resized(zero));
        assert!(!gpu.surface_ready());
    };
    let restore = |gpu: &mut super::GpuState| {
        gpu.resize(size);
        gpu.note_surface_event(&WindowEvent::Resized(size));
        assert!(gpu.surface_ready());
    };

    // A valid surface.
    gpu.resize(zero);
    gpu.debug_fail_next_acquire(SurfaceError::Other);
    stays_waiting(&mut gpu);
    restore(&mut gpu);
    // The restored window acquires again: it meets the pending error.
    let frame = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, frame), UiPresent::Missed);
    assert_eq!(gpu.debug_pending_faults(), 0);

    // A failure wait whose time comes while the window is zero-sized.
    gpu.debug_fail_next_acquire(SurfaceError::Outdated);
    gpu.resize(zero);
    sleep_to_wake(&gpu);
    stays_waiting(&mut gpu);
    restore(&mut gpu);

    // An occlusion wait opened while the window is zero-sized.
    let frame = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, frame), UiPresent::Missed);
    assert_eq!(
        gpu.debug_pending_faults(),
        0,
        "the pending Outdated was met"
    );
    sleep_to_wake(&gpu);
    gpu.debug_fail_next_acquire(SurfaceError::Occluded);
    let frame = pass(&mut gpu);
    // The pending Outdated asked for a reconfigure; this frame reconfigures and meets Occluded.
    assert_eq!(gpu.finish_egui_frame(&window, frame), UiPresent::Missed);
    assert!(!gpu.surface_ready());
    gpu.resize(zero);
    gpu.debug_fail_next_acquire(SurfaceError::Other);
    // A size notification shows the window, so even a zero size opens the occlusion wait; the
    // frame then finds the zero size.
    gpu.note_surface_event(&WindowEvent::Resized(zero));
    assert!(gpu.surface_ready());
    stays_waiting(&mut gpu);
    restore(&mut gpu);
}

/// Waits for the acquire that another thread runs, as the window loop does before it sleeps.
fn collect(gpu: &mut super::GpuState) -> bool {
    for _ in 0..1000 {
        if gpu.collect_acquire() {
            return true;
        }
        if gpu.surface_recovery.next_wake().is_some() {
            return false;
        }
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    panic!("the acquire did not end");
}

fn frame(gpu: &mut super::GpuState, window: &winit::window::Window) -> UiPresent {
    let output = pass(gpu);
    gpu.finish_egui_frame(window, output)
}

/// A shown window whose last acquire timed out and whose next try is due.
fn timed_out(
    size: PhysicalSize<u32>,
) -> (
    super::boot_surface_tests::Loop,
    std::sync::Arc<winit::window::Window>,
    super::GpuState,
) {
    let (events, window, mut gpu) = x11_gpu(
        winit::window::Window::default_attributes()
            .with_visible(true)
            .with_inner_size(size),
    );
    assert_eq!(frame(&mut gpu, &window), UiPresent::Shown);
    assert!(!gpu.surface_recovery.may_block());
    gpu.debug_fail_next_acquire(SurfaceError::Timeout);
    assert_eq!(frame(&mut gpu, &window), UiPresent::Missed);
    assert_eq!(gpu.surface_recovery.failures(), 1);
    assert!(gpu.surface_recovery.may_block());
    sleep_to_wake(&gpu);
    (events, window, gpu)
}

/// After a timeout the next acquire runs on another thread. While it runs, the window neither
/// acquires nor configures; a resize that came meanwhile is applied before the next try.
#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn a_blocked_acquire_leaves_the_window_thread_and_delays_a_resize() {
    let _home = crate::test_support::IsolatedHome::new();
    let large = PhysicalSize::new(1200, 800);
    let small = PhysicalSize::new(800, 600);
    let (_events, window, mut gpu) = timed_out(large);

    // The injected acquire holds its thread. This thread returns before it ends: the failure is not
    // counted yet, and nothing else is tried.
    gpu.debug_block_next_acquire(SurfaceError::Timeout, Duration::from_secs(2));
    assert_eq!(frame(&mut gpu, &window), UiPresent::Missed);
    assert_eq!(gpu.surface_recovery.failures(), 1);
    assert!(!gpu.surface_ready());
    assert_eq!(gpu.surface_recovery.next_wake(), None);
    let _ = window.request_inner_size(small);
    gpu.resize(small);
    assert_eq!(gpu.size, large);

    assert!(!collect(&mut gpu));
    assert_eq!(gpu.surface_recovery.failures(), 2);
    assert!(gpu.surface_recovery.needs_configure());
    for _ in 0..100 {
        if window.inner_size() == small {
            break;
        }
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    sleep_to_wake(&gpu);
    assert_eq!(frame(&mut gpu, &window), UiPresent::Missed);
    assert_eq!(gpu.size, small);
    assert!(gpu.surface_ready());
}

/// The window draws the images that another thread acquired, and acquires by itself again once
/// presents settle.
#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn a_recovered_surface_returns_to_the_window_thread_after_settled_presents() {
    let _home = crate::test_support::IsolatedHome::new();
    let (_events, window, mut gpu) = timed_out(PhysicalSize::new(800, 600));
    for _ in 0..tasty_view::surface_recovery::SETTLED_PRESENTS {
        assert!(gpu.surface_recovery.may_block());
        assert_eq!(frame(&mut gpu, &window), UiPresent::Missed);
        assert!(collect(&mut gpu));
        assert_eq!(frame(&mut gpu, &window), UiPresent::Shown);
    }
    assert!(!gpu.surface_recovery.may_block());
    assert_eq!(frame(&mut gpu, &window), UiPresent::Shown);
}

/// An image that waits to be drawn is dropped before the surface is configured again, and closing
/// the window waits for the running acquire.
#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn a_waiting_image_is_dropped_before_a_configure() {
    let _home = crate::test_support::IsolatedHome::new();
    let size = PhysicalSize::new(800, 600);
    let (_events, window, mut gpu) = timed_out(size);
    assert_eq!(frame(&mut gpu, &window), UiPresent::Missed);
    assert!(collect(&mut gpu));
    gpu.reconfigure(size);
    // The dropped image is not drawn: this frame starts another acquire.
    assert_eq!(frame(&mut gpu, &window), UiPresent::Missed);
    assert!(!gpu.surface_ready());
    drop(gpu);
}

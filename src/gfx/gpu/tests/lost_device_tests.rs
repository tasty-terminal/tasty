//! The driver reports a lost device from the fence query that collects finished submissions. A Vulkan
//! device whose fence query can be told to fail stands in for that driver.
use super::shared_device::SharedDevice;
use super::shared_device_tests::{Rig, draws, open, rig};
use ash::vk;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use wgpu::hal::Adapter as _;
use wgpu::hal::api::Vulkan;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

static LOST: AtomicBool = AtomicBool::new(false);
static QUERY: OnceLock<vk::PFN_vkGetSemaphoreCounterValue> = OnceLock::new();

unsafe extern "system" fn query(
    device: vk::Device,
    semaphore: vk::Semaphore,
    value: *mut u64,
) -> vk::Result {
    if LOST.load(Ordering::Acquire) {
        return vk::Result::ERROR_DEVICE_LOST;
    }
    let query = QUERY.get().expect("the driver's query");
    // SAFETY: The arguments go unchanged to the driver function this one replaced.
    unsafe { query(device, semaphore, value) }
}

/// Opens a window whose device fails its fence query once [`LOST`] is set. None when the machine has
/// no Vulkan device with a core timeline semaphore.
fn open_losable(rig: &mut Rig) -> Option<(Arc<winit::window::Window>, super::GpuState)> {
    drop(open(rig));
    let adapter = Arc::clone(rig.0.shared_gpu.adapter.as_ref().expect("adapter"));
    let (features, limits) = (wgpu::Features::empty(), wgpu::Limits::default());
    let hints = wgpu::MemoryHints::MemoryUsage;
    let device = {
        // SAFETY: The hal adapter is only borrowed, and not destroyed.
        let hal = unsafe { adapter.as_hal::<Vulkan>() }?;
        // SAFETY: The features and limits are within what the adapter supports.
        let owner = unsafe { hal.open(features, &limits, &hints) }.expect("device");
        let raw = owner.device.raw_device();
        let mut functions = raw.fp_v1_2().clone();
        QUERY.set(functions.get_semaphore_counter_value).ok()?;
        functions.get_semaphore_counter_value = query;
        let raw = ash::Device::from_parts_1_3(
            raw.handle(),
            raw.fp_v1_0().clone(),
            raw.fp_v1_1().clone(),
            functions,
            raw.fp_v1_3().clone(),
        );
        let extensions = owner.device.enabled_device_extensions().to_vec();
        if extensions.contains(&ash::khr::timeline_semaphore::NAME) {
            return None;
        }
        let kept = Some(Box::new(|| {}) as wgpu::hal::DropCallback);
        // SAFETY: The handle was created from this adapter with these extensions, features and limits.
        // Its owner is leaked below, so it stays valid until the process ends.
        let device =
            unsafe { hal.device_from_raw(raw, kept, &extensions, features, &limits, &hints, 0, 0) }
                .expect("losable device");
        std::mem::forget(owner);
        device
    };
    let descriptor = wgpu::DeviceDescriptor {
        required_limits: limits,
        memory_hints: hints,
        ..Default::default()
    };
    // SAFETY: The device was opened from this adapter with the same features and limits.
    let (device, queue) =
        unsafe { adapter.create_device_from_hal(device, &descriptor) }.expect("wgpu device");
    let shared: Arc<SharedDevice> = rig.0.shared_gpu.device.seed(device, queue);
    let mut window = open(rig);
    assert_eq!(window.1.device, shared.device);
    draws(&mut window);
    Some(window)
}

/// Opening a window is the call that finds the loss. The window gets a new device, and
/// the next one shares it.
#[test]
fn a_loss_found_while_opening_a_window_gives_it_a_new_device() {
    alone!("a_loss_found_while_opening_a_window_gives_it_a_new_device");
    let mut rig = rig();
    let Some(first) = open_losable(&mut rig) else {
        tracing::warn!("skipped: no Vulkan device with a core timeline semaphore");
        return;
    };
    LOST.store(true, Ordering::Release);
    let mut second = open(&mut rig);
    assert_ne!(first.1.device, second.1.device);
    draws(&mut second);

    let mut third = open(&mut rig);
    assert_eq!(third.1.device, second.1.device);
    draws(&mut third);
}

/// Closing a window is the call that finds the loss. The app goes on and opens the next window.
#[test]
fn a_loss_found_while_closing_a_window_does_not_end_the_app() {
    alone!("a_loss_found_while_closing_a_window_does_not_end_the_app");
    let mut rig = rig();
    let Some(first) = open_losable(&mut rig) else {
        tracing::warn!("skipped: no Vulkan device with a core timeline semaphore");
        return;
    };
    LOST.store(true, Ordering::Release);
    drop(first);
    LOST.store(false, Ordering::Release);
    draws(&mut open(&mut rig));
}

/// Draws until the window shows a frame again, like its redraws at the times the recovery state sets.
fn draws_again((window, gpu): &mut (Arc<winit::window::Window>, super::GpuState)) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        gpu.drive_surface_wake(std::time::Instant::now());
        let output = super::boot_surface_tests::pass(gpu);
        if gpu.finish_egui_frame(window, output) == tasty_view::window::UiPresent::Shown
            && !gpu.device_lost()
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the window never draws again"
        );
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
    }
}

/// The windows that were open when the device was lost draw again, still share one device, and keep
/// the font atlas egui sent only once.
#[test]
fn open_windows_move_to_one_new_device_after_a_loss() {
    alone!("open_windows_move_to_one_new_device_after_a_loss");
    let mut rig = rig();
    let Some(mut first) = open_losable(&mut rig) else {
        tracing::warn!("skipped: no Vulkan device with a core timeline semaphore");
        return;
    };
    let mut second = open(&mut rig);
    draws(&mut second);
    let lost = first.1.device.clone();
    assert_eq!(second.1.device, lost);

    LOST.store(true, Ordering::Release);
    draws_again(&mut first);
    draws_again(&mut second);
    assert_ne!(first.1.device, lost);
    assert_eq!(first.1.device, second.1.device);
    let atlas = egui::TextureId::default();
    assert!(first.1.egui_renderer.texture(&atlas).is_some());
    assert!(second.1.egui_renderer.texture(&atlas).is_some());
}

/// A window with nothing to draw learns of the loss another window found, and asks for a redraw once.
#[test]
fn an_idle_window_wakes_up_for_a_loss_found_elsewhere() {
    alone!("an_idle_window_wakes_up_for_a_loss_found_elsewhere");
    let mut rig = rig();
    let Some(mut first) = open_losable(&mut rig) else {
        tracing::warn!("skipped: no Vulkan device with a core timeline semaphore");
        return;
    };
    let mut idle = open(&mut rig);
    draws(&mut idle);
    let now = std::time::Instant::now();
    assert_eq!(idle.1.drive_surface_wake(now), None);

    LOST.store(true, Ordering::Release);
    draws_again(&mut first);
    let wake = idle.1.drive_surface_wake(now).expect("a wake");
    assert_eq!(idle.1.drive_surface_wake(now), Some(wake));
    assert_eq!(idle.1.drive_surface_wake(wake), None);
    draws_again(&mut idle);
    assert_eq!(idle.1.device, first.1.device);
}

/// The first submission of a frame finds the loss after the image was acquired. The frame ends without a
/// panic, and so does closing the window before it moves to a new device.
#[test]
fn a_window_that_lost_its_device_while_drawing_closes_without_ending_the_app() {
    alone!("a_window_that_lost_its_device_while_drawing_closes_without_ending_the_app");
    let mut rig = rig();
    let Some(mut first) = open_losable(&mut rig) else {
        tracing::warn!("skipped: no Vulkan device with a core timeline semaphore");
        return;
    };
    LOST.store(true, Ordering::Release);
    let output = super::boot_surface_tests::pass(&mut first.1);
    first.1.finish_egui_frame(&first.0, output);
    assert!(first.1.device_lost());
    drop(first);
    draws(&mut open(&mut rig));
}

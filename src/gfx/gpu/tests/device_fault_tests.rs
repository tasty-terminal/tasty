//! An error reported to a shared device is recorded instead of ending the process, and stays with the
//! windows that used that device.
use super::shared_device_tests::{draws, open, rig};

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// Makes wgpu report an error outside any error scope.
fn misuse(device: &wgpu::Device) {
    // The buffer is invalid by design. Only the reported error matters.
    let _ = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("larger than the device allows"),
        size: device.limits().max_buffer_size + 4,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
}

#[test]
fn an_uncaptured_error_is_recorded_and_the_next_device_starts_clean() {
    alone!("an_uncaptured_error_is_recorded_and_the_next_device_starts_clean");
    let mut rig = rig();
    let mut old = open(&mut rig);
    draws(&mut old);
    assert_eq!(rig.0.shared_gpu.device.fault(), None);

    misuse(&old.1.device);
    let fault = rig.0.shared_gpu.device.fault().expect("a recorded error");
    assert_eq!(fault.kind, super::shared_device::GpuFaultKind::Validation);
    assert!(old.1.device_lost(), "the window must stop drawing");

    // The window is not moved in place, and no window opens on this device.
    old.1.note_device_loss(std::time::Instant::now());
    old.1.replace_lost_device();
    assert!(old.1.device_lost());
    assert!(rig.0.shared_gpu.device.check().is_err());

    rig.0.shared_gpu.reset();
    let mut new = open(&mut rig);
    assert_ne!(new.1.device, old.1.device);
    misuse(&old.1.device);
    assert_eq!(rig.0.shared_gpu.device.fault(), None, "a late error is old");
    draws(&mut new);
}

/// Dropping every resource of a faulted device must not panic either.
#[test]
fn a_faulted_window_closes_quietly() {
    alone!("a_faulted_window_closes_quietly");
    let mut rig = rig();
    let mut window = open(&mut rig);
    draws(&mut window);
    window.1.debug_fault_device();
    drop(window);
    rig.0.shared_gpu.reset();
    draws(&mut open(&mut rig));
}

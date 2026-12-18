//! Primary-surface acquisition and resize instrumentation.

use std::time::Instant;

use super::{GpuState, clamp_surface_dims};
use winit::dpi::PhysicalSize;

fn configure_dimensions(
    current: PhysicalSize<u32>,
    requested: PhysicalSize<u32>,
    max: u32,
    force: bool,
) -> Option<(u32, u32)> {
    if requested.width == 0 || requested.height == 0 {
        return None;
    }
    let dims = clamp_surface_dims(requested.width, requested.height, max);
    if dims != (requested.width, requested.height) {
        tracing::warn!(
            req_w = requested.width,
            req_h = requested.height,
            max,
            "surface resize request exceeds max_texture_dimension_2d; clamping"
        );
    }
    (force || dims != (current.width, current.height)).then_some(dims)
}

impl GpuState {
    /// Ordinary size notification. Scale, fonts and PTY geometry remain caller-owned.
    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        self.configure_surface(size, self.surface_invalid);
    }

    /// Recover a lost/outdated surface even when its dimensions did not change.
    pub fn reconfigure(&mut self, size: PhysicalSize<u32>) {
        self.configure_surface(size, true);
    }

    fn configure_surface(&mut self, requested: PhysicalSize<u32>, force: bool) {
        let max = self.device.limits().max_texture_dimension_2d;
        let Some((width, height)) = configure_dimensions(self.size, requested, max, force) else {
            if requested.width != 0 && requested.height != 0 {
                // Native placement can change at identical physical dimensions (DPI/move).
                self.follow_overlay_host();
            }
            return;
        };
        self.size = PhysicalSize::new(width, height);
        self.config.width = width;
        self.config.height = height;
        let start = Instant::now();
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::Configure);
        crate::stall_watchdog::StallSite::Configure.take();
        self.surface.configure(&self.device, &self.config);
        #[cfg(target_os = "macos")]
        {
            super::drawable::main(&self.drawable_window);
            self.timeout_count = 0;
        }
        self.surface_invalid = false;
        tracing::debug!(target: "tasty::gpu::surface", phase = "configure", width, height, force,
            elapsed_us = start.elapsed().as_micros() as u64);
        self.resize_overlay_surface(width, height);
        self.renderer.resize(&self.queue, width, height);
    }

    pub(super) fn submit_commands(&self, commands: impl IntoIterator<Item = wgpu::CommandBuffer>) {
        tasty_view::terminal_pass::submit_commands(&self.queue, commands);
    }

    pub(super) fn acquire_surface(&mut self) -> Result<wgpu::SurfaceTexture, wgpu::SurfaceError> {
        let start = Instant::now();
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::Acquire);
        let result = self.surface.get_current_texture();
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::None);
        #[cfg(target_os = "macos")]
        self.observe_timeout(result.as_ref().err());
        if matches!(
            result,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated)
        ) {
            self.surface_invalid = true;
        }
        tracing::debug!(target: "tasty::gpu::surface", phase = "acquire",
            elapsed_us = start.elapsed().as_micros() as u64, error = ?result.as_ref().err());
        result
    }

    #[cfg(target_os = "macos")]
    pub(super) fn observe_timeout(&mut self, error: Option<&wgpu::SurfaceError>) {
        if repeated_timeout(&mut self.timeout_count, error) {
            tracing::warn!("reconfiguring Metal surface after three drawable timeouts");
            self.reconfigure(self.size);
        }
    }

    pub(super) fn present_surface(&self, output: wgpu::SurfaceTexture) {
        let start = Instant::now();
        output.present();
        tracing::debug!(target: "tasty::gpu::surface", phase = "present",
            elapsed_us = start.elapsed().as_micros() as u64);
    }
}

#[cfg(any(target_os = "macos", test))]
fn repeated_timeout(count: &mut u8, error: Option<&wgpu::SurfaceError>) -> bool {
    if matches!(error, Some(wgpu::SurfaceError::Timeout)) {
        *count = count.saturating_add(1);
    } else {
        *count = 0;
    }
    *count >= 3
}

#[cfg(test)]
mod tests {
    #[test]
    fn reconfigure_only_after_three_consecutive_timeouts() {
        let mut count = 0;
        let timeout = Some(&wgpu::SurfaceError::Timeout);
        for reset in [None, Some(&wgpu::SurfaceError::Lost)] {
            assert!(!repeated_timeout(&mut count, timeout));
            assert!(!repeated_timeout(&mut count, timeout));
            assert!(!repeated_timeout(&mut count, reset));
        }
        assert!(!repeated_timeout(&mut count, timeout));
        assert!(!repeated_timeout(&mut count, timeout));
        assert!(repeated_timeout(&mut count, timeout));
    }
    use super::*;
    #[test]
    fn unchanged_valid_dimensions_skip_but_recovery_forces_configure() {
        let size = PhysicalSize::new(1000, 700);
        assert_eq!(configure_dimensions(size, size, 4096, false), None);
        assert_eq!(
            configure_dimensions(size, size, 4096, true),
            Some((1000, 700))
        );
    }
    #[test]
    fn real_resize_and_clamped_equivalence_are_distinct() {
        let size = PhysicalSize::new(4096, 700);
        assert_eq!(
            configure_dimensions(size, PhysicalSize::new(65535, 700), 4096, false),
            None
        );
        assert_eq!(
            configure_dimensions(size, PhysicalSize::new(800, 600), 4096, false),
            Some((800, 600))
        );
    }
    #[test]
    fn zero_dimensions_never_configure_even_during_recovery() {
        for size in [PhysicalSize::new(0, 10), PhysicalSize::new(10, 0)] {
            assert_eq!(
                configure_dimensions(PhysicalSize::new(10, 10), size, 4096, true),
                None
            );
        }
    }
    #[test]
    fn oversized_equivalent_size_warns_without_reconfiguring() {
        // real_resize_and_clamped_equivalence_are_distinct hits the same warning callsite with no
        // subscriber. If it registers the callsite first while only one dispatcher is registered,
        // tracing computes the interest from that thread's NoSubscriber and caches "never" for the
        // whole process, so this subscriber loses the warning. A lock cannot cover product paths
        // reached from other tests, so this assertion runs in its own process.
        if crate::test_support::rerun_alone(
            module_path!(),
            "oversized_equivalent_size_warns_without_reconfiguring",
        ) {
            return;
        }
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        struct Warnings(Arc<AtomicUsize>);
        impl tracing::Subscriber for Warnings {
            fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
                *metadata.level() == tracing::Level::WARN
                    && metadata.fields().field("req_w").is_some()
            }
            fn new_span(&self, _attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
                tracing::span::Id::from_u64(1)
            }
            fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}
            fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {
            }
            fn event(&self, _event: &tracing::Event<'_>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
            fn enter(&self, _span: &tracing::span::Id) {}
            fn exit(&self, _span: &tracing::span::Id) {}
        }
        let warnings = Arc::new(AtomicUsize::new(0));
        tracing::subscriber::with_default(Warnings(warnings.clone()), || {
            tracing::callsite::rebuild_interest_cache();
            let current = PhysicalSize::new(4096, 700);
            assert_eq!(configure_dimensions(current, current, 4096, false), None);
            assert_eq!(warnings.load(Ordering::Relaxed), 0);
            let oversized = PhysicalSize::new(65535, 700);
            assert_eq!(configure_dimensions(current, oversized, 4096, false), None);
            assert_eq!(
                warnings.load(Ordering::Relaxed),
                1,
                "an oversized equivalent request must still emit its clamp warning"
            );
            assert_eq!(
                configure_dimensions(current, oversized, 4096, true),
                Some((4096, 700))
            );
            assert_eq!(warnings.load(Ordering::Relaxed), 2);
            assert_eq!(
                configure_dimensions(current, PhysicalSize::new(0, 65535), 4096, true),
                None
            );
            assert_eq!(
                warnings.load(Ordering::Relaxed),
                2,
                "minimization must keep its original no-configure/no-warning contract"
            );
        });
    }
}

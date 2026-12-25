//! Opt-in, per-window debug fault injection at the common acquire of every window surface.

use super::GpuState;

#[derive(Default)]
pub(super) struct Probe {
    initialized: bool,
    started: Option<std::time::Instant>,
    after: std::time::Duration,
    remaining: u32,
    error: Option<crate::gpu::SurfaceError>,
    /// 오류 대신 창의 device를 실제로 잃게 한다.
    lose_device: Option<LoseDevice>,
}

/// device를 잃는 시점.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LoseDevice {
    BeforeAcquire,
    /// 이미지를 획득한 뒤 그리는 도중.
    Drawing,
}

impl GpuState {
    /// 이 표면의 다음 획득을 끝낼 주입 오류. 환경 변수는 이 표면의 첫 획득에서 한 번 읽는다.
    pub(super) fn debug_injected_fault(&mut self) -> Option<crate::gpu::SurfaceError> {
        if !self.surface_probe.initialized {
            self.surface_probe.initialized = true;
            self.surface_probe.started = Some(std::time::Instant::now());
            self.surface_probe.after = std::time::Duration::from_millis(
                std::env::var("TASTY_DEBUG_GPU_FAULT_AFTER_MS")
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    .min(60000),
            );
            // Bounded work, enabled only in an explicitly configured debug process.
            let repeats = std::env::var("TASTY_DEBUG_GPU_RESIZE_REPEATS")
                .ok()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0)
                .min(1000);
            for _ in 0..repeats {
                self.resize(self.size);
            }
            let fault = std::env::var("TASTY_DEBUG_GPU_FAULT").unwrap_or_default();
            if let Some((kind, count)) = fault.split_once(':') {
                self.surface_probe.remaining = count.parse::<u32>().unwrap_or(0).min(1000);
                self.surface_probe.lose_device = match kind {
                    "device-lost" => Some(LoseDevice::BeforeAcquire),
                    "device-lost-drawing" => Some(LoseDevice::Drawing),
                    _ => None,
                };
                self.surface_probe.error = match kind {
                    "timeout" => Some(crate::gpu::SurfaceError::Timeout),
                    "occluded" => Some(crate::gpu::SurfaceError::Occluded),
                    "lost" => Some(crate::gpu::SurfaceError::Lost),
                    "outdated" => Some(crate::gpu::SurfaceError::Outdated),
                    "oom" => Some(crate::gpu::SurfaceError::OutOfMemory),
                    _ => None,
                };
            }
        }
        if self
            .surface_probe
            .started
            .is_some_and(|t| t.elapsed() < self.surface_probe.after)
        {
            return None;
        }
        if self.debug_take_loss(LoseDevice::BeforeAcquire) {
            self.debug_lose_device();
            return None;
        }
        if self.surface_probe.remaining > 0
            && let Some(error) = self.surface_probe.error.clone()
        {
            self.surface_probe.remaining -= 1;
            tracing::info!(target: "tasty::gpu::surface", phase = "injected_acquire",
                    window_id = u64::from(self.surface_window.id()), remaining = self.surface_probe.remaining, ?error);
            return Some(error);
        }
        None
    }

    fn debug_take_loss(&mut self, at: LoseDevice) -> bool {
        let probe = &mut self.surface_probe;
        let due = probe
            .started
            .is_none_or(|started| started.elapsed() >= probe.after);
        let take = due && probe.lose_device == Some(at) && probe.remaining > 0;
        probe.remaining -= u32::from(take);
        take
    }

    /// 이미지를 획득한 뒤의 분실 주입.
    pub(super) fn debug_after_acquire(&mut self) {
        if self.debug_take_loss(LoseDevice::Drawing) {
            self.debug_lose_device();
        }
    }

    /// 이 창이 쥔 device를 버린다. 앞선 제출이 끝난 뒤 wgpu가 분실 콜백을 부른다.
    pub(crate) fn debug_lose_device(&mut self) {
        tracing::info!(target: "tasty::gpu::surface", phase = "injected_device_loss",
            window_id = u64::from(self.surface_window.id()));
        self.device.destroy();
        #[allow(clippy::disallowed_methods)]
        // reason: 버린 device의 앞선 제출이 끝나야 분실이 통지된다
        if let Err(e) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            tracing::warn!("waiting for the destroyed device failed: {e}");
        }
    }

    /// 다음 획득 하나를 `error`로 끝낸다. 시험만 건다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn debug_fail_next_acquire(&mut self, error: crate::gpu::SurfaceError) {
        self.surface_probe.initialized = true;
        self.surface_probe.started = None;
        self.surface_probe.remaining = 1;
        self.surface_probe.error = Some(error);
    }

    /// 아직 쓰지 않은 주입 오류 수. 시험이 이미지 획득이 없었음을 확인한다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn debug_pending_faults(&self) -> u32 {
        self.surface_probe.remaining
    }
}

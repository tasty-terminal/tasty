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
    /// 획득 대신 device에 오류를 남긴다.
    fault_device: bool,
    /// 주입한 오류를 돌려주기 전에 획득을 붙잡는 시간.
    block: std::time::Duration,
}

/// device를 잃는 시점.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LoseDevice {
    BeforeAcquire,
    /// 이미지를 획득한 뒤 그리는 도중.
    Drawing,
}

/// 획득 하나를 대신할 주입. 획득하는 스레드가 `block`만큼 막힌 뒤 `error`로 끝난다.
pub(super) struct InjectedFault {
    pub(super) error: crate::gpu::SurfaceError,
    pub(super) block: std::time::Duration,
}

/// 환경 변수로 주입을 켠 표면의 순번. 첫 획득 순서대로 1부터 센다.
static PROBED_SURFACES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 실패시킬 남은 GPU 생성 수. 처음 쓸 때 환경 변수에서 읽는다.
fn init_failures() -> &'static std::sync::atomic::AtomicU32 {
    static LEFT: std::sync::OnceLock<std::sync::atomic::AtomicU32> = std::sync::OnceLock::new();
    LEFT.get_or_init(|| {
        let count = env_number("TASTY_DEBUG_GPU_INIT_FAIL").unwrap_or(0);
        u32::try_from(count).unwrap_or(u32::MAX).into()
    })
}

/// `TASTY_DEBUG_GPU_INIT_FAIL=<n>`이면 이 프로세스의 처음 n번 GPU 생성을 오류로 끝낸다.
pub(crate) fn debug_fail_init() -> anyhow::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let taken = init_failures().fetch_update(Relaxed, Relaxed, |left| left.checked_sub(1));
    anyhow::ensure!(taken.is_err(), "GPU creation failure injected");
    Ok(())
}

/// 다음 `count`번의 GPU 생성을 오류로 끝낸다. 시험만 건다.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn debug_fail_next_inits(count: u32) {
    init_failures().store(count, std::sync::atomic::Ordering::Relaxed);
}

fn env_number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

impl GpuState {
    /// 이 표면의 다음 획득을 끝낼 주입 오류. 환경 변수는 이 표면의 첫 획득에서 한 번 읽는다.
    pub(super) fn debug_injected_fault(&mut self) -> Option<InjectedFault> {
        if !self.surface_probe.initialized {
            self.surface_probe.initialized = true;
            self.surface_probe.started = Some(std::time::Instant::now());
            self.surface_probe.after = std::time::Duration::from_millis(
                env_number("TASTY_DEBUG_GPU_FAULT_AFTER_MS")
                    .unwrap_or(0)
                    .min(60000),
            );
            self.surface_probe.block = std::time::Duration::from_millis(
                env_number("TASTY_DEBUG_GPU_FAULT_BLOCK_MS")
                    .unwrap_or(0)
                    .min(5000),
            );
            let ordinal = 1 + PROBED_SURFACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let targeted = env_number("TASTY_DEBUG_GPU_FAULT_WINDOW")
                .is_none_or(|window| window == u64::from(ordinal));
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
            if let Some((kind, count)) = fault.split_once(':').filter(|_| targeted) {
                self.surface_probe.remaining = count.parse::<u32>().unwrap_or(0).min(1000);
                self.surface_probe.lose_device = match kind {
                    "device-lost" => Some(LoseDevice::BeforeAcquire),
                    "device-lost-drawing" => Some(LoseDevice::Drawing),
                    _ => None,
                };
                self.surface_probe.fault_device = kind == "error";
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
        if self.surface_probe.fault_device && self.surface_probe.remaining > 0 {
            self.surface_probe.remaining -= 1;
            self.debug_fault_device();
            return Some(InjectedFault {
                error: crate::gpu::SurfaceError::Other,
                block: std::time::Duration::ZERO,
            });
        }
        if self.surface_probe.remaining > 0
            && let Some(error) = self.surface_probe.error.clone()
        {
            self.surface_probe.remaining -= 1;
            tracing::info!(target: "tasty::gpu::surface", phase = "injected_acquire",
                    window_id = u64::from(self.surface_window.id()), remaining = self.surface_probe.remaining, ?error);
            return Some(InjectedFault {
                error,
                block: self.surface_probe.block,
            });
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

    /// 이 창이 쥔 device에 메모리 부족 오류가 보고된 것으로 남긴다.
    pub(crate) fn debug_fault_device(&self) {
        tracing::info!(target: "tasty::gpu::surface", phase = "injected_device_error",
            window_id = u64::from(self.surface_window.id()));
        self.device_lease.0.debug_record_fault();
    }

    /// 다음 획득 하나를 `error`로 끝낸다. 시험만 건다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn debug_fail_next_acquire(&mut self, error: crate::gpu::SurfaceError) {
        self.debug_block_next_acquire(error, std::time::Duration::ZERO);
    }

    /// 다음 획득 하나를 `block`만큼 붙잡은 뒤 `error`로 끝낸다. 시험만 건다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn debug_block_next_acquire(
        &mut self,
        error: crate::gpu::SurfaceError,
        block: std::time::Duration,
    ) {
        self.surface_probe.initialized = true;
        self.surface_probe.started = None;
        self.surface_probe.block = block;
        self.surface_probe.remaining = 1;
        self.surface_probe.error = Some(error);
    }

    /// 아직 쓰지 않은 주입 오류 수. 시험이 이미지 획득이 없었음을 확인한다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn debug_pending_faults(&self) -> u32 {
        self.surface_probe.remaining
    }
}

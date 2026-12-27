//! 창들이 나눠 쓰는 wgpu device와 queue. device 생성은 드라이버가 돌려줄 때까지 창 스레드를 세우므로
//! 열린 창이 있으면 그 창의 것을 다시 쓴다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use anyhow::Result;
use winit::dpi::PhysicalSize;
use winit::window::Window;

/// 창마다 새로 만들지 않는 GPU 자원.
#[derive(Default)]
pub(crate) struct SharedGpu {
    /// 첫 창의 surface로 고른 어댑터.
    pub(crate) adapter: Option<Arc<wgpu::Adapter>>,
    pub(crate) device: DeviceSlot,
}

impl SharedGpu {
    /// 다음 창이 어댑터부터 다시 고르게 한다. 옛 device를 쥔 창을 모두 닫은 뒤에 부른다.
    pub(crate) fn reset(&mut self) {
        self.adapter = None;
        self.device.reset();
    }
}

/// 받는 곳이 따로 없어 device에 보고된 오류의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GpuFaultKind {
    OutOfMemory,
    Validation,
    Internal,
}

/// device에 보고된 첫 오류. App이 읽고 모든 창을 닫았다 다시 연다(`src/app/gpu_outage.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GpuFault {
    pub(crate) kind: GpuFaultKind,
    pub(crate) message: String,
}

impl std::fmt::Display for GpuFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

/// 한 자리의 device들이 나눠 쓰는 오류 칸. 첫 오류만 남는다.
#[derive(Clone, Default)]
struct FaultCell(Arc<OnceLock<GpuFault>>);

impl FaultCell {
    /// 그리는 도중이나 획득 스레드에서도 불리므로 기록만 한다.
    fn record(&self, fault: GpuFault) {
        if self.0.set(fault).is_ok()
            && let Some(fault) = self.0.get()
        {
            tracing::error!("GPU device reported an error: {fault}");
        }
    }
}

pub(super) struct SharedDevice {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    lost: Arc<AtomicBool>,
    fault: FaultCell,
}

impl SharedDevice {
    async fn request(adapter: &wgpu::Adapter, fault: FaultCell) -> Result<Arc<Self>> {
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("tasty_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                trace: wgpu::Trace::Off,
            })
            .await?;
        Ok(Self::watch(device, queue, fault))
    }

    /// 분실 콜백과 오류 핸들러를 건다. 핸들러가 없으면 wgpu는 error scope 밖의 오류를 패닉으로 끝낸다.
    fn watch(device: wgpu::Device, queue: wgpu::Queue, fault: FaultCell) -> Arc<Self> {
        let lost = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            flag.store(true, Ordering::Release);
            tracing::warn!("GPU device lost ({reason:?}): {message}");
        });
        let cell = fault.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let kind = match &error {
                wgpu::Error::OutOfMemory { .. } => GpuFaultKind::OutOfMemory,
                wgpu::Error::Validation { .. } => GpuFaultKind::Validation,
                wgpu::Error::Internal { .. } => GpuFaultKind::Internal,
            };
            cell.record(GpuFault {
                kind,
                message: error.to_string(),
            });
        }));
        Arc::new(Self {
            device,
            queue,
            lost,
            fault,
        })
    }

    /// 끝난 제출을 거두고 분실을 확인한다. 기다리지 않는다.
    pub(super) fn usable(&self) -> bool {
        self.collect();
        !self.is_lost()
    }

    /// 지금까지 알려진 분실이나 오류. 어느 쪽이든 이 device로 더 그리지 않는다. GPU를 부르지 않는다.
    pub(super) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire) || self.faulted()
    }

    /// 오류가 보고됐다. 창을 제자리에서 옮기지 않고 App이 모두 닫았다 다시 연다.
    pub(super) fn faulted(&self) -> bool {
        self.fault.0.get().is_some()
    }

    /// 핸들러가 받은 것과 같은 오류를 남긴다.
    #[cfg(debug_assertions)]
    pub(super) fn debug_record_fault(&self) {
        self.fault.record(GpuFault {
            kind: GpuFaultKind::OutOfMemory,
            message: "injected by TASTY_DEBUG_GPU_FAULT".into(),
        });
    }

    /// 빈 제출로 끝난 제출을 거둔다. `Device::poll`은 그 호출에서 분실이 드러나면 패닉하지만, 제출은 같은
    /// 회수를 하고 분실을 콜백으로 알린다. 드라이버의 메모리 부족도 wgpu가 분실로 처리하므로 여기서 받는다.
    fn collect(&self) {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        self.queue.submit([]);
        if let Some(error) = pollster::block_on(scope.pop()) {
            tracing::warn!("GPU device ran out of memory: {error}");
        }
    }
}

/// 열린 창들이 쓰는 device를 가리킨다. 소유는 창([`DeviceLease`])만 하므로 마지막 창이 닫히면 device와
/// 그 메모리가 회수된다. 복사본은 같은 자리를 가리킨다. 창은 하나를 갖고 있다가 device를 잃으면 이
/// 자리에서 새 device를 받으므로, 함께 잃은 창들이 다시 하나를 나눠 쓴다.
#[derive(Clone, Default)]
pub(crate) struct DeviceSlot(Arc<Mutex<Slot>>);

#[derive(Default)]
struct Slot {
    device: Weak<SharedDevice>,
    fault: FaultCell,
}

static SLOT_POISONED: AtomicBool = AtomicBool::new(false);

impl DeviceSlot {
    fn slot(&self) -> std::sync::MutexGuard<'_, Slot> {
        tasty_utils::poison::recover_mutex(self.0.lock(), "the GPU device slot", &SLOT_POISONED)
    }

    /// 이 자리의 device가 보고한 오류. [`Self::reset`]까지 남는다.
    pub(crate) fn fault(&self) -> Option<GpuFault> {
        self.slot().fault.0.get().cloned()
    }

    /// 오류를 지우고 다음 창이 새 device를 만들게 한다. 옛 device의 늦은 오류는 옛 칸에 남아 새 창에
    /// 영향을 주지 않는다.
    fn reset(&self) {
        *self.slot() = Slot::default();
    }

    /// 쓸 수 있는 device를 돌려준다. 없거나 분실됐으면 새로 만든다. 분실된 것을 쓰던 창은 스스로 여기로
    /// 와서 옮긴다(`GpuState::replace_lost_device`). 오류가 보고된 자리는 App이 비울 때까지 실패한다.
    pub(super) async fn get_or_request(
        &self,
        adapter: &wgpu::Adapter,
    ) -> Result<Arc<SharedDevice>> {
        let current = self.slot().device.upgrade();
        if let Some(shared) = current.filter(|shared| shared.usable()) {
            return Ok(shared);
        }
        self.check()?;
        let cell = self.slot().fault.clone();
        let shared = SharedDevice::request(adapter, cell).await?;
        self.slot().device = Arc::downgrade(&shared);
        Ok(shared)
    }

    /// 이 자리의 device가 오류를 보고했으면 실패한다.
    pub(crate) fn check(&self) -> Result<()> {
        match self.fault() {
            Some(fault) => Err(anyhow::anyhow!(
                "the GPU device reported an error ({fault})"
            )),
            None => Ok(()),
        }
    }

    /// 다음 창이 `device`를 쓰게 한다. 돌려준 것을 창이 받을 때까지 쥐고 있어야 한다.
    #[cfg(all(test, debug_assertions, target_os = "linux"))]
    pub(super) fn seed(&self, device: wgpu::Device, queue: wgpu::Queue) -> Arc<SharedDevice> {
        let cell = self.slot().fault.clone();
        let shared = SharedDevice::watch(device, queue, cell);
        self.slot().device = Arc::downgrade(&shared);
        shared
    }
}

/// 창 하나가 쥔 몫. [`super::GpuState`]의 마지막 필드라 그 창의 버퍼와 텍스처가 모두 놓인 뒤 버려진다.
/// 남은 창이 그리지 않아도 닫힌 창의 메모리가 돌아가도록 그때 한 번 거둔다.
pub(super) struct DeviceLease(pub(super) Arc<SharedDevice>);

impl Drop for DeviceLease {
    fn drop(&mut self) {
        self.0.collect();
    }
}

/// 창의 surface를 만들어 공유 device로 구성한다. surface 형식과 표시 방식은 창마다 고른다.
/// 공유 device의 분실은 처음 쓸 때 드러날 수 있어, 그때는 새 device로 한 번 다시 한다.
pub(super) async fn configured_surface(
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
    slot: &DeviceSlot,
    window: &Arc<Window>,
    size: PhysicalSize<u32>,
) -> Result<(
    wgpu::Surface<'static>,
    wgpu::SurfaceConfiguration,
    DeviceLease,
)> {
    for _ in 0..2 {
        let surface = instance.create_surface(window.clone())?;
        let shared = slot.get_or_request(adapter).await?;
        let config = surface_config(&surface, adapter, &shared.device, size)?;
        surface.configure(&shared.device, &config);
        if shared.usable() {
            return Ok((surface, config, DeviceLease(shared)));
        }
    }
    anyhow::bail!("the GPU device was lost while the window was being set up")
}

pub(super) fn surface_config(
    surface: &wgpu::Surface<'_>,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    size: PhysicalSize<u32>,
) -> Result<wgpu::SurfaceConfiguration> {
    let caps = surface.get_capabilities(adapter);
    let format = caps
        .formats
        .iter()
        .find(|f| !f.is_srgb())
        .copied()
        .or_else(|| caps.formats.first().copied())
        .ok_or_else(|| anyhow::anyhow!("no supported surface format found"))?;
    // 가상 디스플레이에서는 Fifo만으로 프레임 상한을 알 수 없어 실제 선택값을 기록한다.
    let present_mode = super::pick_present_mode(&caps.present_modes);
    tracing::info!(
        "surface present_mode={present_mode:?} (available: {:?})",
        caps.present_modes
    );
    Ok(super::initial_surface_config(
        size,
        device.limits().max_texture_dimension_2d,
        format,
        present_mode,
        caps.alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto),
    ))
}

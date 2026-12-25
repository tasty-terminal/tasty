//! 창들이 나눠 쓰는 wgpu device와 queue. device 생성은 드라이버가 돌려줄 때까지 창 스레드를 세우므로
//! 열린 창이 있으면 그 창의 것을 다시 쓴다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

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

pub(super) struct SharedDevice {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    lost: Arc<AtomicBool>,
}

impl SharedDevice {
    async fn request(adapter: &wgpu::Adapter) -> Result<Arc<Self>> {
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
        Ok(Self::watch(device, queue))
    }

    /// 분실 콜백을 건다.
    fn watch(device: wgpu::Device, queue: wgpu::Queue) -> Arc<Self> {
        let lost = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            flag.store(true, Ordering::Release);
            tracing::warn!("GPU device lost ({reason:?}): {message}");
        });
        Arc::new(Self {
            device,
            queue,
            lost,
        })
    }

    /// 끝난 제출을 거두고 분실을 확인한다. 기다리지 않는다.
    pub(super) fn usable(&self) -> bool {
        self.collect();
        !self.is_lost()
    }

    /// 지금까지 알려진 분실. GPU를 부르지 않는다.
    pub(super) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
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
pub(crate) struct DeviceSlot(Arc<Mutex<Weak<SharedDevice>>>);

static SLOT_POISONED: AtomicBool = AtomicBool::new(false);

impl DeviceSlot {
    fn current(&self) -> std::sync::MutexGuard<'_, Weak<SharedDevice>> {
        tasty_utils::poison::recover_mutex(self.0.lock(), "the GPU device slot", &SLOT_POISONED)
    }

    /// 쓸 수 있는 device를 돌려준다. 없거나 분실됐으면 새로 만든다. 분실된 것을 쓰던 창은 스스로 여기로
    /// 와서 옮긴다(`GpuState::replace_lost_device`).
    pub(super) async fn get_or_request(
        &self,
        adapter: &wgpu::Adapter,
    ) -> Result<Arc<SharedDevice>> {
        let current = self.current().upgrade();
        if let Some(shared) = current.filter(|shared| shared.usable()) {
            return Ok(shared);
        }
        let shared = SharedDevice::request(adapter).await?;
        *self.current() = Arc::downgrade(&shared);
        Ok(shared)
    }

    /// 다음 창이 `device`를 쓰게 한다. 돌려준 것을 창이 받을 때까지 쥐고 있어야 한다.
    #[cfg(all(test, debug_assertions, target_os = "linux"))]
    pub(super) fn seed(&self, device: wgpu::Device, queue: wgpu::Queue) -> Arc<SharedDevice> {
        let shared = SharedDevice::watch(device, queue);
        *self.current() = Arc::downgrade(&shared);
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

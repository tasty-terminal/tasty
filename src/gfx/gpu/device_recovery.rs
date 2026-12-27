//! GPU device를 잃은 창을 새 device로 옮긴다. 드라이버 재시작 등으로 잃은 device는 돌아오지 않으므로,
//! 그 device로 만든 자원을 모두 새로 만들어야 창이 다시 그려진다.
//! 규칙은 docs/dev-guide/gpu-rendering.md "device 분실".

use std::sync::Arc;
use std::time::Instant;

use super::GpuState;
use super::shared_device::{DeviceLease, SharedDevice, surface_config};
use tasty_cell_renderer::ViewportSize;
use tasty_view::surface_recovery::Failure;

impl GpuState {
    /// 쥔 device를 잃었고 아직 옮기지 않았다. 프레임을 그리는 도중에도 참이 될 수 있다.
    pub(super) fn device_lost(&self) -> bool {
        self.device_lease.0.is_lost()
    }

    /// 쥔 device를 잃었으면 복구 상태에 한 번 알려 다음 시도를 예약한다. device는 창들이 나눠 쓰므로,
    /// 분실을 다른 창이 발견했고 이 창은 그릴 일이 없어도 깨어난다. 다른 스레드가 표면을 획득하는
    /// 동안에는 미룬다. 알리면 획득 중 대기가 풀려 쓰고 있는 표면을 바꾸게 된다. 획득이 끝나면 창이
    /// 깨어나 다시 확인한다. 오류가 보고된 device는 옮기지 않으므로 알리지 않는다. App이 창을 닫는다.
    pub(crate) fn note_device_loss(&mut self, now: Instant) {
        if !self.device_loss_noted
            && !self.off_thread.is_running()
            && self.device_lost()
            && !self.device_lease.0.faulted()
        {
            self.device_loss_noted = true;
            self.surface_recovery.failed(Failure::Lost, now);
        }
    }

    /// 잃은 device를 새 device로 바꾸고 다시 그리게 한다. 실패하면 복구 상태가 다음 시도 시각을 정한다.
    /// 오류가 보고된 device의 창은 그대로 둔다. App이 창을 닫고 새로 연다(`src/app/gpu_outage.rs`).
    pub(super) fn replace_lost_device(&mut self) {
        if self.device_lease.0.faulted() {
            return;
        }
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::Configure);
        let replaced = pollster::block_on(self.devices.get_or_request(&self.adapter))
            .and_then(|shared| self.move_to_device(shared));
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::None);
        match replaced {
            Ok(()) => {
                self.surface_recovery.device_replaced();
                tracing::warn!("window moved to a new GPU device after a device loss");
                self.surface_window.request_redraw();
            }
            Err(error) => {
                if self.surface_recovery.create_failed(Instant::now()) {
                    tracing::warn!(
                        "could not replace the lost GPU device: {error}; trying again later"
                    );
                }
            }
        }
    }

    /// 창의 GPU 자원을 모두 `shared`에서 다시 만든다. 실패하면 창은 잃은 device를 계속 쥐고 있어 다음
    /// 시도가 처음부터 다시 한다.
    fn move_to_device(&mut self, shared: Arc<SharedDevice>) -> anyhow::Result<()> {
        let size = self.surface_window.inner_size();
        // 옛 표면에서 획득해 둔 이미지는 표면보다 먼저 버린다.
        self.off_thread.before_configure();
        // 한 창의 옛 swapchain이 살아 있는 동안 새 surface를 구성할 수 없다. 옛 것은 여기서 버려진다.
        self.surface = Arc::new(
            self.surface_instance
                .create_surface(self.surface_window.clone())?
                .into(),
        );
        let config = surface_config(&self.surface, &self.adapter, &shared.device, size)?;
        self.surface.configure(&shared.device, &config);
        anyhow::ensure!(shared.usable(), "the new GPU device was lost as well");

        self.device = shared.device.clone();
        self.queue = shared.queue.clone();
        self.config = config;
        self.window_size = size;
        let configured = winit::dpi::PhysicalSize::new(self.config.width, self.config.height);
        self.recovery_resized |= self.size != configured;
        self.size = configured;
        self.renderer.move_to_device(
            &self.device,
            &self.queue,
            self.config.format,
            ViewportSize::of_surface(&self.config),
        );
        self.egui_renderer
            .move_to_device(&shared, self.config.format, &self.egui_ctx);
        // 플러그인 화면의 텍스처는 플러그인이 갖고 있다. 새 대상은 텍스처가 없어 다음 프레임이 전체
        // 재전송을 요청한다.
        self.egui_mesh_targets.clear();
        self.egui_mesh_popup_targets.clear();
        self.egui_mesh_banner_targets.clear();
        self.attach_mesh_targets.clear();
        self.move_overlay_to_device();
        #[cfg(target_os = "macos")]
        {
            super::drawable::main(&self.surface_window);
            self.timeout_count = 0;
        }
        // 옛 device의 자원을 모두 놓은 뒤 마지막 몫을 놓는다.
        self.device_lease = DeviceLease(shared);
        self.device_loss_noted = false;
        Ok(())
    }

    /// WebView 오버레이를 새 device에 맞춘다. Windows의 host는 그대로 두고 비트맵만 다음 그리기가 다시
    /// 만든다. 다른 OS의 host는 surface와 함께 버리고, WebView 동기화가 필요할 때 다시 붙인다.
    fn move_overlay_to_device(&mut self) {
        #[cfg(windows)]
        if let Some(overlay) = self.overlay_surface.as_mut() {
            overlay.config = self.config.clone();
            overlay.surface = None;
            overlay.resized(self.config.width, self.config.height);
        }
        #[cfg(not(windows))]
        self.detach_overlay_surface();
    }
}

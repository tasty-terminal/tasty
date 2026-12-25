//! Primary-surface acquisition and resize instrumentation.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{GpuState, clamp_surface_dims};
use crate::gpu::SurfaceError;
use tasty_view::surface_recovery::{Configure, Failure, Step};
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
        self.configure_surface(size, self.surface_recovery.needs_configure());
    }

    /// Recover a lost/outdated surface even when its dimensions did not change.
    pub fn reconfigure(&mut self, size: PhysicalSize<u32>) {
        self.configure_surface(size, true);
    }

    fn configure_surface(&mut self, requested: PhysicalSize<u32>, force: bool) {
        self.window_size = requested;
        let max = self.device.limits().max_texture_dimension_2d;
        let Some((width, height)) = configure_dimensions(self.size, requested, max, force) else {
            if requested.width != 0 && requested.height != 0 {
                // Native placement can change at identical physical dimensions (DPI/move).
                self.follow_overlay_host();
            }
            return;
        };
        // 잃은 device로는 구성하지 않는다. 새 device로 옮길 때 창의 그때 크기로 구성한다.
        if self.device_lost() {
            return;
        }
        self.off_thread.before_configure();
        // 잃은 표면은 새로 만든 뒤에만 구성한다. 간격 안이거나 만들지 못하면 무효 상태를 그대로 둔다.
        match self.surface_recovery.configure_step(Instant::now()) {
            Configure::Hold => return,
            Configure::Recreate if !self.recreate_surface() => return,
            Configure::Recreate | Configure::Allowed => {}
        }
        self.size = PhysicalSize::new(width, height);
        self.config.width = width;
        self.config.height = height;
        let start = Instant::now();
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::Configure);
        crate::stall_watchdog::StallSite::Configure.take();
        self.surface.configure(&self.device, &self.config);
        #[cfg(target_os = "macos")]
        {
            super::drawable::main(&self.surface_window);
            self.timeout_count = 0;
        }
        self.surface_recovery.configured();
        tracing::debug!(target: "tasty::gpu::surface", phase = "configure", width, height, force,
            elapsed_us = start.elapsed().as_micros() as u64);
        self.resize_overlay_surface(width, height);
        self.renderer.resize(&self.queue, width, height);
    }

    /// 잃은 표면을 같은 창에서 새로 만든다. 옛 표면은 새 표면을 구성하기 전에 버린다(wgpu 30의
    /// `CurrentSurfaceTexture::Lost` 안내). 만들지 못하면 복구 상태가 다음 시도 시각을 정한다.
    fn recreate_surface(&mut self) -> bool {
        match self
            .surface_instance
            .create_surface(self.surface_window.clone())
        {
            Ok(surface) => {
                self.surface = Arc::new(surface.into());
                self.surface_recovery.created();
                tracing::info!(target: "tasty::gpu::surface", phase = "recreate");
                true
            }
            Err(error) => {
                self.surface_recovery.create_failed(Instant::now());
                tracing::warn!("could not recreate the lost surface: {error}; trying again later");
                false
            }
        }
    }

    pub(super) fn submit_commands(&self, commands: impl IntoIterator<Item = wgpu::CommandBuffer>) {
        tasty_view::terminal_pass::submit_commands(&self.queue, commands);
    }

    /// 획득 전에 복구 상태를 묻고 그 답을 따른다. 아직 시도하지 말라고 하면 `Waiting`이다. 창의 한
    /// 축이 0이면 표면의 상태와 관계없이 크기 0 대기를 두고 `Waiting`이다. 다시 구성하거나 새로 만들
    /// 표면은 그 일을 먼저 하고, 하지 못하면 역시 `Waiting`이다. 이미지는 획득하지 않는다.
    fn prepare_acquire(&mut self) -> Result<(), SurfaceError> {
        self.collect_acquire();
        let step = self.surface_recovery.step(Instant::now());
        if step == Step::Wait {
            return Err(SurfaceError::Waiting);
        }
        if self.window_size.width == 0 || self.window_size.height == 0 {
            // 0이 아닌 크기 변경이 연다. 그때까지 옛 표면도 획득하지 않는다.
            self.surface_recovery.zero_sized();
            return Err(SurfaceError::Waiting);
        }
        if self.device_lost() {
            // 이 프레임의 터미널과 메시는 옛 device에 준비했다. 옮긴 뒤 다음 프레임부터 그린다.
            self.replace_lost_device();
            return Err(SurfaceError::Waiting);
        }
        if matches!(step, Step::Recreate | Step::Reconfigure) {
            let before = self.size;
            let size = self.surface_window.inner_size();
            self.reconfigure(size);
            self.recovery_resized |= self.size != before;
            if self.surface_recovery.needs_configure() {
                if size.width == 0 || size.height == 0 {
                    self.surface_recovery.zero_sized();
                }
                return Err(SurfaceError::Waiting);
            }
        }
        Ok(())
    }

    /// 다음 화면 텍스처를 얻는다([`Self::prepare_acquire`] 뒤 획득).
    pub(super) fn acquire_surface(&mut self) -> Result<wgpu::SurfaceTexture, SurfaceError> {
        self.prepare_acquire()?;
        self.acquire_texture()
    }

    /// 화면 기술자를 `size`로 만든 프레임의 텍스처를 얻는다. 복구 구성으로 표면 크기가 기술자와
    /// 달라졌으면 이미지를 획득하기 전에 돌아간다. 옛 크기의 기술자와 배치로 새 표면에 그리지 않고,
    /// present하지 않을 이미지를 획득하지도 않는다. 창을 다시 그리게 해 다음 프레임을 새 크기로
    /// 그린다. 실패로 세지 않는다.
    pub(super) fn acquire_sized(
        &mut self,
        size: [u32; 2],
    ) -> Result<wgpu::SurfaceTexture, SurfaceError> {
        self.prepare_acquire()?;
        if [self.size.width, self.size.height] != size {
            tracing::debug!(target: "tasty::gpu::surface", phase = "size_changed",
                frame_w = size[0], frame_h = size[1],
                surface_w = self.size.width, surface_h = self.size.height);
            self.surface_window.request_redraw();
            return Err(SurfaceError::SizeChanged);
        }
        self.acquire_texture()
    }

    /// 표면 이미지를 획득한다. 실패는 복구 상태에 알린다. 막힐 수 있는 표면이면 다른 스레드에 맡기고
    /// `Waiting`을 돌려준다. 끝나면 창이 깨어나 그 이미지로 다음 프레임을 그린다.
    fn acquire_texture(&mut self) -> Result<wgpu::SurfaceTexture, SurfaceError> {
        if let Some(texture) = self.off_thread.take_ready() {
            return Ok(texture);
        }
        let attempt = super::surface_acquire::Attempt {
            #[cfg(debug_assertions)]
            fault: self.debug_injected_fault(),
            surface: self.surface.clone(),
        };
        let Some(attempt) = self.acquire_off_thread(attempt) else {
            return Err(SurfaceError::Waiting);
        };
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::Acquire);
        let (result, blocked) = attempt.run();
        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::None);
        #[cfg(target_os = "macos")]
        self.observe_timeout(result.as_ref().err());
        if let Err(error) = &result {
            self.note_acquire_error(error, blocked);
        }
        #[cfg(debug_assertions)]
        if result.is_ok() {
            self.debug_after_acquire();
        }
        tracing::debug!(target: "tasty::gpu::surface", phase = "acquire",
            elapsed_us = blocked.as_micros() as u64, error = ?result.as_ref().err());
        result
    }

    /// 획득 중의 복구 구성이 표면 크기를 바꿨는가. 읽으면 지운다. 메인 창이 프레임 앞에서 읽어 새
    /// 터미널의 기본 격자를 다시 정한다.
    pub(crate) fn take_recovery_resize(&mut self) -> bool {
        std::mem::take(&mut self.recovery_resized)
    }

    /// 획득 실패를 복구 상태에 알린다. 연속 실패 1, 2, 4, 8, …번째에만 그때의 창 상태와 함께 기록한다.
    pub(super) fn note_acquire_error(&mut self, error: &SurfaceError, blocked: Duration) {
        let failure = match error {
            SurfaceError::Timeout => Failure::Timeout,
            SurfaceError::Occluded => Failure::Occluded,
            SurfaceError::Outdated => Failure::Outdated,
            SurfaceError::Lost => Failure::Lost,
            SurfaceError::OutOfMemory
            | SurfaceError::Other
            | SurfaceError::Waiting
            | SurfaceError::SizeChanged => Failure::Other,
        };
        if self.surface_recovery.failed(failure, Instant::now()) {
            let message = format!("surface error: {error}; trying again later");
            tracing::warn!(
                "{message}; failures={} blocked_ms={} {}",
                self.surface_recovery.failures(),
                blocked.as_millis(),
                self.surface_window_state()
            );
            crate::crash_report::record_error(&message);
        }
    }

    /// 창 사건 하나가 표면 대기를 열면([`tasty_view::window::open_surface_wait`]) 남겨 둔 프레임을
    /// 그린다. View가 아닌 창(부팅, 종료 중의 부팅, 부팅 오류, 셸 설정, 홈 사용 중)이 모든 사건을
    /// 넘긴다.
    pub(crate) fn note_surface_event(&mut self, event: &winit::event::WindowEvent) {
        if tasty_view::window::open_surface_wait(&mut self.surface_recovery, event) {
            self.surface_window.request_redraw();
        }
    }

    /// 창이 보이게 됐다(숨겨 만든 창을 보였거나, 이미 보이는 창이 이 표면을 넘겨받았다). 숨긴
    /// 동안 받은 가림은 풀고 남겨 둔 프레임을 그린다. 가림 해제 사건은 이미 지나갔을 수 있다.
    pub(crate) fn surface_shown(&mut self) {
        if self.surface_recovery.visible() {
            self.surface_window.request_redraw();
        }
    }

    /// 이 표면을 메인 창이 넘겨받았다. 부팅 창이 이미 보이면 가림 해제 사건이 다시 오지 않으므로
    /// 부팅 중에 둔 가림 대기를 연다.
    pub(crate) fn surface_taken_over(&mut self) {
        if self.surface_window.is_visible() != Some(false) {
            self.surface_shown();
        }
    }

    /// 숨겨 만든 첫 창(부팅, 셸 설정, 부팅 오류, 홈 사용 중)을 보이고 표면의 가림 대기를 연다.
    pub(crate) fn show_first_window(&mut self, window: &winit::window::Window) {
        #[cfg(debug_assertions)]
        crate::boot::debug_background::show_boot_window(window);
        #[cfg(not(debug_assertions))]
        window.set_visible(true);
        self.surface_shown();
    }

    /// 표면의 다음 시도 시각이 왔으면 창을 다시 그리게 하고, 다음으로 깨울 시각을 돌려준다.
    /// View가 아닌 창(홈 사용 중, 셸 설정, 부팅 오류)이 대기 직전에 부른다.
    pub fn drive_surface_wake(&mut self, now: Instant) -> Option<Instant> {
        // 끝난 획득을 먼저 거둔다. 획득하는 동안에는 device 분실을 알리지 않는다.
        let acquired = self.collect_acquire();
        self.note_device_loss(now);
        if self.surface_recovery.take_wake(now) || acquired {
            self.surface_window.request_redraw();
        }
        self.surface_recovery.next_wake()
    }

    /// 지금 그리기를 시도해도 되는가. 아니면 [`Self::drive_surface_wake`]의 시각에 다시 그린다.
    pub fn surface_ready(&self) -> bool {
        self.surface_recovery.ready(Instant::now())
    }

    #[cfg(target_os = "macos")]
    pub(super) fn observe_timeout(&mut self, error: Option<&crate::gpu::SurfaceError>) {
        if repeated_timeout(&mut self.timeout_count, error) {
            tracing::warn!("reconfiguring Metal surface after three drawable timeouts");
            self.reconfigure(self.size);
        }
    }

    /// 획득한 텍스처를 present한다. 표면의 실패 횟수와 모든 대기를 지운다.
    pub(super) fn present_surface(&mut self, output: wgpu::SurfaceTexture) {
        let start = Instant::now();
        self.queue.present(output);
        // 제출하다 device를 잃은 프레임은 보였다고 볼 수 없다. 시도 간격을 되돌리지 않는다.
        if !self.device_lost() {
            // 한 번으로 끝난 실패는 남기지 않는다. 이어진 실패는 언제 풀렸는지 남긴다.
            let failures = self.surface_recovery.failures();
            if failures > 1 {
                tracing::warn!(
                    "surface recovered after {failures} failures; {}",
                    self.surface_window_state()
                );
            }
            self.surface_recovery.presented();
        }
        tracing::debug!(target: "tasty::gpu::surface", phase = "present",
            elapsed_us = start.elapsed().as_micros() as u64);
    }
}

#[cfg(any(target_os = "macos", test))]
fn repeated_timeout(count: &mut u8, error: Option<&crate::gpu::SurfaceError>) -> bool {
    match error {
        Some(crate::gpu::SurfaceError::Timeout) => *count = count.saturating_add(1),
        // 가려진 창의 건너뜀은 시간 초과 연속을 늘리지도 끊지도 않는다.
        Some(crate::gpu::SurfaceError::Occluded) => {}
        _ => *count = 0,
    }
    *count >= 3
}

#[cfg(test)]
mod tests {
    #[test]
    fn reconfigure_only_after_three_consecutive_timeouts() {
        let mut count = 0;
        let timeout = Some(&crate::gpu::SurfaceError::Timeout);
        for reset in [None, Some(&crate::gpu::SurfaceError::Lost)] {
            assert!(!repeated_timeout(&mut count, timeout));
            assert!(!repeated_timeout(&mut count, timeout));
            assert!(!repeated_timeout(&mut count, reset));
        }
        assert!(!repeated_timeout(&mut count, timeout));
        assert!(!repeated_timeout(&mut count, timeout));
        assert!(repeated_timeout(&mut count, timeout));
    }
    #[test]
    fn occlusion_neither_counts_nor_breaks_a_timeout_run() {
        let mut count = 0;
        let timeout = Some(&crate::gpu::SurfaceError::Timeout);
        let occluded = Some(&crate::gpu::SurfaceError::Occluded);
        for _ in 0..5 {
            assert!(!repeated_timeout(&mut count, occluded));
        }
        assert!(!repeated_timeout(&mut count, timeout));
        assert!(!repeated_timeout(&mut count, occluded));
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

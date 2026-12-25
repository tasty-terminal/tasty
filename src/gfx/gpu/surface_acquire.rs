//! 창 스레드 밖의 표면 획득. 시간 초과가 난 표면은 다음 획득도 wgpu의 상한(1초)까지 막힐 수 있다.
//! 창 스레드에서 다시 시도하면 모든 창의 입력과 그리기, 원격 attach가 함께 멈춘다. 그런 표면은
//! 스레드 하나가 획득하고, 창은 결과가 온 뒤 다음 프레임에서 그 이미지에 그린다.
//!
//! 획득하는 동안 표면을 구성하거나 버리면 안 된다. 구성은 복구 상태가 미루고
//! ([`tasty_view::surface_recovery::SurfaceRecovery::acquire_started`]), 창을 닫으면 끝나기를 기다린다.

use super::GpuState;
use crate::gpu::SurfaceError;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// 증상을 확인한 OS에서만 쓴다. 다른 OS는 창 스레드에서 획득한다.
const OFF_WINDOW_THREAD: bool = cfg!(target_os = "linux");

type Acquired = Result<wgpu::SurfaceTexture, SurfaceError>;

/// 획득 한 번. 어느 스레드에서 해도 같다.
pub(super) struct Attempt {
    pub(super) surface: Arc<super::window_surface::WindowSurface>,
    #[cfg(debug_assertions)]
    pub(super) fault: Option<super::debug_surface::InjectedFault>,
}

impl Attempt {
    pub(super) fn run(self) -> (Acquired, Duration) {
        let start = Instant::now();
        #[cfg(debug_assertions)]
        if let Some(fault) = self.fault {
            tasty_utils::time::sleep(fault.block);
            return (Err(fault.error), start.elapsed());
        }
        let result = super::surface_error::acquire(&self.surface);
        (result, start.elapsed())
    }
}

/// 다른 스레드에서 도는 획득.
struct Running {
    result: Receiver<(Acquired, Duration)>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// 도는 동안 구성 요청을 미뤘다.
    stale: bool,
}

impl Drop for Running {
    /// 표면과 창은 획득이 끝난 뒤에만 버린다. wgpu가 획득에 상한을 두므로 오래 기다리지 않는다.
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let end = tasty_utils::thread_join::join_until(
                thread,
                Instant::now() + tasty_utils::thread_join::EXIT_LIMIT,
            );
            if end != tasty_utils::thread_join::JoinEnd::Joined {
                tracing::error!("surface acquire thread did not end normally: {end:?}");
            }
        }
    }
}

/// 획득 스레드가 끝나면(패닉 포함) 창을 깨운다.
struct WakeWindow(
    winit::event_loop::EventLoopProxy<crate::AppEvent>,
    winit::window::WindowId,
);

impl Drop for WakeWindow {
    fn drop(&mut self) {
        crate::shortcuts::send_app_event(
            &self.0,
            crate::AppEvent::EguiRepaint { window_id: self.1 },
        );
    }
}

/// 창 스레드 밖에서 하는 획득의 상태.
#[derive(Default)]
pub(super) struct OffThread {
    running: Option<Running>,
    /// 획득했지만 아직 그리지 않은 이미지. 표면을 구성하기 전에 버린다.
    ready: Option<wgpu::SurfaceTexture>,
}

impl OffThread {
    /// 다른 스레드가 표면을 획득하고 있다. 끝날 때까지 표면을 구성하거나 바꾸지 않는다.
    pub(super) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub(super) fn take_ready(&mut self) -> Option<wgpu::SurfaceTexture> {
        self.ready.take()
    }

    /// 구성 요청이 왔다. 도는 획득이 있으면 끝난 뒤 다시 구성하게 표시하고, 아니면 이미지를 버린다.
    pub(super) fn before_configure(&mut self) {
        self.ready = None;
        if let Some(running) = self.running.as_mut() {
            running.stale = true;
        }
    }
}

impl GpuState {
    /// 막힐 수 있는 표면이면 획득을 다른 스레드에 맡긴다. 창 스레드에서 해야 하면 `attempt`를 돌려준다.
    pub(super) fn acquire_off_thread(&mut self, attempt: Attempt) -> Option<Attempt> {
        if !OFF_WINDOW_THREAD || !self.surface_recovery.may_block() {
            return Some(attempt);
        }
        let (send, result) = std::sync::mpsc::channel();
        let wake = WakeWindow(self.proxy.clone(), self.surface_window.id());
        let spawned = std::thread::Builder::new()
            .name("surface-acquire".into())
            .spawn(move || {
                // 결과를 보내고 채널을 닫은 뒤 깨운다. 먼저 선언한 값이 나중에 버려진다.
                let _wake = wake;
                let send = send;
                if send.send(attempt.run()).is_err() {
                    // 창을 닫는 중이다. 결과는 필요 없다.
                    tracing::debug!(target: "tasty::gpu::surface", phase = "acquire_dropped");
                }
            });
        match spawned {
            Ok(thread) => {
                self.off_thread.running = Some(Running {
                    result,
                    thread: Some(thread),
                    stale: false,
                });
                self.surface_recovery.acquire_started();
            }
            Err(error) => {
                tracing::warn!("could not start the surface acquire thread: {error}");
                self.note_acquire_error(&SurfaceError::Other, Duration::ZERO);
            }
        }
        None
    }

    /// 다른 스레드의 획득이 끝났으면 결과를 복구 상태에 알린다. 지금 그릴 수 있게 됐으면 `true`다.
    pub(crate) fn collect_acquire(&mut self) -> bool {
        let Some(running) = self.off_thread.running.as_ref() else {
            return false;
        };
        let (result, blocked) = match running.result.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => (Err(SurfaceError::Other), Duration::ZERO),
        };
        let stale = running.stale;
        self.off_thread.running = None;
        self.surface_recovery.acquire_finished(stale);
        tracing::debug!(target: "tasty::gpu::surface", phase = "acquire", off_thread = true, stale,
            elapsed_us = blocked.as_micros() as u64, error = ?result.as_ref().err());
        match result {
            Ok(texture) => {
                // 미룬 구성이 있으면 옛 크기의 이미지다.
                self.off_thread.ready = (!stale).then_some(texture);
                true
            }
            Err(error) => {
                self.note_acquire_error(&error, blocked);
                false
            }
        }
    }

    /// 획득 실패 기록에 함께 남기는 창의 상태. X11에서는 서버에 묻는 값이 있으므로 기록할 때만 부른다.
    pub(super) fn surface_window_state(&self) -> String {
        let window = &self.surface_window;
        format!(
            "window={} visible={:?} minimized={:?} focused={} position={:?} window_size={:?} \
             surface_size={:?} monitor={:?} present_mode={:?}",
            u64::from(window.id()),
            window.is_visible(),
            window.is_minimized(),
            window.has_focus(),
            window.outer_position().ok(),
            window.inner_size(),
            self.size,
            window.current_monitor().and_then(|monitor| monitor.name()),
            self.config.present_mode,
        )
    }
}

use std::sync::Arc;

use crate::{repaint::RepaintSource, state::ViewState};
use tasty_surface_recovery::SurfaceRecovery;

/// Native backend operation required to submit an auxiliary egui frame.
pub trait WindowRenderer {
    type Output;
    fn present_ui(&mut self, window: &winit::window::Window, output: Self::Output) -> UiPresent;
    /// 이 창 표면의 복구 상태. 그려도 되는지와 다음에 깨울 시각을 답한다.
    fn surface_recovery(&self) -> &SurfaceRecovery;
    fn surface_recovery_mut(&mut self) -> &mut SurfaceRecovery;
    /// 이 창의 GPU device를 잃었으면 복구 상태에 한 번 알린다. 그러면 그릴 일이 없던 창도 깨어나
    /// 새 device로 다시 그린다.
    fn note_device_loss(&mut self, now: std::time::Instant);
    /// 창 스레드 밖의 획득이 끝났으면 그 결과를 복구 상태에 알린다. 지금 그릴 수 있게 됐으면 `true`다.
    fn collect_acquire(&mut self) -> bool;
}

/// 보조 창 프레임을 present한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiPresent {
    Shown,
    /// 보이지 않았다(표면 대기, 가려짐, 획득 실패). 창은 다시 그릴 dirty를 남기고, 다음 시도
    /// 시각은 표면의 복구 상태가 정한다.
    Missed,
}

/// Per-View OS/GPU resource owner, composed with common display values.
pub struct ViewBase<G> {
    pub gpu: G,
    pub winit: Arc<winit::window::Window>,
    pub state: ViewState,
}

impl<G> ViewBase<G> {
    pub fn new(gpu: G, winit: Arc<winit::window::Window>) -> Self {
        Self {
            gpu,
            winit,
            state: Default::default(),
        }
    }

    /// 사용자 입력에 따른 redraw 요청. 창 View를 빌리지 않고 이 상태만 가진 경로가 쓴다.
    pub fn mark_dirty(&mut self) {
        self.mark_dirty_from(RepaintSource::Interactive);
    }

    /// 요청 원인에 따라 redraw를 미루되 dirty는 즉시 설정한다.
    /// 미룬 시각은 about_to_wait에서 WaitUntil로 예약한다.
    pub fn mark_dirty_from(&mut self, source: RepaintSource) {
        self.state.mark_dirty_from(&self.winit, source);
    }

    /// 보이는 surface의 출력을 반영한 뒤 부른다. `block`은 출력 처리 뒤의 DEC 2026 블록 세대이고,
    /// `source`는 그 출력의 유발원(`TerminalOutput` 또는 입력 에코면 `InputEcho`)이다.
    pub fn mark_block_output(
        &mut self,
        surface_id: u32,
        block: Option<u64>,
        source: RepaintSource,
    ) {
        self.state
            .mark_block_output(&self.winit, surface_id, block, source);
    }

    /// Main surface attempts consume dirty without recording a successful present.
    pub fn begin_surface_frame(&mut self) {
        self.state.begin_surface_frame();
    }

    pub fn surface_presented(&mut self) {
        self.state.surface_presented(&self.winit);
    }

    /// 프레임을 그릴 때 dirty 해제와 다시 그리기 시간 기준 갱신을 함께 처리한다.
    /// 프레임 귀속은 [`Self::finish_egui_frame`]이 present에 성공한 뒤에 한다.
    pub fn begin_frame(&mut self) {
        self.state.begin_frame();
    }
}

impl<G: WindowRenderer> ViewBase<G> {
    /// 표면을 얻지 못한 시도를 남긴다. 이 프레임을 다시 그리도록 dirty를 둔다.
    pub fn surface_missed(&mut self) {
        self.state.surface_missed();
    }

    /// 창이 보인다는 사건이 왔다. 표면의 가림 대기를 열었으면 남겨 둔 프레임을 그린다.
    pub fn surface_visible(&mut self) {
        if self.gpu.surface_recovery_mut().visible() {
            self.winit.request_redraw();
        }
    }

    /// 창 사건 하나가 도착했다. 그 사건이 표면 대기를 열면([`open_surface_wait`]) 남겨 둔 프레임을
    /// 그린다.
    pub fn surface_visible_on(&mut self, event: &winit::event::WindowEvent) {
        if open_surface_wait(self.gpu.surface_recovery_mut(), event) {
            self.winit.request_redraw();
        }
    }

    /// 지금 프레임을 그려도 되는가. 표면의 복구 상태가 아직 시도하지 말라고 하거나, 입력이 섞인
    /// 미룬 프레임의 시각이 오지 않았으면(이미 발행된 redraw라도) 그리지 않는다. dirty는 그대로
    /// 남는다.
    pub fn ready_to_draw(&self) -> bool {
        let now = std::time::Instant::now();
        self.gpu.surface_recovery().ready(now) && !self.state.repaint.holds_mixed_frame(now)
    }

    /// 미룬 redraw, 동기화 보류 마감, 표면의 다음 시도 시각을 처리하고 다음으로 깨울 시각을
    /// 돌려준다. 표면 시각이 오면 남겨 둔 프레임을 그린다.
    pub fn drive_deferred(&mut self, now: std::time::Instant) -> Option<std::time::Instant> {
        // 끝난 획득을 먼저 거둔다. 획득하는 동안에는 device 분실을 알리지 않는다.
        let acquired = self.gpu.collect_acquire();
        self.gpu.note_device_loss(now);
        if self.gpu.surface_recovery_mut().take_wake(now) || acquired {
            self.state.dirty = true;
            self.winit.request_redraw();
        }
        let surface = self.gpu.surface_recovery().next_wake();
        let deferred = self.state.drive_deferred(&self.winit, now);
        match (surface, deferred) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// 보조 창의 egui 프레임을 present하고 그 결과를 상태에 넘긴다([`ViewState::finish_ui_frame`]).
    pub fn finish_egui_frame(&mut self, full_output: G::Output) {
        let presented = self.gpu.present_ui(&self.winit, full_output);
        self.state.finish_ui_frame(presented);
    }
}

/// 이 사건이 오면 창이 보이거나 사용자가 창을 쓰고 있다. 가림 대기를 연다(가림 해제, 포커스 획득,
/// 크기 변경, 키, 마우스, 휠, IME).
pub fn opens_surface_wait(event: &winit::event::WindowEvent) -> bool {
    use winit::event::WindowEvent;
    matches!(
        event,
        WindowEvent::Occluded(false)
            | WindowEvent::Focused(true)
            | WindowEvent::Resized(_)
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::CursorMoved { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::Ime(_)
    )
}

/// 창 사건 하나를 표면의 복구 상태에 알린다. 창이 보이거나 사용자가 창을 쓰는 사건은 가림 대기를,
/// 0이 아닌 크기 변경은 크기 0 대기를 연다. 대기를 열었으면 `true`다. 호출자는 그때 다시 그린다.
pub fn open_surface_wait(
    recovery: &mut crate::surface_recovery::SurfaceRecovery,
    event: &winit::event::WindowEvent,
) -> bool {
    let sized = match event {
        winit::event::WindowEvent::Resized(size) => recovery.sized(size.width, size.height),
        _ => false,
    };
    let shown = opens_surface_wait(event) && recovery.visible();
    sized || shown
}

/// winit이 이 창의 가림 해제(`WindowEvent::Occluded(false)`)를 보내는가. 고정한 winit 0.30은
/// macOS(`platform_impl/macos/window_delegate.rs`)와 X11(`platform_impl/linux/x11/event_processor.rs`)에서
/// 보내고, Windows·Wayland에서는 보내지 않는다(`WindowEvent::Occluded` 문서).
pub fn occlusion_events_arrive(window: &winit::window::Window) -> bool {
    #[cfg(target_os = "macos")]
    {
        // macOS는 창 종류와 관계없이 보내므로 창을 볼 필요가 없다.
        let _ = window;
        true
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
        matches!(
            window.window_handle().map(|handle| handle.as_raw()),
            Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
        )
    }
    #[cfg(not(unix))]
    {
        // Windows는 창 종류와 관계없이 보내지 않으므로 창을 볼 필요가 없다.
        let _ = window;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::WindowEvent;

    /// 가려진 창은 다시 보이거나 사용자가 쓰면 다시 그린다. 그 밖의 사건과 가려짐·포커스 상실은
    /// 가림 대기를 열지 않는다.
    #[test]
    fn showing_and_user_input_open_an_occlusion_wait() {
        let device_id = winit::event::DeviceId::dummy();
        let opening = [
            WindowEvent::Occluded(false),
            WindowEvent::Focused(true),
            WindowEvent::Resized(winit::dpi::PhysicalSize::new(800, 600)),
            WindowEvent::MouseInput {
                device_id,
                state: winit::event::ElementState::Pressed,
                button: winit::event::MouseButton::Left,
            },
            WindowEvent::CursorMoved {
                device_id,
                position: winit::dpi::PhysicalPosition::new(1.0, 1.0),
            },
            WindowEvent::MouseWheel {
                device_id,
                delta: winit::event::MouseScrollDelta::LineDelta(0.0, 1.0),
                phase: winit::event::TouchPhase::Moved,
            },
            WindowEvent::Ime(winit::event::Ime::Commit("한".into())),
        ];
        for event in &opening {
            assert!(opens_surface_wait(event), "{event:?}");
        }
        for event in [
            WindowEvent::Occluded(true),
            WindowEvent::Focused(false),
            WindowEvent::RedrawRequested,
            WindowEvent::CloseRequested,
        ] {
            assert!(!opens_surface_wait(&event), "{event:?}");
        }
    }
}

use std::sync::Arc;

use crate::gpu::GpuState;

/// Per-View OS/GPU resource owner, composed with common display values.
pub struct ViewBase {
    pub gpu: GpuState,
    pub winit: Arc<winit::window::Window>,
    pub(crate) state: crate::view::state::ViewState,
}

impl ViewBase {
    pub fn new(gpu: GpuState, winit: Arc<winit::window::Window>) -> Self {
        Self {
            gpu,
            winit,
            state: Default::default(),
        }
    }

    /// 사용자 입력에 따른 redraw 요청. 창 View를 빌리지 않고 이 상태만 가진 경로가 쓴다.
    pub fn mark_dirty(&mut self) {
        self.mark_dirty_from(crate::view::RepaintSource::Interactive);
    }

    /// 요청 원인에 따라 redraw를 미루되 dirty는 즉시 설정한다.
    /// 미룬 시각은 about_to_wait에서 WaitUntil로 예약한다.
    pub fn mark_dirty_from(&mut self, source: crate::view::RepaintSource) {
        self.state.mark_dirty_from(&self.winit, source);
    }

    /// 보이는 surface의 출력을 반영한 뒤 부른다. `block`은 출력 처리 뒤의 DEC 2026 블록 세대이고,
    /// `source`는 그 출력의 유발원(`TerminalOutput` 또는 입력 에코면 `InputEcho`)이다.
    pub(crate) fn mark_block_output(
        &mut self,
        surface_id: u32,
        block: Option<u64>,
        source: crate::view::RepaintSource,
    ) {
        self.state
            .mark_block_output(&self.winit, surface_id, block, source);
    }

    /// 미룬 redraw와 동기화 보류 마감을 처리하고 다음으로 깨울 시각을 돌려준다.
    pub(crate) fn drive_deferred(&mut self, now: std::time::Instant) -> Option<std::time::Instant> {
        self.state.drive_deferred(&self.winit, now)
    }

    /// Main surface attempts consume dirty without recording a successful present.
    pub(crate) fn begin_surface_frame(&mut self) {
        self.state.begin_surface_frame();
    }

    pub(crate) fn surface_presented(&mut self) {
        self.state.surface_presented(&self.winit);
    }

    pub(crate) fn surface_failed(&mut self, error: &wgpu::SurfaceError) {
        if self.state.surface_failed() {
            let message = format!("surface error: {error}; delayed retry scheduled");
            tracing::warn!("{message}");
            crate::crash_report::record_error(&message);
        }
    }

    /// 지금 프레임을 그려도 되는가. surface 재시도 대기 중이거나, 입력이 섞인 미룬 프레임의
    /// 시각이 오지 않았으면(이미 발행된 redraw라도) 그리지 않는다. dirty는 그대로 남는다.
    pub(crate) fn ready_to_draw(&self) -> bool {
        self.state.ready_to_draw()
    }

    /// 프레임을 그릴 때 dirty 해제와 다시 그리기 시간 기준 갱신을 함께 처리한다.
    /// 프레임 귀속은 [`Self::finish_egui_frame`]이 present에 성공한 뒤에 한다.
    pub fn begin_frame(&mut self) {
        self.state.begin_frame();
    }

    /// 보조 창의 egui 프레임을 present하고, 성공했을 때만 그 프레임을 유발원에 귀속한다.
    pub(crate) fn finish_egui_frame(&mut self, full_output: egui::FullOutput) {
        if self.gpu.finish_egui_frame(&self.winit, full_output) {
            self.state.repaint.note_presented(std::time::Instant::now());
        }
    }
}

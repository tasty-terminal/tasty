use crate::{repaint::RepaintSource, state::ViewState};
use winit::window::Window;

impl ViewState {
    /// 요청 원인에 따라 redraw를 미루되 dirty는 즉시 설정한다.
    /// 미룬 시각은 about_to_wait에서 WaitUntil로 예약한다.
    pub fn mark_dirty_from(&mut self, window: &Window, source: RepaintSource) {
        self.dirty = true;
        self.admit_redraw(window, source, None, std::time::Instant::now());
    }

    /// 보이는 surface의 출력을 반영한 뒤 부른다. `block`은 출력 처리 뒤의 DEC 2026 블록 세대이고,
    /// `source`는 그 출력의 유발원(`TerminalOutput` 또는 입력 에코면 `InputEcho`)이다.
    pub fn mark_block_output(
        &mut self,
        window: &Window,
        surface_id: u32,
        block: Option<u64>,
        source: RepaintSource,
    ) {
        if let Some(block) = block {
            self.sync_hold.enter_block(surface_id, block);
        }
        self.mark_surface_output(window, surface_id, block.is_some(), source);
    }

    /// 보이는 surface의 출력을 반영한 뒤 부른다. DEC 2026 블록 안이면 `source`와 관계없이
    /// dirty만 세우고 redraw는 블록 종료나 보류 마감에서 요청한다.
    fn mark_surface_output(
        &mut self,
        window: &Window,
        surface_id: u32,
        synchronized: bool,
        source: RepaintSource,
    ) {
        self.dirty = true;
        let now = std::time::Instant::now();
        if self.sync_hold.hold_output(surface_id, synchronized, now) {
            // 보류한 출력도 다음 present에 귀속한다. 그 프레임이 보류 중인 grid를 그린다.
            self.repaint.note_held(source);
        } else {
            self.admit_redraw(window, source, Some(surface_id), now);
        }
    }

    fn admit_redraw(
        &mut self,
        window: &Window,
        source: RepaintSource,
        surface_id: Option<u32>,
        now: std::time::Instant,
    ) {
        if self.repaint.admit(source, now, window) {
            window.request_redraw();
        } else {
            self.sync_hold.note_deferred(surface_id);
        }
    }

    /// 미룬 redraw와 동기화 보류 마감을 처리하고 다음으로 깨울 시각을 돌려준다.
    pub fn drive_deferred(
        &mut self,
        window: &Window,
        now: std::time::Instant,
    ) -> Option<std::time::Instant> {
        for sid in self.sync_hold.take_expired(now) {
            self.dirty = true;
            self.admit_redraw(window, RepaintSource::TerminalOutput, Some(sid), now);
        }
        if self.repaint.take_due(now) && self.sync_hold.admit_due() {
            window.request_redraw();
        }
        match (
            self.repaint.deferred_deadline(),
            self.sync_hold.next_deadline(),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Main surface attempts consume dirty without recording a successful present.
    pub fn begin_surface_frame(&mut self) {
        self.dirty = false;
    }

    pub fn surface_presented(&mut self, window: &Window) {
        tracing::debug!(target: "tasty::gpu::surface", phase = "main_present", window_id = u64::from(window.id()));
        self.repaint.note_present(std::time::Instant::now());
        self.sync_hold.note_present();
    }

    pub fn surface_failed(&mut self) -> bool {
        self.dirty = true;
        self.sync_hold.note_deferred(None);
        self.repaint.surface_failed(std::time::Instant::now())
    }

    /// 지금 프레임을 그려도 되는가. surface 재시도 대기 중이거나, 입력이 섞인 미룬 프레임의
    /// 시각이 오지 않았으면(이미 발행된 redraw라도) 그리지 않는다. dirty는 그대로 남는다.
    pub fn ready_to_draw(&self) -> bool {
        let now = std::time::Instant::now();
        self.repaint.surface_ready(now) && !self.repaint.holds_mixed_frame(now)
    }

    /// 프레임을 그릴 때 dirty 해제와 다시 그리기 시간 기준 갱신을 함께 처리한다.
    /// 프레임 귀속은 ViewBase::finish_egui_frame이 present에 성공한 뒤에 한다.
    pub fn begin_frame(&mut self) {
        self.dirty = false;
        self.repaint.note_frame_start(std::time::Instant::now());
        self.sync_hold.note_present();
    }
}

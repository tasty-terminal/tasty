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

    /// 표면을 얻지 못한 시도. 이 프레임을 다시 그리도록 dirty를 남긴다. 다음 시도 시각은 창
    /// 표면의 복구 상태가 정하고 [`crate::window::ViewBase::drive_deferred`]가 그때 깨운다.
    pub fn surface_missed(&mut self) {
        self.dirty = true;
        self.sync_hold.note_deferred(None);
    }

    /// 보조 창 프레임의 present 결과. 보인 프레임만 유발원에 귀속하고, 보이지 않았으면 다시 그릴
    /// dirty를 남긴다.
    pub fn finish_ui_frame(&mut self, presented: crate::window::UiPresent) {
        match presented {
            crate::window::UiPresent::Shown => {
                self.repaint.note_presented(std::time::Instant::now())
            }
            crate::window::UiPresent::Missed => self.surface_missed(),
        }
    }

    /// 프레임을 그릴 때 dirty 해제와 다시 그리기 시간 기준 갱신을 함께 처리한다.
    /// 프레임 귀속은 ViewBase::finish_egui_frame이 present에 성공한 뒤에 한다.
    pub fn begin_frame(&mut self) {
        self.dirty = false;
        self.repaint.note_frame_start(std::time::Instant::now());
        self.sync_hold.note_present();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::UiPresent;

    /// 보이지 않은 보조 창 프레임은 다시 그릴 dirty를 남기고, 보인 프레임은 dirty를 남기지 않는다.
    #[test]
    fn a_missed_frame_stays_dirty_and_a_shown_one_does_not() {
        let mut state = ViewState::default();
        state.dirty = true;
        state.begin_frame();
        state.finish_ui_frame(UiPresent::Missed);
        assert!(state.dirty);
        state.begin_frame();
        state.finish_ui_frame(UiPresent::Shown);
        assert!(!state.dirty);
    }
}

//! workflow 표시 색의 수기 접근자. design 의 workflow 상태·block·주기·러너 채움은 accent 를 surface-raised 나
//! bg-panel 에 섞는 color-mix 식이라 생성기가 건너뛴다. 디자인 JSON의 해당 식이 바뀌면 함께
//! 갱신해야 한다. 채움과 transparent와 섞는 테두리 모두 반투명 강조색에서도 정본 color-mix의 알파 규칙을
//! 따르도록 `mix_srgb_premultiplied`로 섞는다(테두리는 강조색 알파에 비율을 곱한다).
//! block 채움은 바탕이라 파생 잉크의 대비 맞춤을 받지 않는다. 잉크 접근자 대신 그 정본 함수를 섞는다.
//! 잉크가 color-mix 식(Latte raised·strong)이면 정본처럼 반올림 전 값을 섞어 마지막에 한 번 반올림한다.

use crate::color::HexColor;
use crate::state_ink::CSS_TRANSPARENT;
use crate::theme::{Theme, mix_srgb_premultiplied};
use crate::unrounded_mix::UnroundedMix;

/// block 채움 `color-mix(잉크 55%, surface-raised)`의 잉크 비율(%).
const BLOCK_INK_PERCENT: u8 = 55;

impl Theme {
    /// block 채움: 반올림 전 잉크 55% + surface-raised.
    #[inline]
    fn block_fill(&self, ink: UnroundedMix) -> HexColor {
        ink.mix(BLOCK_INK_PERCENT, self.surface_raised().into())
            .round()
    }

    /// `component.workflow-status-running-bg` = accent-primary 16% + surface-raised.
    #[inline]
    pub fn workflow_status_running_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_primary(), 16, self.surface_raised())
    }

    /// `component.workflow-status-failed-bg` = accent-danger 12% + surface-raised.
    #[inline]
    pub fn workflow_status_failed_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_danger(), 12, self.surface_raised())
    }

    /// `component.workflow-status-unknown-bg` = accent-warning 10% + surface-raised.
    #[inline]
    pub fn workflow_status_unknown_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_warning(), 10, self.surface_raised())
    }

    /// `component.workflow-status-partially-failed-bg` = accent-attention 12% + surface-raised.
    #[inline]
    pub fn workflow_status_partially_failed_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_attention(), 12, self.surface_raised())
    }

    /// `component.workflow-phase-awaiting-bg` = attention-needs-input 12% + surface-raised.
    #[inline]
    pub fn workflow_phase_awaiting_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.attention_needs_input(), 12, self.surface_raised())
    }

    /// `component.workflow-cycle-bg` = accent-warning 14% + bg-panel.
    #[inline]
    pub fn workflow_cycle_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_warning(), 14, self.bg_panel())
    }

    /// `component.workflow-cycle-border` = accent-warning 45% + transparent.
    #[inline]
    pub fn workflow_cycle_border(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_warning(), 45, CSS_TRANSPARENT)
    }

    /// `component.workflow-runner-crashed-bg` = accent-danger 12% + surface-raised.
    #[inline]
    pub fn workflow_runner_crashed_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_danger(), 12, self.surface_raised())
    }

    /// `component.workflow-runner-crashed-border` = accent-danger 45% + transparent.
    #[inline]
    pub fn workflow_runner_crashed_border(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_danger(), 45, CSS_TRANSPARENT)
    }

    /// `component.workflow-runner-stalled-bg` = accent-warning 10% + surface-raised.
    #[inline]
    pub fn workflow_runner_stalled_bg(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_warning(), 10, self.surface_raised())
    }

    /// `component.workflow-runner-stalled-border` = accent-warning 45% + transparent.
    #[inline]
    pub fn workflow_runner_stalled_border(&self) -> HexColor {
        mix_srgb_premultiplied(self.accent_warning(), 45, CSS_TRANSPARENT)
    }

    /// `component.workflow-status-waiting-block-bg` = glyph-dim-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_waiting_block_bg(&self) -> HexColor {
        self.block_fill(self.glyph_dim_raised_canonical().into())
    }

    /// `component.workflow-status-ready-block-bg` = accent-info-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_ready_block_bg(&self) -> HexColor {
        self.block_fill(self.accent_info_raised_unrounded())
    }

    /// `component.workflow-status-running-block-bg` = accent-primary-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_running_block_bg(&self) -> HexColor {
        self.block_fill(self.accent_primary_raised_unrounded())
    }

    /// `component.workflow-status-succeeded-block-bg` = accent-success-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_succeeded_block_bg(&self) -> HexColor {
        self.block_fill(self.accent_success_ink_unrounded())
    }

    /// `component.workflow-status-failed-block-bg` = accent-danger-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_failed_block_bg(&self) -> HexColor {
        self.block_fill(self.accent_danger_raised_unrounded())
    }

    /// `component.workflow-status-cancelled-block-bg` = glyph-dim-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_cancelled_block_bg(&self) -> HexColor {
        self.block_fill(self.glyph_dim_raised_canonical().into())
    }

    /// `component.workflow-status-skipped-block-bg` = glyph-dim-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_skipped_block_bg(&self) -> HexColor {
        self.block_fill(self.glyph_dim_raised_canonical().into())
    }

    /// `component.workflow-status-unknown-block-bg` = accent-warning-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_unknown_block_bg(&self) -> HexColor {
        self.block_fill(self.accent_warning_raised_unrounded())
    }

    /// `component.workflow-status-partially-failed-block-bg` = accent-attention-raised 55% + surface-raised.
    #[inline]
    pub fn workflow_status_partially_failed_block_bg(&self) -> HexColor {
        self.block_fill(self.accent_attention_raised_unrounded())
    }

    /// `component.workflow-phase-awaiting-block-bg` = accent-warning-strong 55% + surface-raised.
    #[inline]
    pub fn workflow_phase_awaiting_block_bg(&self) -> HexColor {
        self.block_fill(self.accent_warning_strong_unrounded())
    }
}

#[cfg(test)]
mod tests {
    use crate::state_ink::CSS_TRANSPARENT;
    use crate::theme::mix_srgb_premultiplied;

    /// 투명한 앞 색만 100% 섞으면 섞은 알파가 0이라, 불투명한 뒤 색이 아니라 투명 검정이다.
    #[test]
    fn a_full_ratio_of_a_clear_color_is_transparent_black() {
        let clear = crate::hex!("#89dceb00");
        let ground = crate::hex!("#313244");
        assert_eq!(mix_srgb_premultiplied(clear, 100, ground), CSS_TRANSPARENT);
        assert_eq!(mix_srgb_premultiplied(clear, 100, ground).a(), 0);
    }
}

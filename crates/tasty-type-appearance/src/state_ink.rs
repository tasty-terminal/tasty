//! 채움이 정해진 자리의 글자·글리프 역할과, 생성기가 만들지 못하는 semantic 역할.
//! Mocha·Latte 값이 서로 다른 색 조합이나 color-mix라 Theme 필드 하나로 대응되지 않는다.
//! `-raised`는 raised와 그 아래 바탕, `-strong`은 hover·press와 불투명 틴트까지,
//! `-on-active`는 선택 행과 그 hover·press에서 등급을 유지한다.

use crate::color::HexColor;
use crate::theme::{
    TINT_BORDER_ALPHA, TINT_FILL_ALPHA, Theme, mix_srgb_premultiplied, whole_percent,
};
use crate::unrounded_mix::UnroundedMix;

/// color-mix가 섞는 DTCG `primitive.color-black`.
pub(crate) const BLACK: HexColor = crate::hex!("#000000");
/// color-mix가 섞는 DTCG `primitive.color-white`.
pub(crate) const WHITE: HexColor = crate::hex!("#ffffff");
/// CSS color-mix 결과 알파가 0일 때의 값(투명 검정). 정본 식의 `transparent`와 같다.
pub(crate) const CSS_TRANSPARENT: HexColor = crate::hex!("#00000000");

/// Latte `semantic.search-match-active-selected-bg`의 노랑 비율(%). `color-mix(yellow 80%, transparent)`.
pub(crate) const SEARCH_MATCH_ACTIVE_SELECTED_LATTE_PERCENT: u8 = 80;

impl Theme {
    #[inline]
    fn band(&self, mocha: HexColor, latte: HexColor) -> HexColor {
        if self.is_light { latte } else { mocha }
    }

    /// Mocha는 `accent`, Latte는 `color-mix(accent percent%, ground)`인 잉크의 반올림 전 값. 이 잉크를 다시
    /// 섞는 식(workflow block 채움)은 이 값을 섞고, 잉크 자신은 이 값을 반올림한다.
    pub(crate) fn latte_mixed_ink(
        &self,
        accent: HexColor,
        percent: u8,
        ground: HexColor,
    ) -> UnroundedMix {
        if self.is_light {
            UnroundedMix::from(accent).mix(percent, ground.into())
        } else {
            accent.into()
        }
    }

    /// surface-raised 위 채움. Latte는 neutral-200으로 바꿔 n1100 글자의 대비를 확보한다.
    #[inline]
    pub fn surface_on_raised(&self) -> HexColor {
        if self.is_light {
            self.base
        } else {
            self.surface_hover()
        }
    }

    /// surface-active 행의 모든 글자. 어떤 채움도 세 글자 단계를 함께 통과시키지 못해 하나로 합친다.
    #[inline]
    pub(crate) fn text_on_active_canonical(&self) -> HexColor {
        self.band(
            self.text_primary(),
            mix_srgb_premultiplied(self.text_primary(), 70, BLACK),
        )
    }

    /// surface-active 행의 강조 글리프.
    #[inline]
    pub(crate) fn accent_primary_on_active_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.accent_primary(), 65, WHITE),
            mix_srgb_premultiplied(self.accent_primary(), 65, BLACK),
        )
    }

    /// raised 바탕 위 경고 글자. 채움과 테두리는 accent-warning을 유지한다.
    #[inline]
    pub(crate) fn accent_warning_raised_canonical(&self) -> HexColor {
        self.accent_warning_raised_unrounded().round()
    }

    /// `semantic.accent-warning-raised`의 반올림 전 값.
    #[inline]
    pub(crate) fn accent_warning_raised_unrounded(&self) -> UnroundedMix {
        self.latte_mixed_ink(self.accent_warning(), 50, BLACK)
    }

    /// raised 바탕 위 주의 글자. 채움과 테두리는 accent-attention을 유지한다.
    #[inline]
    pub(crate) fn accent_attention_raised_canonical(&self) -> HexColor {
        self.accent_attention_raised_unrounded().round()
    }

    /// `semantic.accent-attention-raised`의 반올림 전 값.
    #[inline]
    pub(crate) fn accent_attention_raised_unrounded(&self) -> UnroundedMix {
        self.latte_mixed_ink(self.accent_attention(), 55, BLACK)
    }

    /// raised 바탕 위 안내 글자. 채움과 테두리는 accent-info를 유지한다.
    #[inline]
    pub(crate) fn accent_info_raised_canonical(&self) -> HexColor {
        self.accent_info_raised_unrounded().round()
    }

    /// `semantic.accent-info-raised`의 반올림 전 값.
    #[inline]
    pub(crate) fn accent_info_raised_unrounded(&self) -> UnroundedMix {
        self.latte_mixed_ink(self.accent_info(), 55, BLACK)
    }

    /// 약한 글자. Latte는 neutral-900이 bg-app 위에서 4.5:1에 못 미쳐 neutral-1000으로 올린다.
    #[inline]
    pub(crate) fn text_muted_canonical(&self) -> HexColor {
        if self.is_light {
            self.subtext1
        } else {
            self.subtext0
        }
    }

    /// surface-active 행의 경고 글리프. `semantic.accent-warning-on-active`.
    #[inline]
    pub(crate) fn accent_warning_on_active_canonical(&self) -> HexColor {
        self.band(
            self.accent_warning(),
            mix_srgb_premultiplied(self.accent_warning(), 45, BLACK),
        )
    }

    /// surface-active 행의 성공 글리프. `semantic.accent-success-on-active`.
    #[inline]
    pub(crate) fn accent_success_on_active_canonical(&self) -> HexColor {
        self.band(
            self.accent_success(),
            mix_srgb_premultiplied(self.accent_success(), 55, BLACK),
        )
    }

    /// surface-active 행의 위험 글리프. `semantic.accent-danger-on-active`.
    #[inline]
    pub(crate) fn accent_danger_on_active_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.accent_danger(), 60, WHITE),
            mix_srgb_premultiplied(self.accent_danger(), 70, BLACK),
        )
    }

    /// surface-active 행의 agent·plugin 글리프. `semantic.accent-agent-on-active`.
    #[inline]
    pub(crate) fn accent_agent_on_active_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.accent_agent(), 70, WHITE),
            mix_srgb_premultiplied(self.accent_agent(), 70, BLACK),
        )
    }

    /// surface-active 행의 원격 글리프. `semantic.accent-remote-on-active`.
    #[inline]
    pub fn accent_remote_on_active(&self) -> HexColor {
        self.accent_info_on_active()
    }

    /// raised 바탕 위 attached 글자. 고리는 accent-attached를 유지한다.
    #[inline]
    pub(crate) fn accent_attached_raised_canonical(&self) -> HexColor {
        self.band(
            self.border_attached(),
            mix_srgb_premultiplied(self.border_attached(), 55, BLACK),
        )
    }

    /// surface-active 행의 attached 고리. `semantic.accent-attached-on-active`.
    #[inline]
    pub(crate) fn accent_attached_on_active_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.border_attached(), 85, WHITE),
            mix_srgb_premultiplied(self.border_attached(), 50, BLACK),
        )
    }

    /// 입력 컨트롤의 채움. `semantic.surface-field`.
    #[inline]
    pub fn surface_field(&self) -> HexColor {
        self.band(self.surface_raised(), self.base)
    }

    /// 빈 컨트롤을 알아보게 하는 테두리. `semantic.border-control`.
    #[inline]
    pub(crate) fn border_control_canonical(&self) -> HexColor {
        self.band(
            self.overlay0,
            mix_srgb_premultiplied(self.overlay2, 85, self.text),
        )
    }

    /// raised 위 컨트롤 테두리. `semantic.border-control-raised`.
    #[inline]
    pub(crate) fn border_control_raised_canonical(&self) -> HexColor {
        self.band(self.overlay1, self.subtext0)
    }

    /// 꺼진 스위치의 손잡이. `semantic.control-thumb`.
    #[inline]
    pub(crate) fn control_thumb_canonical(&self) -> HexColor {
        self.band(self.text, WHITE)
    }

    /// raised 위 꺼진 스위치의 손잡이. `semantic.control-thumb-raised`.
    /// 고정색도 보정 대상이다(page `RULES.md` §11).
    #[inline]
    pub(crate) fn control_thumb_raised_canonical(&self) -> HexColor {
        WHITE
    }

    /// 꺼진 스위치 트랙. `component.switch-track-bg` → `semantic.border-control`.
    /// 트랙은 손잡이의 바탕이라 보정 전 정본 값으로 칠한다(page `RULES.md` §11 Order).
    #[inline]
    pub fn switch_track_bg(&self) -> HexColor {
        self.border_control_canonical()
    }

    /// raised 위 꺼진 스위치 트랙. `component.switch-track-raised-bg` → `semantic.border-control-raised`.
    /// 바탕이라 보정 전 정본 값으로 칠한다.
    #[inline]
    pub fn switch_track_raised_bg(&self) -> HexColor {
        self.border_control_raised_canonical()
    }

    /// 스크롤바 손잡이. `semantic.scrollbar-thumb`.
    #[inline]
    pub fn scrollbar_thumb(&self) -> HexColor {
        self.border_control()
    }

    /// raised 위 스크롤바 손잡이. `semantic.scrollbar-thumb-raised`.
    #[inline]
    pub fn scrollbar_thumb_raised(&self) -> HexColor {
        self.border_control_raised()
    }

    /// 포인터가 올라간 스크롤바 손잡이. `semantic.scrollbar-thumb-hover`.
    #[inline]
    pub fn scrollbar_thumb_hover(&self) -> HexColor {
        self.text_muted_raised()
    }

    /// 선택 행의 hover·press 글자. `semantic.text-on-active-hover`.
    #[inline]
    pub(crate) fn text_on_active_hover_canonical(&self) -> HexColor {
        self.band(WHITE, mix_srgb_premultiplied(self.text, 60, BLACK))
    }

    /// 한발 물러난 글자. `semantic.text-quiet`.
    #[inline]
    pub(crate) fn text_quiet_canonical(&self) -> HexColor {
        self.band(self.overlay1, self.subtext1)
    }

    /// 물러나는 글리프. `semantic.glyph-dim`.
    #[inline]
    pub(crate) fn glyph_dim_canonical(&self) -> HexColor {
        self.band(self.overlay0, self.subtext0)
    }

    /// raised 위 물러나는 글리프. `semantic.glyph-dim-raised`.
    #[inline]
    pub(crate) fn glyph_dim_raised_canonical(&self) -> HexColor {
        self.band(self.overlay1, self.subtext0)
    }

    /// 유휴 상태 점. `semantic.status-idle`.
    #[inline]
    pub(crate) fn status_idle_canonical(&self) -> HexColor {
        self.band(self.overlay0, self.subtext0)
    }

    /// `semantic.accent-primary-raised`.
    #[inline]
    pub(crate) fn accent_primary_raised_canonical(&self) -> HexColor {
        self.accent_primary_raised_unrounded().round()
    }

    /// `semantic.accent-primary-raised`의 반올림 전 값.
    #[inline]
    pub(crate) fn accent_primary_raised_unrounded(&self) -> UnroundedMix {
        self.latte_mixed_ink(self.accent_primary(), 70, BLACK)
    }

    /// `semantic.accent-agent-raised`.
    #[inline]
    pub(crate) fn accent_agent_raised_canonical(&self) -> HexColor {
        self.band(
            self.accent_agent(),
            mix_srgb_premultiplied(self.accent_agent(), 80, BLACK),
        )
    }

    /// `semantic.accent-success-raised`.
    #[inline]
    pub fn accent_success_raised(&self) -> HexColor {
        self.accent_success_ink()
    }

    /// `semantic.accent-remote-raised`.
    #[inline]
    pub fn accent_remote_raised(&self) -> HexColor {
        self.accent_info_raised()
    }

    /// `semantic.accent-move-raised`.
    #[inline]
    pub(crate) fn accent_move_raised_canonical(&self) -> HexColor {
        self.band(
            self.accent_move(),
            mix_srgb_premultiplied(self.accent_move(), 55, BLACK),
        )
    }

    /// `semantic.accent-route-raised`.
    #[inline]
    pub fn accent_route_raised(&self) -> HexColor {
        self.accent_attached_raised()
    }

    /// `semantic.accent-primary-strong`.
    #[inline]
    pub(crate) fn accent_primary_strong_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.accent_primary(), 85, WHITE),
            mix_srgb_premultiplied(self.accent_primary(), 65, BLACK),
        )
    }

    /// `semantic.accent-info-strong`.
    #[inline]
    pub(crate) fn accent_info_strong_canonical(&self) -> HexColor {
        self.band(
            self.accent_info(),
            mix_srgb_premultiplied(self.accent_info(), 45, BLACK),
        )
    }

    /// `semantic.accent-success-strong`.
    #[inline]
    pub(crate) fn accent_success_strong_canonical(&self) -> HexColor {
        self.band(
            self.accent_success(),
            mix_srgb_premultiplied(self.accent_success(), 50, BLACK),
        )
    }

    /// `semantic.accent-warning-strong`.
    #[inline]
    pub(crate) fn accent_warning_strong_canonical(&self) -> HexColor {
        self.accent_warning_strong_unrounded().round()
    }

    /// `semantic.accent-warning-strong`의 반올림 전 값.
    #[inline]
    pub(crate) fn accent_warning_strong_unrounded(&self) -> UnroundedMix {
        self.latte_mixed_ink(self.accent_warning(), 45, BLACK)
    }

    /// `semantic.accent-attention-strong`.
    #[inline]
    pub(crate) fn accent_attention_strong_canonical(&self) -> HexColor {
        self.band(
            self.accent_attention(),
            mix_srgb_premultiplied(self.accent_attention(), 45, BLACK),
        )
    }

    /// `semantic.accent-danger-strong`.
    #[inline]
    pub(crate) fn accent_danger_strong_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.accent_danger(), 75, WHITE),
            mix_srgb_premultiplied(self.accent_danger(), 70, BLACK),
        )
    }

    /// `semantic.accent-agent-strong`.
    #[inline]
    pub(crate) fn accent_agent_strong_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.accent_agent(), 90, WHITE),
            mix_srgb_premultiplied(self.accent_agent(), 65, BLACK),
        )
    }

    /// `semantic.accent-attached-strong`.
    #[inline]
    pub(crate) fn accent_attached_strong_canonical(&self) -> HexColor {
        self.band(
            self.border_attached(),
            mix_srgb_premultiplied(self.border_attached(), 50, BLACK),
        )
    }

    /// `semantic.accent-remote-strong`.
    #[inline]
    pub fn accent_remote_strong(&self) -> HexColor {
        self.accent_info_strong()
    }

    /// `semantic.accent-info-on-active`.
    #[inline]
    pub(crate) fn accent_info_on_active_canonical(&self) -> HexColor {
        self.band(
            self.accent_info(),
            mix_srgb_premultiplied(self.accent_info(), 50, BLACK),
        )
    }

    /// `semantic.accent-attention-on-active`.
    #[inline]
    pub(crate) fn accent_attention_on_active_canonical(&self) -> HexColor {
        self.band(
            mix_srgb_premultiplied(self.accent_attention(), 85, WHITE),
            mix_srgb_premultiplied(self.accent_attention(), 50, BLACK),
        )
    }

    /// `semantic.accent-move-on-active`.
    #[inline]
    pub(crate) fn accent_move_on_active_canonical(&self) -> HexColor {
        self.band(
            self.accent_move(),
            mix_srgb_premultiplied(self.accent_move(), 45, BLACK),
        )
    }

    /// `semantic.accent-route-on-active`.
    #[inline]
    pub fn accent_route_on_active(&self) -> HexColor {
        self.accent_attached_on_active()
    }

    /// `semantic.accent-success-fill`.
    #[inline]
    pub fn accent_success_fill(&self) -> HexColor {
        self.band(
            self.accent_success(),
            mix_srgb_premultiplied(self.accent_success(), 75, BLACK),
        )
    }

    /// `semantic.attention-needs-input-fill`.
    #[inline]
    pub fn attention_needs_input_fill(&self) -> HexColor {
        self.notify_warning_fill()
    }

    /// `semantic.tint-primary-bg`.
    #[inline]
    pub fn tint_primary_bg(&self) -> HexColor {
        tint(self.accent_primary())
    }

    /// `semantic.tint-info-bg`.
    #[inline]
    pub fn tint_info_bg(&self) -> HexColor {
        tint(self.accent_info())
    }

    /// `semantic.tint-success-bg`.
    #[inline]
    pub fn tint_success_bg(&self) -> HexColor {
        tint(self.accent_success())
    }

    /// `semantic.tint-warning-bg`.
    #[inline]
    pub fn tint_warning_bg(&self) -> HexColor {
        tint(self.accent_warning())
    }

    /// `semantic.tint-danger-bg`.
    #[inline]
    pub fn tint_danger_bg(&self) -> HexColor {
        tint(self.accent_danger())
    }

    /// `semantic.tint-agent-bg`.
    #[inline]
    pub fn tint_agent_bg(&self) -> HexColor {
        tint(self.accent_agent())
    }

    /// `semantic.tint-primary-border`.
    #[inline]
    pub fn tint_primary_border(&self) -> HexColor {
        tint_border(self.accent_primary())
    }

    /// `semantic.tint-info-border`.
    #[inline]
    pub fn tint_info_border(&self) -> HexColor {
        tint_border(self.accent_info())
    }

    /// `semantic.tint-success-border`.
    #[inline]
    pub fn tint_success_border(&self) -> HexColor {
        tint_border(self.accent_success())
    }

    /// `semantic.tint-warning-border`.
    #[inline]
    pub fn tint_warning_border(&self) -> HexColor {
        tint_border(self.accent_warning())
    }

    /// `semantic.tint-attention-border`.
    #[inline]
    pub fn tint_attention_border(&self) -> HexColor {
        tint_border(self.accent_attention())
    }

    /// `semantic.tint-danger-border`.
    #[inline]
    pub fn tint_danger_border(&self) -> HexColor {
        tint_border(self.accent_danger())
    }

    /// `semantic.tint-attached-border`.
    #[inline]
    pub fn tint_attached_border(&self) -> HexColor {
        tint_border(self.border_attached())
    }

    /// 터미널 vi 커서 칸의 글자. `semantic.vi-cursor-fg`.
    #[inline]
    pub(crate) fn vi_cursor_fg_canonical(&self) -> HexColor {
        self.band(self.crust, BLACK)
    }

    /// workflow binding 선처럼 데이터 흐름을 그리는 진한 글리프. `semantic.accent-data-strong`.
    #[inline]
    pub(crate) fn accent_data_strong_canonical(&self) -> HexColor {
        self.band(
            self.accent_data(),
            mix_srgb_premultiplied(self.accent_data(), 85, BLACK),
        )
    }

    /// 포커스 없는 터미널의 현재 검색 매치 글자. `semantic.search-match-active-unfocused-fg`.
    #[inline]
    pub(crate) fn search_match_active_unfocused_fg_canonical(&self) -> HexColor {
        self.band(self.search_match_active_fg, BLACK)
    }

    /// 선택 위 검색 매치 글자. 포커스와 상관없이 같다. `semantic.search-match-selected-fg`.
    #[inline]
    pub(crate) fn search_match_selected_fg_canonical(&self) -> HexColor {
        self.band(self.crust, BLACK)
    }

    /// 선택 위 현재 매치 바탕. `semantic.search-match-active-selected-bg`.
    /// Mocha는 현재 매치 바탕 그대로, Latte는 `color-mix(yellow 80%, transparent)`다.
    #[inline]
    pub fn search_match_active_selected_bg(&self) -> HexColor {
        self.band(
            self.search_match_active_bg,
            mix_srgb_premultiplied(
                self.yellow,
                SEARCH_MATCH_ACTIVE_SELECTED_LATTE_PERCENT,
                CSS_TRANSPARENT,
            ),
        )
    }

    /// 포커스 받은 surface의 Tasty 소유 바탕. `semantic.surface-bed-focused`.
    /// 토큰 체인대로 터미널 focused 바탕을 읽으므로 사용자 테마의 `[surfaces.terminal]`을 따른다.
    #[inline]
    pub fn surface_bed_focused(&self) -> HexColor {
        self.surface("terminal").focused_bg
    }

    /// 포커스 없는 surface의 Tasty 소유 바탕. `semantic.surface-bed-unfocused`.
    #[inline]
    pub fn surface_bed_unfocused(&self) -> HexColor {
        self.band(self.bg_panel(), self.bg_app())
    }

    /// 포인터가 올라간 비활성 탭. `component.tab-bg-hover`.
    #[inline]
    pub fn tab_bg_hover(&self) -> HexColor {
        mix_srgb_premultiplied(self.bg_panel(), 60, self.bg_sidebar())
    }
}

/// 강조색을 틴트 채움 비율로 낮춘다. `color-mix(강조색 12%, transparent)`처럼 강조색 자신의 알파에
/// 비율을 곱한다(강조색이 완전히 투명하면 투명 검정).
fn tint(accent: HexColor) -> HexColor {
    mix_srgb_premultiplied(accent, whole_percent(TINT_FILL_ALPHA), CSS_TRANSPARENT)
}

/// 강조색을 틴트 테두리 비율로 낮춘다. `color-mix(강조색 36%, transparent)`처럼 강조색 자신의 알파에
/// 비율을 곱한다(강조색이 완전히 투명하면 투명 검정).
fn tint_border(accent: HexColor) -> HexColor {
    mix_srgb_premultiplied(accent, whole_percent(TINT_BORDER_ALPHA), CSS_TRANSPARENT)
}

crate::ink_fit::fitted_inks! {
    text_on_active => text_on_active_canonical, TextOnActive;
    accent_primary_on_active => accent_primary_on_active_canonical, AccentPrimaryOnActive;
    accent_warning_raised => accent_warning_raised_canonical, AccentWarningRaised;
    accent_attention_raised => accent_attention_raised_canonical, AccentAttentionRaised;
    accent_info_raised => accent_info_raised_canonical, AccentInfoRaised;
    text_muted => text_muted_canonical, TextMuted;
    accent_warning_on_active => accent_warning_on_active_canonical, AccentWarningOnActive;
    accent_success_on_active => accent_success_on_active_canonical, AccentSuccessOnActive;
    accent_danger_on_active => accent_danger_on_active_canonical, AccentDangerOnActive;
    accent_agent_on_active => accent_agent_on_active_canonical, AccentAgentOnActive;
    accent_attached_raised => accent_attached_raised_canonical, AccentAttachedRaised;
    accent_attached_on_active => accent_attached_on_active_canonical, AccentAttachedOnActive;
    border_control => border_control_canonical, BorderControl;
    control_thumb_raised => control_thumb_raised_canonical, ControlThumbRaised;
    border_control_raised => border_control_raised_canonical, BorderControlRaised;
    control_thumb => control_thumb_canonical, ControlThumb;
    text_on_active_hover => text_on_active_hover_canonical, TextOnActiveHover;
    text_quiet => text_quiet_canonical, TextQuiet;
    glyph_dim => glyph_dim_canonical, GlyphDim;
    glyph_dim_raised => glyph_dim_raised_canonical, GlyphDimRaised;
    status_idle => status_idle_canonical, StatusIdle;
    accent_primary_raised => accent_primary_raised_canonical, AccentPrimaryRaised;
    accent_agent_raised => accent_agent_raised_canonical, AccentAgentRaised;
    accent_move_raised => accent_move_raised_canonical, AccentMoveRaised;
    accent_primary_strong => accent_primary_strong_canonical, AccentPrimaryStrong;
    accent_info_strong => accent_info_strong_canonical, AccentInfoStrong;
    accent_success_strong => accent_success_strong_canonical, AccentSuccessStrong;
    accent_warning_strong => accent_warning_strong_canonical, AccentWarningStrong;
    accent_attention_strong => accent_attention_strong_canonical, AccentAttentionStrong;
    accent_danger_strong => accent_danger_strong_canonical, AccentDangerStrong;
    accent_agent_strong => accent_agent_strong_canonical, AccentAgentStrong;
    accent_attached_strong => accent_attached_strong_canonical, AccentAttachedStrong;
    accent_info_on_active => accent_info_on_active_canonical, AccentInfoOnActive;
    accent_attention_on_active => accent_attention_on_active_canonical, AccentAttentionOnActive;
    accent_move_on_active => accent_move_on_active_canonical, AccentMoveOnActive;
    vi_cursor_fg => vi_cursor_fg_canonical, ViCursorFg;
    accent_data_strong => accent_data_strong_canonical, AccentDataStrong;
    search_match_active_unfocused_fg => search_match_active_unfocused_fg_canonical, SearchMatchActiveUnfocusedFg;
    search_match_selected_fg => search_match_selected_fg_canonical, SearchMatchSelectedFg;
}

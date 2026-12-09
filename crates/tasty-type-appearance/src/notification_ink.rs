//! 경고 알림 배지는 밝은 테마에서 yellow 50% + white 채움과 neutral-1100 글자를 쓴다.
//! 상세 목록의 경고 글리프와 다른 강조색의 전경은 이 배지 전용 역할을 사용하지 않는다.
//! 밝은 배경 위 경고 글리프는 yellow 50% + neutral-1100 의 별도 역할을 쓴다.
//! raised 바탕 위 위험 글자와 글리프도 같은 방식으로 red 60% + neutral-1100 을 쓴다.

use crate::color::HexColor;
use crate::theme::{TEXT_ON_ACCENT_LIGHT, Theme, mix_srgb_premultiplied};
use crate::unrounded_mix::UnroundedMix;

/// DTCG `semantic.notify-warning-fill`의 Latte color-mix 퍼센트.
const WARNING_FILL_PERCENT: u8 = 50;

/// DTCG `semantic.accent-warning-glyph`의 Latte color-mix 퍼센트.
const WARNING_GLYPH_PERCENT: u8 = 50;

/// DTCG `semantic.accent-danger-raised`의 Latte color-mix 퍼센트.
const DANGER_RAISED_PERCENT: u8 = 60;

/// DTCG semantic.accent-success-ink: Latte green 60% toward primitive.color-black.
const SUCCESS_INK_PERCENT: u8 = 60;
const SUCCESS_INK_BLACK: HexColor = crate::hex!("#000000");

impl Theme {
    /// Trusted text and shield on the unchanged success tint. Other green consumers keep accent_success.
    #[inline]
    pub(crate) fn accent_success_ink_canonical(&self) -> HexColor {
        self.accent_success_ink_unrounded().round()
    }

    /// `semantic.accent-success-ink`의 반올림 전 값.
    #[inline]
    pub(crate) fn accent_success_ink_unrounded(&self) -> UnroundedMix {
        self.latte_mixed_ink(
            self.accent_success(),
            SUCCESS_INK_PERCENT,
            SUCCESS_INK_BLACK,
        )
    }

    /// 경고 배지 채움. Mocha의 원래 경고색은 유지한다.
    #[inline]
    pub fn notify_warning_fill(&self) -> HexColor {
        if self.is_light {
            mix_srgb_premultiplied(
                self.accent_warning(),
                WARNING_FILL_PERCENT,
                TEXT_ON_ACCENT_LIGHT,
            )
        } else {
            self.accent_warning()
        }
    }

    /// 밝은 배경 위 경고 글리프. Latte의 노랑은 3:1에 못 미쳐 neutral-1100(text) 쪽으로 섞는다.
    #[inline]
    pub(crate) fn accent_warning_glyph_canonical(&self) -> HexColor {
        if self.is_light {
            mix_srgb_premultiplied(
                self.accent_warning(),
                WARNING_GLYPH_PERCENT,
                self.text_primary(),
            )
        } else {
            self.accent_warning()
        }
    }

    /// raised 바탕(surface-raised 카드) 위 위험 글자와 글리프. Latte의 빨강은 그 위에서
    /// 4.5:1에 못 미쳐 neutral-1100(text) 쪽으로 섞는다. 채움과 invalid 테두리는 accent-danger를 쓴다.
    #[inline]
    pub(crate) fn accent_danger_raised_canonical(&self) -> HexColor {
        self.accent_danger_raised_unrounded().round()
    }

    /// `semantic.accent-danger-raised`의 반올림 전 값.
    #[inline]
    pub(crate) fn accent_danger_raised_unrounded(&self) -> UnroundedMix {
        self.latte_mixed_ink(
            self.accent_danger(),
            DANGER_RAISED_PERCENT,
            self.text_primary(),
        )
    }

    /// 경고 배지 안의 숫자와 글리프에 함께 쓰는 전경색.
    #[inline]
    pub(crate) fn notify_warning_fg_canonical(&self) -> HexColor {
        if self.is_light {
            self.text_primary()
        } else {
            self.text_on_accent_canonical()
        }
    }
}

crate::ink_fit::fitted_inks! {
    accent_success_ink => accent_success_ink_canonical, AccentSuccessInk;
    accent_warning_glyph => accent_warning_glyph_canonical, AccentWarningGlyph;
    accent_danger_raised => accent_danger_raised_canonical, AccentDangerRaised;
    notify_warning_fg => notify_warning_fg_canonical, NotifyWarningFg;
}

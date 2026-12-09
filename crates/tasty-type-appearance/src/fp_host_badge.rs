//! File Picker 원격 호스트 배지 테두리의 color-mix 수기 접근자. 정본 식이
//! `color-mix(accent-info × tint-border-alpha, transparent)`라 생성기가 건너뛴다. 채움(`fp_host_badge_bg`)과
//! 잉크(`fp_host_badge_fg`)는 별칭이라 생성 접근자다.

use crate::color::HexColor;
use crate::theme::Theme;

impl Theme {
    /// `component.fp-host-badge-border` = accent-info × tint-border-alpha + transparent. 식이
    /// `semantic.tint-info-border`와 같아 그 접근자로 계산한다.
    #[inline]
    pub fn fp_host_badge_border(&self) -> HexColor {
        self.tint_info_border()
    }
}

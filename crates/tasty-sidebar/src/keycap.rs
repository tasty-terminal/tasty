//! 전환 modifier를 누르는 동안 사이드바에 뜨는 슬롯 키캡의 문자와 크기.

use tasty_settings::KeybindingSettings;
use tasty_type_appearance::theme::Theme;

/// 워크스페이스 슬롯 **로컬 인덱스**(카테고리 토글 on 이면 active 카테고리 내 로컬 순서,
/// off 면 전역 순서) → 키캡 문자. 설정된 `workspace_switch_slot_keys[local_idx]` 를
/// 그대로 돌려준다. 슬롯 범위 밖(local_idx ≥ 9)이거나 비어 있으면 `None`.
pub(crate) fn workspace_digit(kb: &KeybindingSettings, local_idx: usize) -> Option<&str> {
    kb.workspace_slot_key(local_idx).filter(|s| !s.is_empty())
}

/// 카테고리 슬롯 **섹션 인덱스**(0=reserved normal, 1.. = 사용자 카테고리) → 키캡 문자.
/// 설정된 `category_switch_slot_keys[index]`(1..10)를 그대로 돌려준다. 범위 밖(index ≥ 10)
/// 이거나 비어 있으면 `None` — 11번째+ 카테고리는 키캡 없음(누를 키 없는 번호 미표시).
pub(crate) fn category_digit(kb: &KeybindingSettings, index: usize) -> Option<&str> {
    kb.category_slot_key(index).filter(|s| !s.is_empty())
}

/// 배율이 반영된 Theme의 키캡 크기.
pub(crate) fn keycap_size(theme: &Theme) -> f32 {
    theme.switch_overlay_size().value()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_digit_range() {
        let kb = KeybindingSettings::default();
        assert_eq!(category_digit(&kb, 0), Some("1")); // reserved normal = 1
        assert_eq!(category_digit(&kb, 8), Some("9"));
        assert_eq!(category_digit(&kb, 9), Some("0")); // 10번째 = 0
        assert_eq!(category_digit(&kb, 10), None); // 11번째+ 키캡 없음
    }

    #[test]
    fn workspace_digit_range() {
        let kb = KeybindingSettings::default();
        assert_eq!(workspace_digit(&kb, 0), Some("1"));
        assert_eq!(workspace_digit(&kb, 8), Some("9"));
        assert_eq!(workspace_digit(&kb, 9), None); // 슬롯 9개 → 10번째부터 없음
    }

    #[test]
    fn workspace_digit_reflects_custom_slot_key() {
        let mut kb = KeybindingSettings::default();
        kb.set_workspace_slot_key(2, "w");
        assert_eq!(workspace_digit(&kb, 2), Some("w"));
        assert_eq!(workspace_digit(&kb, 0), Some("1"));
    }

    /// 기본 배율뿐 아니라 다른 배율에서도 Theme의 키캡 크기를 사용하는지 확인한다.
    #[test]
    fn keycap_side_is_a_theme_token_not_a_local_constant() {
        let one = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        let two = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 2.0);
        assert_eq!(keycap_size(&one), one.switch_overlay_size().value());
        assert_eq!(keycap_size(&two), two.switch_overlay_size().value());
        assert!(
            keycap_size(&two) > keycap_size(&one),
            "키캡 치수에 Theme 배율이 적용되어야 한다"
        );
    }
}

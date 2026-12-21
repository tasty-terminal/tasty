//! 팝업 셸 테두리로 보이는 키 포커스. 디자인 정본 RULES "Popup focus"의 테두리 쌍을 한 곳에서 고른다.
//!
//! 셸이 테두리로 포커스를 보일 자격이 있는지(1단계)와 그 셸이 키를 가졌는지(2단계)는 호출자가 정해
//! [`PopupFocusBorder`]로 넘긴다. 자격이 없는 셸은 키 소유와 상관없이 자기 토큰을 그린다. host·plugin 셸, 접힌
//! 버튼 프레임, 갤러리가 모두 [`PopupFocusBorder::color`]로 색을 고른다.

use tasty_type_appearance::theme::Theme;

/// 셸 테두리가 키 포커스를 보이는지와, 보인다면 키를 가졌는지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupFocusBorder {
    /// 테두리로 포커스를 보이지 않는다. 셸 자기 토큰을 그린다.
    Own,
    /// 테두리로 포커스를 보인다. 키를 가졌으면 `popup-border-focused`, 아니면 `popup-border-unfocused`다.
    Shown { owns_keys: bool },
}

impl PopupFocusBorder {
    /// 셸 1px 테두리 색. `own`은 테두리로 포커스를 보이지 않을 때 그릴 셸 자기 토큰이다.
    pub fn color(self, theme: &Theme, own: egui::Color32) -> egui::Color32 {
        match self {
            Self::Own => own,
            Self::Shown { owns_keys: true } => theme.popup_border_focused().to_egui(),
            Self::Shown { owns_keys: false } => theme.popup_border_unfocused().to_egui(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latte() -> Theme {
        let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
        let (partial, is_light) = file.to_partial();
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.apply_partial(&partial);
        Theme::with_colors(colors, is_light.unwrap_or(true))
    }

    /// 자격 없는 셸은 넘긴 자기 토큰, 자격 있는 셸은 키 소유에 따라 쌍의 두 값이다. 쌍은 정본 별칭대로
    /// `border-frame`·`border-default`와 같은 값이고 두 테마 모두 서로 다르다.
    #[test]
    fn the_pair_follows_key_ownership_and_an_unqualified_shell_keeps_its_own_token() {
        for theme in [tasty_themes::mocha_fallback(), latte()] {
            let own = theme.menu_border().to_egui();
            let focused = theme.popup_border_focused().to_egui();
            let unfocused = theme.popup_border_unfocused().to_egui();
            assert_eq!(PopupFocusBorder::Own.color(&theme, own), own);
            assert_eq!(
                PopupFocusBorder::Shown { owns_keys: true }.color(&theme, own),
                focused
            );
            assert_eq!(
                PopupFocusBorder::Shown { owns_keys: false }.color(&theme, own),
                unfocused
            );
            assert_eq!(focused, theme.border_frame().to_egui());
            assert_eq!(unfocused, theme.border_default().to_egui());
            assert_ne!(focused, unfocused);
            assert_ne!(own, focused);
            assert_ne!(own, unfocused);
        }
    }
}

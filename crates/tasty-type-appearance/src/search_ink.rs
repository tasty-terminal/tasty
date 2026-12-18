//! 현재 검색 매치 글자색(`search_match_active_fg`)이 직렬화 값에 없을 때의 도출.
//! 이 필드보다 먼저 나온 host 는 값을 보내지 않으므로, 역직렬화는 키의 유무를 보존하고
//! Theme 을 만들 때 base 와 text 중 active 채움 위에서 대비가 큰 쪽을 고른다.
//! 내장 테마에서는 디자인이 정한 값(Mocha base · Latte text)과 같다.

use crate::color::HexColor;
use crate::theme::ThemeColors;

fn derive(base: HexColor, text: HexColor, active: HexColor) -> HexColor {
    let fill = crate::ink_fit::over(active, base);
    if crate::ink_fit::contrast(base, fill) >= crate::ink_fit::contrast(text, fill) {
        base
    } else {
        text
    }
}

impl ThemeColors {
    /// 값이 있으면 그대로, 없으면 base 위에 합성한 active 채움에 대해 base·text 중 대비가 큰 색.
    pub fn resolved_search_match_active_fg(&self) -> HexColor {
        if let Some(color) = self.search_match_active_fg {
            return color;
        }
        derive(self.base, self.text, self.search_match_active_bg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_composited_contrast_retains_alpha_and_breaks_ties_toward_base() {
        let base = crate::hex!("#00000010");
        let text = crate::hex!("#707070aa");
        let fill = crate::hex!("#ffffff");
        assert_eq!(derive(base, text, fill), text);
        let other = crate::hex!("#ffffff00");
        let clear = crate::hex!("#00000000");
        assert_eq!(derive(clear, other, fill), clear);
    }
}

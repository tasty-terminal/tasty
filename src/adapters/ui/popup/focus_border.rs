//! 팝업 셸 테두리가 키 포커스를 보이는지 정한다. host 셸·host 접힌 프레임·plugin 셸·plugin 접힌 프레임이 이 판정
//! 하나를 쓰고, 색은 [`tasty_ui_widgets::PopupFocusBorder::color`]가 고른다(디자인 정본 RULES "Popup focus").
//!
//! 판정은 두 단계다. 먼저 셸이 테두리로 포커스를 보일 자격이 있는지 보고, 자격이 있는 셸만 키 소유로 두 값 중
//! 하나를 고른다. 자격이 없는 셸은 키를 가져도 자기 토큰을 그린다. 한 조건으로 두 값을 가르면 자격 없는 셸이
//! 키 없는 값으로 떨어진다.
//!
//! 자격은 둘 다 만족해야 한다.
//! - 키를 받을 수 있다. host는 선언의 `takes_focus`, plugin 팝업은 열면 키를 받으므로 늘 참이다.
//! - 배치 범위가 창이 아니다. 논리 범위가 아니라 배치 범위로 본다. 창 범위 팝업, 창 위로 펼친 팝업과 그 자식이
//!   빠진다.
//!
//! 정본의 셋째 조건(테두리를 자체 상태 표지로 쓰지 않음)에 해당하는 앱 셸은 없다. 그런 셸이 생기면 이 함수에
//! 조건을 더한다.

use super::PopupScope;
use tasty_ui_widgets::PopupFocusBorder;

/// 셸 테두리 판정. `takes_focus`는 키를 받을 수 있는지, `placement`는 배치 범위, `owns_keys`는 이번 패스 표시용
/// 키 소유다.
pub(crate) fn judge(
    takes_focus: bool,
    placement: &PopupScope,
    owns_keys: bool,
) -> PopupFocusBorder {
    if !takes_focus || *placement == PopupScope::Window {
        return PopupFocusBorder::Own;
    }
    PopupFocusBorder::Shown { owns_keys }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 키를 받지 못하거나 창에 배치된 셸은 키 소유와 상관없이 자기 토큰이다. 나머지는 키 소유를 따른다.
    #[test]
    fn only_a_shell_that_takes_keys_outside_the_window_shows_key_focus() {
        let surface = PopupScope::Surface(1);
        let rows = [
            (
                true,
                &surface,
                true,
                PopupFocusBorder::Shown { owns_keys: true },
            ),
            (
                true,
                &surface,
                false,
                PopupFocusBorder::Shown { owns_keys: false },
            ),
            (false, &surface, true, PopupFocusBorder::Own),
            (false, &surface, false, PopupFocusBorder::Own),
            (true, &PopupScope::Window, true, PopupFocusBorder::Own),
            (true, &PopupScope::Window, false, PopupFocusBorder::Own),
            (false, &PopupScope::Window, true, PopupFocusBorder::Own),
            (false, &PopupScope::Window, false, PopupFocusBorder::Own),
        ];
        for (takes_focus, placement, owns, want) in rows {
            assert_eq!(
                judge(takes_focus, placement, owns),
                want,
                "takes_focus={takes_focus} placement={placement:?} owns={owns}"
            );
        }
    }
}

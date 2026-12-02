//! Linux X11 에서 키 쥘 곳이 아닌 WebView 가 받은 키(엇나간 키)의 행선. X 는 키를 X focus 창이나 포인터 아래 자식
//! 창에 주므로, 키 쥘 곳이 아닌 페이지 창이 키를 받을 수 있다. 그 키는 Tasty 창(부모 X 창)으로 다시 보내 창 키
//! 경로가 처리한다. 반복·뗌은 누름의 행선을 따른다. 그 사이 키 쥘 곳이 바뀌어도 그렇다. 누름마다의 결정은 창 하나의
//! 누름 장부(`press_book`)가 적고 그 창의 모든 WebView 가 함께 쓴다. 계약: `docs/design/systems/webview.md`.

use super::press_book::PressId;

/// 받은 키 사건 한 건의 행선.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrayRoute {
    /// 키를 받은 페이지가 처리한다(지금의 페이지 경로).
    Page,
    /// Tasty 창으로 다시 보낸다.
    Window,
    /// 버린다(창으로 보내지 못한 누름의 반복·뗌).
    Drop,
}

/// 받은 키 사건 한 건의 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrayDecision {
    /// 행선.
    pub route: StrayRoute,
    /// 열린 누름의 결정을 따랐는지(반복·뗌). 거짓이면 새로 판정했다(열린 누름이 없었거나 그 누름을 닫고 새로 열었거나
    /// 다른 페이지가 받은 누름의 결정을 옮김).
    pub follows: bool,
    /// 이 사건이 속한 누름. 열린 누름이 없던 뗌은 None 이다.
    pub press: Option<PressId>,
    /// 이 누름 사건이 그 누름을 새로 열었다(그 누름의 첫 down).
    pub opened: bool,
}

/// X 서버의 키 상태(`XQueryKeymap`). keycode 마다 한 비트이고 눌린 키는 1 이다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMap(pub [u8; 32]);

impl KeyMap {
    /// 그 keycode 가 지금 눌려 있는지.
    pub fn is_down(&self, keycode: u16) -> bool {
        let k = usize::from(keycode);
        k < 256 && self.0[k / 8] & (1 << (k % 8)) != 0
    }

    /// 그 keycode 들만 눌린 상태.
    #[cfg(test)]
    pub fn pressed(keycodes: &[u16]) -> Self {
        let mut map = Self::default();
        for &k in keycodes {
            map.0[usize::from(k) / 8] |= 1 << (k % 8);
        }
        map
    }
}

//! Linux X11 에서 키 쥘 곳이 아닌 WebView 가 받은 키(엇나간 키)의 행선. X 는 키를 X focus 창이나 포인터 아래 자식
//! 창에 주므로, 키 쥘 곳이 아닌 페이지 창이 키를 받을 수 있다. 그 키는 Tasty 창(부모 X 창)으로 다시 보내 창 키
//! 경로가 처리한다. 반복·뗌은 누름의 행선을 따른다. 그 사이 키 쥘 곳이 바뀌어도 그렇다. 표는 창 하나에 하나이고 그
//! 창의 모든 WebView 가 함께 쓴다. 계약: `docs/design/systems/webview.md`.

use std::collections::HashMap;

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
    /// 표의 기존 행을 따랐는지(반복·뗌). 거짓이면 새로 판정했다(표에 없었거나 새 행으로 덮어씀).
    pub follows: bool,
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

/// 눌린 물리 키의 행선.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// 창으로 다시 보냈다.
    Window,
    /// 창으로 다시 보냈고 X 서버 키 상태가 그 키를 뗀 것으로 보였다(조회 실패면 근거 없이 모든 창 행). 값은 그때까지
    /// 시작한 GTK 펌프 수다. 그 뒤 시작한 펌프 하나가 끝날 때까지 이 행을 눌린 것으로 센다(그 뗌이 페이지 창에 와 있을
    /// 수 있다). 이 행의 뗌은 창으로 보낸다. 기다리는 동안의 누름은 반복으로 취급해 창으로 보내고, 기다림이 끝난
    /// 뒤면 새로 판정한다.
    WindowReleased(u64),
    /// 창으로 보내야 했지만 보내지 못했다.
    Dropped,
    /// 그 surface 의 페이지가 받았다.
    Page(u32),
}

/// 창 단위 물리 키 행선 표. 열쇠는 X keycode 다.
#[derive(Debug, Default)]
pub(crate) struct StrayKeys {
    owners: HashMap<u16, Owner>,
    /// 시작한 GTK 펌프 수(`begin_gtk_pump`).
    pumps_begun: u64,
    /// 끝난 GTK 펌프 가운데 마지막 것의 번호(`end_gtk_pump`).
    pumps_done: u64,
    /// 진행 중인 GTK 펌프의 번호.
    pump_in_progress: Option<u64>,
}

impl StrayKeys {
    /// surface 가 받은 키 사건의 행선을 정한다. `routes_to_page` 는 그 surface 가 다음 키가 볼 키 쥘 곳인지다.
    /// 눌린 물리 키의 반복·뗌은 누름의 행선을 따른다: 창으로 보낸 키는 어느 페이지에 와도 창으로, 보내지 못한 키는
    /// 버림, 페이지가 받은 키는 그 페이지에 오면 그 페이지다. 그 밖(표에 없거나 다른 페이지가 받은 키)은 새로
    /// 판정한다. GTK 누름에는 반복 표시가 없어 표에 남은 누름을 반복으로 본다. 뗌은 표에서 지운다. 서버가 뗀 것으로
    /// 본 창 행(`forget_released_window_keys`)의 뗌은 창으로 간다. 그 행이 GTK 펌프를 기다리는 동안 온 누름은 반복으로
    /// 취급해 창으로 보내고 행을 둔다. 뗌이 그 펌프에 오면 그 앞 누름은 실제로 반복이다. 뗌이 GTK 에 오지 않았으면
    /// 그 펌프 안의 실제 새 누름도 창으로 간다(보장 밖). 펌프가 끝난 뒤 남은 그 행에 뗌이 먼저 오면 그 뗌은 행을 따라
    /// 창으로 가고 행을 지운다. 누름이 먼저 오면 새로 판정한다. 그 누름이 키 쥘 곳 페이지에 와 페이지 행으로 덮으면
    /// 이후 같은 페이지의 반복·뗌은 그 행을 따른다.
    pub(crate) fn decide(
        &mut self,
        surface_id: u32,
        keycode: u16,
        press: bool,
        routes_to_page: bool,
    ) -> StrayDecision {
        let follows = match self.owners.get(&keycode) {
            Some(Owner::Window) => Some(StrayRoute::Window),
            Some(Owner::WindowReleased(begun)) if !press || self.awaits_pump(*begun) => {
                Some(StrayRoute::Window)
            }
            Some(Owner::Dropped) => Some(StrayRoute::Drop),
            Some(Owner::Page(sid)) if *sid == surface_id => Some(StrayRoute::Page),
            _ => None,
        };
        let route = follows.unwrap_or(if routes_to_page {
            StrayRoute::Page
        } else {
            StrayRoute::Window
        });
        if !press {
            self.owners.remove(&keycode);
        } else if follows.is_none() {
            let owner = match route {
                StrayRoute::Window => Owner::Window,
                _ => Owner::Page(surface_id),
            };
            self.owners.insert(keycode, owner);
        }
        StrayDecision {
            route,
            follows: follows.is_some(),
        }
    }

    /// [`Self::decide`] 의 행선만.
    #[cfg(test)]
    pub(crate) fn route(
        &mut self,
        surface_id: u32,
        keycode: u16,
        press: bool,
        routes_to_page: bool,
    ) -> StrayRoute {
        self.decide(surface_id, keycode, press, routes_to_page)
            .route
    }

    /// 창으로 보내야 했던 새 누름을 보내지 못했다. 그 키의 반복·뗌은 버린다.
    pub(crate) fn note_dropped(&mut self, keycode: u16) {
        self.owners.insert(keycode, Owner::Dropped);
    }

    /// 창 키 경로가 그 키의 물리 뗌을 받았다(부모 창이 직접 받은 뗌). 부모가 X focus 를 잃을 때 winit 이 합성한 뗌은
    /// 여기 오지 않는다(키가 아직 눌려 있다). 돌려준 값은 창으로 보낸 키의 뗌이었는지다.
    pub(crate) fn released_in_window(&mut self, keycode: u16) -> bool {
        matches!(
            self.owners.remove(&keycode),
            Some(Owner::Window | Owner::WindowReleased(_))
        )
    }

    /// 창으로 보낸 키가 아직 눌려 있는지. 서버가 뗀 것으로 본 행은 그 뒤 시작한 GTK 펌프가 끝날 때까지 센다.
    pub(crate) fn holds_window_key(&self) -> bool {
        self.owners.values().any(|owner| match owner {
            Owner::Window => true,
            Owner::WindowReleased(begun) => self.awaits_pump(*begun),
            _ => false,
        })
    }

    /// 서버가 뗀 것으로 본 행 가운데 그 뒤 시작한 GTK 펌프를 아직 기다리는 행이 있는지.
    pub(crate) fn awaits_gtk_pump(&self) -> bool {
        self.owners
            .values()
            .any(|owner| matches!(owner, Owner::WindowReleased(begun) if self.awaits_pump(*begun)))
    }

    /// `begun` 개의 펌프를 시작한 뒤 표시한 행이 그 뒤 시작한 펌프의 끝을 아직 보지 못했는지.
    fn awaits_pump(&self, begun: u64) -> bool {
        self.pumps_done <= begun
    }

    /// GTK 펌프(서버와 맞춘 GDK 대기 사건을 모두 처리하는 한 번)를 시작한다.
    pub(crate) fn begin_gtk_pump(&mut self) {
        self.pumps_begun += 1;
        self.pump_in_progress = Some(self.pumps_begun);
    }

    /// 시작한 GTK 펌프가 끝났다. 그 펌프 시작 전에 뗀 것으로 표시한 행은 더 세지 않는다.
    pub(crate) fn end_gtk_pump(&mut self) {
        if let Some(pump) = self.pump_in_progress.take() {
            self.pumps_done = pump;
        }
    }

    /// 창으로 보낸 키의 행을 서버의 키 상태에 맞춘다. 눌려 있지 않은 키의 행을 뗀 것으로 표시한다: 그 키의 물리
    /// 뗌이 창 경로에 오지 않았거나(다른 클라이언트의 키보드 잡기 중 뗌, 창에 WebView 가 없는 동안의 뗌 등) 페이지
    /// 창에 와서 아직 처리하지 않았다. 행을 남겨 그 뗌도 창으로 가고, 그 뒤 시작한 GTK 펌프가 끝날 때까지는 눌린 것으로
    /// 센다(`holds_window_key`). 키 상태를 모르면(`None`, 조회 실패) 모두 눌려 있지 않은 것으로 본다.
    pub(crate) fn forget_released_window_keys(&mut self, map: Option<&KeyMap>) {
        for (keycode, owner) in &mut self.owners {
            if *owner == Owner::Window && !map.is_some_and(|m| m.is_down(*keycode)) {
                *owner = Owner::WindowReleased(self.pumps_begun);
            }
        }
    }

    /// 창이 OS 키 소유를 잃었다. 눌린 키의 뗌이 오지 않을 수 있어 표를 비운다.
    pub(crate) fn clear(&mut self) {
        self.owners.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: u32 = 1;
    const C: u32 = 2;
    const X: u16 = 53;

    /// [B 누름 엇나감, C 뗌]: C 뗌은 창으로 가고 표를 비운다. 뒤 C 누름은 새로 판정한다.
    #[test]
    fn a_stray_press_takes_its_release_to_the_window_from_another_page() {
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(B, X, true, false), StrayRoute::Window);
        assert_eq!(keys.route(C, X, false, true), StrayRoute::Window);
        assert_eq!(keys.route(C, X, true, true), StrayRoute::Page);
    }

    /// [B 엇나감 누름, 부모 직접 뗌(창 경로), C 같은 keycode 새 누름(C 키 쥘 곳)]: 창 경로가 표를 지워 C 누름은
    /// 페이지다. 대조: 뗌 관측이 없으면 C 누름을 반복으로 보고 창으로 보낸다.
    #[test]
    fn a_window_release_clears_the_stray_press() {
        for window_release in [true, false] {
            let mut keys = StrayKeys::default();
            assert_eq!(keys.route(B, X, true, false), StrayRoute::Window);
            assert!(keys.holds_window_key());
            if window_release {
                assert!(keys.released_in_window(X), "창으로 보낸 키의 뗌");
                assert!(!keys.holds_window_key());
                assert!(!keys.released_in_window(X), "표에 없는 키");
            }
            let expected = if window_release {
                StrayRoute::Page
            } else {
                StrayRoute::Window
            };
            assert_eq!(keys.route(C, X, true, true), expected, "{window_release}");
        }
    }

    /// [부모 직접 누름, C 뗌, C 키 쥘 곳 아님]: 표가 비어 C 판정이 엇나감이라 창으로 간다.
    #[test]
    fn a_release_of_a_window_press_on_a_non_holder_page_goes_to_the_window() {
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(C, X, false, false), StrayRoute::Window);
    }

    /// [B 엇나감 누름 송신 실패, C 반복·뗌]: 반복·뗌은 버리고 뗌에서 지운다.
    #[test]
    fn a_dropped_stray_press_drops_its_repeat_and_release() {
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(B, X, true, false), StrayRoute::Window);
        keys.note_dropped(X);
        assert_eq!(keys.route(C, X, true, true), StrayRoute::Drop);
        assert_eq!(keys.route(C, X, false, true), StrayRoute::Drop);
        assert_eq!(keys.route(C, X, true, true), StrayRoute::Page);
    }

    /// 반복·뗌은 누름 행선을 따른다: B 가 키 쥘 곳일 때 받은 누름의 반복·뗌은 그 사이 키 쥘 곳이 바뀌어도 B 페이지다.
    /// 다른 페이지 C 에 오면 C 의 판정을 받는다.
    #[test]
    fn a_page_press_keeps_its_repeat_and_release_on_that_page() {
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(B, X, true, true), StrayRoute::Page);
        assert_eq!(keys.route(B, X, true, false), StrayRoute::Page, "반복");
        assert_eq!(keys.route(B, X, false, false), StrayRoute::Page, "뗌");
        assert_eq!(
            keys.route(B, X, true, false),
            StrayRoute::Window,
            "뗌 뒤 새 누름"
        );
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(B, X, true, true), StrayRoute::Page);
        assert_eq!(
            keys.route(C, X, true, false),
            StrayRoute::Window,
            "다른 페이지"
        );
    }

    /// 창이 OS 키 소유를 잃으면 표를 비운다.
    #[test]
    fn losing_the_window_clears_the_table() {
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(B, X, true, false), StrayRoute::Window);
        keys.clear();
        assert_eq!(keys.route(B, X, true, true), StrayRoute::Page);
    }

    /// 서버 키 상태에 맞추면 눌려 있지 않은 창 행만 뗀 것으로 표시한다. 페이지·버림 행은 남는다. 조회 실패면 창 행을
    /// 모두 뗀 것으로 표시한다. 표시한 행의 뗌은 창으로 가고 표에서 지운다. 누름은 그 뒤 GTK 펌프가 끝나기 전이면
    /// 반복으로 창으로 가고 행을 두며, 끝난 뒤면 새로 판정한다.
    #[test]
    fn the_server_key_state_forgets_window_keys_that_are_up() {
        const Y: u16 = 29;
        const Z: u16 = 30;
        const W: u16 = 31;
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(B, X, true, false), StrayRoute::Window);
        assert_eq!(keys.route(B, Y, true, false), StrayRoute::Window);
        assert_eq!(keys.route(B, Z, true, true), StrayRoute::Page);
        keys.note_dropped(W);
        keys.forget_released_window_keys(Some(&KeyMap::pressed(&[Y])));
        assert!(keys.holds_window_key(), "Y 는 눌려 있다");
        assert_eq!(keys.route(C, X, false, true), StrayRoute::Window, "X 뗌");
        assert_eq!(keys.route(C, X, false, true), StrayRoute::Page, "지웠다");
        keys.route(B, X, true, false);
        keys.forget_released_window_keys(Some(&KeyMap::pressed(&[Y])));
        assert_eq!(
            keys.route(C, X, true, true),
            StrayRoute::Window,
            "펌프 전 반복"
        );
        assert!(keys.holds_window_key(), "반복 뒤에도 행이 남는다");
        keys.begin_gtk_pump();
        keys.end_gtk_pump();
        assert_eq!(
            keys.route(C, X, true, true),
            StrayRoute::Page,
            "펌프 뒤 새 누름"
        );
        assert_eq!(keys.route(B, Z, true, false), StrayRoute::Page, "페이지 행");
        assert_eq!(keys.route(B, W, true, true), StrayRoute::Drop, "버림 행");
        keys.forget_released_window_keys(None);
        assert!(keys.holds_window_key(), "조회 실패: 펌프 전");
        keys.begin_gtk_pump();
        keys.end_gtk_pump();
        assert!(!keys.holds_window_key(), "조회 실패: 펌프 뒤");
        assert!(keys.released_in_window(Y), "창으로 보낸 키의 뗌");
        assert!(KeyMap::pressed(&[Y]).is_down(Y));
        assert!(!KeyMap::pressed(&[Y]).is_down(Z));
        assert!(!KeyMap::pressed(&[255]).is_down(256), "범위 밖");
    }

    /// 서버가 뗀 것으로 본 행은 그 뒤 시작한 GTK 펌프가 끝날 때까지 눌린 것으로 센다. 표시 전에 시작한 펌프의 끝은
    /// 세지 않는다.
    #[test]
    fn a_row_the_server_shows_up_waits_for_a_gtk_pump_begun_after_it() {
        let mut keys = StrayKeys::default();
        assert_eq!(keys.route(B, X, true, false), StrayRoute::Window);
        keys.begin_gtk_pump();
        keys.forget_released_window_keys(Some(&KeyMap::default()));
        assert!(keys.holds_window_key() && keys.awaits_gtk_pump());
        keys.end_gtk_pump();
        assert!(keys.holds_window_key(), "표시 전에 시작한 펌프");
        keys.begin_gtk_pump();
        assert!(keys.holds_window_key(), "펌프 중");
        keys.end_gtk_pump();
        assert!(
            !keys.holds_window_key() && !keys.awaits_gtk_pump(),
            "표시 뒤 시작한 펌프의 끝"
        );
        assert_eq!(
            keys.route(C, X, false, true),
            StrayRoute::Window,
            "늦은 뗌도 창으로"
        );
    }
}

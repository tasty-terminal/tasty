//! Cross-platform native context menu.
//!
//! Uses OS-native menus (NSMenu on macOS, Win32 TrackPopupMenu on Windows,
//! GTK Menu on Linux) so they render above native child views (WebView).
//!
//! `show_context_menu` returns a [`MenuOutcome`] on every platform — the API
//! *shape* is unified, but when the outcome resolves is not. macOS / Windows
//! track the popup inside the run loop / message pump the main window already
//! owns, so they always answer `Ready` before returning. Linux drives a GTK
//! event loop of its own that must not be spun from inside winit's callback,
//! so it answers `Pending` and the caller pumps the returned handle once per
//! frame. Rationale: `docs/dev-guide/context-menu.md#네이티브-메뉴-api-cratestasty-platformsrcnative_menu`.

mod icon;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

pub use icon::MenuIcon;

#[cfg(target_os = "linux")]
pub use linux::show_context_menu;
#[cfg(target_os = "macos")]
pub use macos::show_context_menu;
#[cfg(windows)]
pub use windows::show_context_menu;

#[cfg(target_os = "linux")]
pub use linux::warn_if_menu_anchor_scale_premise_broken;

/// 이 배율 비교는 Linux/GDK용이다. 다른 백엔드는 별도 비교를 수행하지 않는다.
#[cfg(not(target_os = "linux"))]
pub fn warn_if_menu_anchor_scale_premise_broken(_winit_scale: f64) {}

/// Result of asking the platform to show a context menu.
pub enum MenuOutcome {
    /// GTK 메뉴를 열 수 없는 환경이다. 사용자가 닫은 경우와 구분한다.
    #[cfg(target_os = "linux")]
    Unavailable,
    /// The menu already ran to completion — selected item id, or `None` when
    /// dismissed (or when the menu could not be shown at all).
    Ready(Option<u32>),
    /// The menu is on screen and resolves later. The caller must keep the
    /// handle, [`MenuHandle::poll`] it once per frame, and act on the result
    /// when polling yields one.
    ///
    /// Linux 백엔드만 이 variant 를 만든다. 다른 플랫폼 빌드에서는 생성처가
    /// 없지만, 호출자(`view/main/redraw.rs`)가 플랫폼 분기 없이 하나의 match
    /// 로 처리하도록 타입에는 남겨 둔다.
    // 이유: 이 variant 를 만드는 것이 Linux 백엔드뿐이다(위) — 타입에 남겨 호출부 match 를 한 벌로 둔다.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Pending(MenuHandle),
}

/// 메뉴를 연 창 위를 우클릭해 메뉴를 닫은 누름. 메뉴가 포인터를 잡고 있어 winit에는 오지 않았다.
/// 좌표는 물리 픽셀의 화면 좌표다.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutsideSecondaryPress {
    pub x: f64,
    pub y: f64,
    /// 버튼이 아직 눌려 있다. 그 뗌은 winit이 받는다.
    pub held: bool,
}

/// 아직 결과를 받지 않은 메뉴 핸들. poll로 대기 중 이벤트를 처리하며 사용자 선택을 기다리지 않는다.
/// 플랫폼 이벤트 처리 자체의 실행 시간까지 제한하는 API는 아니다.
pub struct MenuHandle(HandleImpl);

enum HandleImpl {
    #[cfg(target_os = "linux")]
    Gtk(linux::GtkMenuHandle),
    /// 테스트 전용 시뮬레이션 — 디스플레이/GTK 없이 비동기 계약(폴링이 즉시
    /// 반환하고 N 프레임 뒤에 해소된다)을 헤드리스로 검증하기 위한 경로.
    #[cfg(any(test, feature = "test-support"))]
    Simulated {
        remaining_polls: u32,
        result: Option<u32>,
        #[cfg(target_os = "linux")]
        outside_press: Option<OutsideSecondaryPress>,
    },
    /// 위 variant 가 모두 `cfg` 로 빠지는 빌드 조합(비-Linux release)에서도
    /// 타입이 성립하도록 두는 자리표시자 — 구성 불가능하다.
    #[allow(dead_code)]
    Never(std::convert::Infallible),
}

impl MenuHandle {
    #[cfg(target_os = "linux")]
    pub(super) fn from_gtk(handle: linux::GtkMenuHandle) -> Self {
        Self(HandleImpl::Gtk(handle))
    }

    /// 헤드리스 테스트용 시뮬레이션 핸들 — `polls` 회까지는 `None`(미완)을,
    /// 그 다음 폴링에서 `result` 를 돌려준다. 테스트 빌드 외 미노출.
    #[cfg(any(test, feature = "test-support"))]
    pub fn debug_simulated(polls: u32, result: Option<u32>) -> Self {
        Self(HandleImpl::Simulated {
            remaining_polls: polls,
            result,
            #[cfg(target_os = "linux")]
            outside_press: None,
        })
    }

    /// 바깥 우클릭 `press`가 닫은 메뉴의 시뮬레이션 핸들. 다음 폴링에서 취소로 끝난다.
    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    pub fn debug_closed_by(press: OutsideSecondaryPress) -> Self {
        Self(HandleImpl::Simulated {
            remaining_polls: 0,
            result: None,
            outside_press: Some(press),
        })
    }

    /// 메뉴를 닫은 바깥 우클릭을 꺼낸다. [`MenuHandle::poll`]이 결과를 낸 뒤에 부른다.
    #[cfg(target_os = "linux")]
    pub fn take_outside_secondary_press(&mut self) -> Option<OutsideSecondaryPress> {
        match &mut self.0 {
            HandleImpl::Gtk(h) => h.take_outside_secondary_press(),
            #[cfg(any(test, feature = "test-support"))]
            HandleImpl::Simulated { outside_press, .. } => outside_press.take(),
            HandleImpl::Never(_) => unreachable!("HandleImpl::Never is unconstructible"),
        }
    }

    /// Service the menu once. `None` = still open (keep rendering frames),
    /// `Some(result)` = the menu closed and this is its outcome.
    pub fn poll(&mut self) -> Option<Option<u32>> {
        match &mut self.0 {
            #[cfg(target_os = "linux")]
            HandleImpl::Gtk(h) => h.poll(),
            #[cfg(any(test, feature = "test-support"))]
            HandleImpl::Simulated {
                remaining_polls,
                result,
                ..
            } => {
                if *remaining_polls > 0 {
                    *remaining_polls -= 1;
                    None
                } else {
                    Some(*result)
                }
            }
            HandleImpl::Never(_) => unreachable!("HandleImpl::Never is unconstructible"),
        }
    }

    /// Close the menu without a selection. The cancel still surfaces through
    /// the next [`MenuHandle::poll`], so completion keeps a single path.
    pub fn dismiss(&mut self) {
        match &mut self.0 {
            #[cfg(target_os = "linux")]
            HandleImpl::Gtk(h) => h.dismiss(),
            #[cfg(any(test, feature = "test-support"))]
            HandleImpl::Simulated {
                remaining_polls,
                result,
                ..
            } => {
                *remaining_polls = 0;
                *result = None;
            }
            HandleImpl::Never(_) => unreachable!("HandleImpl::Never is unconstructible"),
        }
    }
}

/// A single item in a native context menu.
///
/// `submenu`가 `Some`이면 하위 메뉴를 여는 부모 행이고, `None`이면 고를 수 있는 말단 행(또는 구분선)이다.
/// 깊이는 제한하지 않으며 모든 백엔드가 같은 계약을 지킨다.
///
/// - 고를 수 있는 말단 행의 id는 0이 아니고 하위 메뉴까지 통틀어 유일하다. 0은 구분선과 Windows의 취소가 쓴다.
/// - 부모 행은 선택 결과가 되지 않는다. 부모의 `id`와 `shortcut`은 읽지 않는다.
/// - 비활성 부모는 펼쳐지지 않으므로 그 아래 행도 고를 수 없다.
/// - 자식이 0개인 부모는 비활성으로 보인다([`MenuItem::is_active`]).
/// - 펼치는 방향은 OS가 정한다.
#[derive(Clone)]
pub struct MenuItem {
    /// Unique identifier returned when this item is selected.
    pub id: u32,
    /// Display label.
    pub label: String,
    /// Whether this item is enabled (grayed out if false).
    pub enabled: bool,
    /// 행에 마우스를 올리면 보이는 설명. 꺼진 행의 이유를 알리는 데 쓴다. Windows 팝업 메뉴는
    /// 항목 툴팁이 없어 보이지 않는다.
    pub tooltip: Option<String>,
    /// 같은 동작의 단축키. 메뉴는 표시만 하고 실행은 단축키 경로가 맡는다.
    pub shortcut: Option<MenuShortcut>,
    /// 단색 SVG 글리프. None이면 기존 텍스트 메뉴 표현을 유지한다.
    pub icon: Option<MenuIcon>,
    /// 이 행이 여는 하위 메뉴의 항목. None이면 하위 메뉴가 없는 행이다.
    pub submenu: Option<Vec<MenuItem>>,
}

/// 메뉴 항목 옆에 보일 단축키. macOS 는 `binding` 을 key equivalent 로 바꿔 AppKit 이 그리고,
/// 다른 OS 는 호출자가 만든 `display` 문자열을 항목 오른쪽에 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuShortcut {
    pub binding: String,
    pub display: String,
    pub parts: Vec<String>,
}

impl MenuItem {
    pub fn new(id: u32, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
            shortcut: None,
            tooltip: None,
            icon: None,
            submenu: None,
        }
    }

    pub fn disabled(id: u32, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: false,
            shortcut: None,
            tooltip: None,
            icon: None,
            submenu: None,
        }
    }

    /// 하위 메뉴를 여는 부모 행. 선택 결과가 되지 않으므로 id를 받지 않는다.
    pub fn submenu(label: impl Into<String>, items: Vec<MenuItem>) -> Self {
        Self {
            submenu: Some(items),
            ..Self::new(0, label)
        }
    }

    pub fn separator() -> Self {
        Self {
            id: 0,
            label: String::new(),
            enabled: false,
            shortcut: None,
            tooltip: None,
            icon: None,
            submenu: None,
        }
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// 단축키 표시를 붙인다.
    pub fn with_shortcut(mut self, shortcut: Option<MenuShortcut>) -> Self {
        self.shortcut = shortcut;
        self
    }

    /// 기존 label·enabled·tooltip·shortcut을 유지하며 아이콘을 붙인다.
    pub fn with_icon(mut self, icon: MenuIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 라벨이 빈 말단 행이 구분선이다. 하위 메뉴가 있으면 라벨이 비어도 부모 행이다.
    pub fn is_separator(&self) -> bool {
        self.label.is_empty() && self.submenu.is_none()
    }

    /// 화면에 활성으로 보이는 행인지. 자식이 0개인 부모는 `enabled`와 관계없이 비활성이다.
    pub fn is_active(&self) -> bool {
        self.enabled && self.submenu.as_ref().is_none_or(|items| !items.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 모의 핸들의 poll이 대기하지 않고 결과를 한 번만 반환하는지 확인한다.
    #[test]
    fn pending_menu_polls_return_immediately_until_resolved() {
        let mut handle = MenuHandle::debug_simulated(5, Some(42));
        let start = std::time::Instant::now();
        for i in 0..5 {
            assert_eq!(
                handle.poll(),
                None,
                "poll #{i} must report 'still open' without blocking"
            );
        }
        assert_eq!(handle.poll(), Some(Some(42)));
        // 6 회 폴링이 프레임 예산(8ms/프레임)을 통째로 넘길 이유가 없다 —
        // 블로킹 대기 루프가 되살아나면 여기서 깨진다.
        assert!(
            start.elapsed() < std::time::Duration::from_millis(100),
            "polling a pending menu must not block (took {:?})",
            start.elapsed()
        );
    }

    /// 바깥 클릭 dismiss 도 별도 반환 경로를 만들지 않고 다음 poll 로 해소된다.
    #[test]
    fn dismiss_resolves_through_poll_as_cancel() {
        let mut handle = MenuHandle::debug_simulated(3, Some(7));
        assert_eq!(handle.poll(), None);
        handle.dismiss();
        assert_eq!(handle.poll(), Some(None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_outside_press_that_closed_the_menu_is_taken_once() {
        let press = OutsideSecondaryPress {
            x: 40.0,
            y: 30.0,
            held: true,
        };
        let mut handle = MenuHandle::debug_closed_by(press);
        assert_eq!(handle.poll(), Some(None));
        assert_eq!(handle.take_outside_secondary_press(), Some(press));
        assert_eq!(handle.take_outside_secondary_press(), None);
        let mut other = MenuHandle::debug_simulated(0, Some(1));
        assert_eq!(other.poll(), Some(Some(1)));
        assert_eq!(other.take_outside_secondary_press(), None);
    }

    #[test]
    fn a_parent_without_children_is_inactive() {
        let parent = MenuItem::submenu("Move to", vec![MenuItem::new(1, "Work")]);
        assert!(parent.is_active());
        let disabled = MenuItem {
            enabled: false,
            ..parent
        };
        assert!(!disabled.is_active());
        assert!(!MenuItem::submenu("Move to", Vec::new()).is_active());
        assert!(MenuItem::new(1, "Work").is_active());
        assert!(!MenuItem::disabled(1, "Work").is_active());
    }

    #[test]
    fn a_parent_with_an_empty_label_is_not_a_separator() {
        let parent = MenuItem::submenu("", vec![MenuItem::new(7, "Child")]);
        assert!(!parent.is_separator());
        assert!(parent.is_active());
        assert!(MenuItem::separator().is_separator());
        assert!(MenuItem::new(1, "").is_separator());
        assert!(!MenuItem::new(1, "Child").is_separator());
    }

    #[test]
    fn ready_outcome_carries_selection_directly() {
        // 동기 해소 플랫폼(macOS/Windows)이 쓰는 경로 — 핸들 없이 값만 온다.
        match MenuOutcome::Ready(Some(3)) {
            MenuOutcome::Ready(v) => assert_eq!(v, Some(3)),
            _ => panic!("Ready must not carry a handle"),
        }
    }
}

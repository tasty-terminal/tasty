use super::*;
use crate::native_menu::{MenuIcon, MenuShortcut};
use tasty_type_appearance::theme::SIZING;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetMenuItemCount, GetMenuItemID, GetMenuItemInfoW,
    GetMenuState, GetSubMenu, IsMenu, MENUITEMINFOW, MF_BYPOSITION, MIIM_BITMAP, PostMessageW,
    TPM_RETURNCMD, TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE, WM_KEYDOWN,
};
use windows::core::w;

/// Win32 가상 키 코드. 이 크레이트는 키보드 API feature를 켜지 않는다.
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_LEFT: usize = 0x25;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;

/// 시험 스레드가 만든 보이지 않는 윈도우.
struct TestWindow(HWND);

impl TestWindow {
    fn new() -> Self {
        // SAFETY: 내장 STATIC 클래스로 보이지 않는 독립 윈도우를 만든다.
        Self(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("menu tree test"),
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        })
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: 이 시험 스레드에서 만든 윈도우만 파괴한다.
        unsafe { DestroyWindow(self.0).unwrap() };
    }
}

fn icon() -> MenuIcon {
    MenuIcon::from_svg(tasty_icons::FOLDER_OPEN.svg, SIZING.icon_glyph_size_md)
}

fn items() -> Vec<MenuItem> {
    vec![
        MenuItem::new(1, "Rename"),
        MenuItem::submenu(
            "Move to",
            vec![
                MenuItem::new(11, "First")
                    .with_icon(icon())
                    .with_shortcut(Some(MenuShortcut {
                        binding: "ctrl+o".into(),
                        display: "Ctrl+O".into(),
                        parts: vec!["Ctrl".into(), "O".into()],
                    })),
                MenuItem::separator(),
                MenuItem::disabled(12, "Disabled child"),
                MenuItem::submenu("Nested", vec![MenuItem::new(21, "Deep")]),
            ],
        )
        .with_icon(icon()),
        MenuItem {
            enabled: false,
            ..MenuItem::submenu("Disabled parent", vec![MenuItem::new(31, "Unreachable")])
        },
        MenuItem::submenu("Empty parent", Vec::new()),
    ]
}

fn bitmap_at(menu: HMENU, position: u32) -> HBITMAP {
    let mut info = MENUITEMINFOW {
        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_BITMAP,
        ..Default::default()
    };
    // SAFETY: 살아 있는 메뉴와 쓰기 가능한 구조체를 넘긴다.
    unsafe { GetMenuItemInfoW(menu, position, true, &mut info).unwrap() };
    info.hbmpItem
}

fn grayed(menu: HMENU, position: u32) -> bool {
    // SAFETY: 살아 있는 메뉴의 상태만 읽는다. 하위 메뉴 행은 상위 바이트에 항목 수가 들어 있다.
    let state = unsafe { GetMenuState(menu, position, MF_BYPOSITION) };
    state & MF_GRAYED.0 != 0
}

#[test]
fn submenus_icons_and_states_are_attached_and_destroyed_together() {
    let window = TestWindow::new();
    let menu = PopupMenu::build(window.0, &items()).unwrap();
    let root = menu.handle();
    // SAFETY: menu가 살아 있는 동안 메뉴 구조만 읽는다.
    let (sub, nested) = unsafe {
        assert_eq!(GetMenuItemCount(Some(root)), 4);
        assert_eq!(GetMenuItemID(root, 0), 1);
        assert!(GetSubMenu(root, 0).is_invalid());
        let sub = GetSubMenu(root, 1);
        assert_eq!(GetMenuItemCount(Some(sub)), 4);
        assert_eq!(GetMenuItemID(sub, 0), 11);
        let nested = GetSubMenu(sub, 3);
        assert_eq!(GetMenuItemID(nested, 0), 21);
        (sub, nested)
    };
    let states = [0, 1, 2, 3].map(|i| grayed(root, i));
    assert_eq!(states, [false, false, true, true]);
    assert!(grayed(sub, 2));
    assert!(bitmap_at(root, 0).is_invalid(), "icon-less row");
    assert!(!bitmap_at(root, 1).is_invalid(), "parent row icon");
    assert!(!bitmap_at(sub, 0).is_invalid(), "child row icon");
    assert_eq!(menu.parts.bitmaps.len(), 2);
    drop(menu);
    for handle in [root, sub, nested] {
        // SAFETY: 핸들 값이 아직 메뉴인지만 묻는다.
        assert!(!unsafe { IsMenu(handle) }.as_bool());
    }
}

/// 연결에 실패한 하위 메뉴는 최상위 메뉴가 파괴하지 않으므로 바로 해제돼야 한다.
#[test]
fn a_submenu_that_cannot_be_attached_is_destroyed() {
    let window = TestWindow::new();
    let mut menu = PopupMenu::build(window.0, &[]).unwrap();
    let dead = PopupMenu::build(window.0, &[]).unwrap().handle();
    let parent = &items()[1];
    // SAFETY: 인자가 없는 생성 호출이다. 아래 연결 실패 경로가 이 메뉴를 파괴한다.
    let submenu = unsafe { CreatePopupMenu().unwrap() };
    menu.parts.fill(submenu, parent.submenu.as_ref().unwrap());
    // SAFETY: 살아 있는 하위 메뉴의 구조만 읽는다.
    let nested = unsafe { GetSubMenu(submenu, 3) };
    // SAFETY: 핸들 값이 아직 메뉴인지만 묻는다.
    let alive = |handle: HMENU| unsafe { IsMenu(handle) }.as_bool();
    assert!(alive(submenu) && alive(nested) && !alive(dead));

    assert!(
        menu.parts
            .attach_submenu(dead, parent, submenu, MF_ENABLED)
            .is_err()
    );
    assert!(!alive(submenu) && !alive(nested));
    assert!(!menu.parts.destroy_failed);

    // 행을 추가하는 경로도 같은 실패를 알리고 위치를 차지하지 않는다.
    assert!(!menu.parts.append(dead, parent, 0));
}

/// 메뉴의 모달 루프가 읽도록 키 메시지를 미리 넣고 실제로 연다.
/// 실행: cargo test -p tasty-platform --lib --features gui -- --ignored --test-threads=1 native_menu::windows
#[test]
#[ignore]
fn keyboard_selection_returns_the_child_id() {
    let track = |keys: &[usize]| {
        let window = TestWindow::new();
        let menu = PopupMenu::build(window.0, &items()).unwrap();
        // SAFETY: 이 스레드가 만든 윈도우와 메뉴를 쓴다. 마지막 Esc들이 메뉴를 반드시 닫는다.
        unsafe {
            for key in keys.iter().chain(&[VK_ESCAPE; 4]) {
                PostMessageW(Some(window.0), WM_KEYDOWN, WPARAM(*key), LPARAM(0)).unwrap();
            }
            TrackPopupMenu(menu.handle(), TPM_RETURNCMD, 0, 0, Some(0), window.0, None).0
        }
    };
    let to_parent = [VK_DOWN, VK_DOWN];
    assert_eq!(track(&[VK_DOWN, VK_RETURN]), 1);
    assert_eq!(
        track(&[&to_parent[..], &[VK_RIGHT, VK_RETURN]].concat()),
        11
    );
    assert_eq!(
        track(&[&to_parent[..], &[VK_RIGHT, VK_LEFT, VK_RIGHT, VK_RETURN]].concat()),
        11
    );
    assert_eq!(track(&to_parent), 0);
}

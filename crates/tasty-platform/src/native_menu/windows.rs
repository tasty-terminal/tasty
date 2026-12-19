//! Windows native context menu using Win32 CreatePopupMenu + TrackPopupMenu.

// 이유: 메뉴 생성·표시·해제를 Win32 FFI 호출 한 묶음으로 처리한다.
// 안전한 래퍼로 나누면 파일 단위 lint 면제를 다시 검토한다.
#![allow(clippy::multiple_unsafe_ops_per_block)]

#[path = "windows_icon.rs"]
mod icon;
#[path = "windows_tree.rs"]
mod tree;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{MenuItem, MenuOutcome};

/// Always resolves to `MenuOutcome::Ready` — `TrackPopupMenu` runs its own
/// modal loop on the message pump the window already owns, so it returns only
/// once the user has selected or dismissed. The `Pending` arm of the shared
/// contract exists for the Linux/GTK backend and is never taken here
/// (`docs/dev-guide/context-menu.md#네이티브-메뉴-api-cratestasty-platformsrcnative_menu`).
pub fn show_context_menu(
    window: &impl HasWindowHandle,
    x: f64,
    y: f64,
    items: &[MenuItem],
) -> MenuOutcome {
    MenuOutcome::Ready(show_context_menu_sync(window, x, y, items))
}

fn show_context_menu_sync(
    window: &impl HasWindowHandle,
    x: f64,
    y: f64,
    items: &[MenuItem],
) -> Option<u32> {
    let hwnd = match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(w) => HWND(w.hwnd.get() as *mut std::ffi::c_void),
        _ => return None,
    };

    // 메뉴·라벨·아이콘은 이 값이 함께 소유하고 TrackPopupMenu가 돌아온 뒤 Drop에서 해제한다.
    let menu = tree::PopupMenu::build(hwnd, items)
        .inspect_err(|e| tracing::warn!("native context menu: {e}"))
        .ok()?;

    // SAFETY: 네이티브 컨텍스트 메뉴는 winit 윈도우의 main thread (winit event loop)
    // 에서만 호출된다 (PendingNativeMenu 패턴, docs/dev-guide/context-menu.md 참조).
    // hwnd는 위에서 RawWindowHandle::Win32에서 가져온 활성 윈도우 핸들이고, 메뉴 핸들은
    // `menu`가 이 블록 뒤까지 소유한다.
    unsafe {
        // Convert client coordinates to screen coordinates.
        let mut pt = POINT {
            x: x as i32,
            y: y as i32,
        };
        if !windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt).as_bool() {
            tracing::warn!("ClientToScreen failed: {}", std::io::Error::last_os_error());
        }

        let selected = TrackPopupMenu(
            menu.handle(),
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );

        // TPM_RETURNCMD는 하위 메뉴에서 고른 항목의 id도 돌려준다. 부모 행은 고를 수 없다.
        let id = selected.0 as u32;
        if id == 0 { None } else { Some(id) }
    }
}

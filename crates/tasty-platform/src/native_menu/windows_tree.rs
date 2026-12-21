//! 하위 메뉴까지 포함한 Win32 메뉴 하나와, 메뉴가 빌려 쓰는 라벨·아이콘의 소유권.

// 이유: 메뉴 한 개를 만들고 해제하는 Win32 호출 묶음이다. 호출마다 같은 안전 근거를 쓴다.
#![allow(clippy::multiple_unsafe_ops_per_block)]

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MENU_ITEM_FLAGS, MF_ENABLED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING,
};
use windows::core::PCWSTR;

use super::super::MenuItem;
use super::icon::MenuBitmap;

/// 최상위 메뉴와 그에 연결된 하위 메뉴 전부. 라벨과 bitmap은 메뉴를 모두 파괴한 뒤 해제하고,
/// 파괴에 실패하면 해제하지 않는다.
pub(super) struct PopupMenu {
    root: HMENU,
    parts: Parts,
}

/// 메뉴가 가리키는 자료. Win32의 문서화되지 않은 내부 복사 관례에 기대지 않고 메뉴보다 오래 둔다.
struct Parts {
    hwnd: HWND,
    labels: Vec<Vec<u16>>,
    bitmaps: Vec<MenuBitmap>,
    /// 파괴하지 못한 메뉴가 라벨과 bitmap을 계속 가리킬 수 있다.
    destroy_failed: bool,
}

impl PopupMenu {
    pub(super) fn build(hwnd: HWND, items: &[MenuItem]) -> windows::core::Result<Self> {
        // SAFETY: 인자가 없는 생성 호출이며 실패는 Err로 받는다.
        let root = unsafe { CreatePopupMenu()? };
        let mut menu = Self {
            root,
            parts: Parts {
                hwnd,
                labels: Vec::new(),
                bitmaps: Vec::new(),
                destroy_failed: false,
            },
        };
        menu.parts.fill(root, items);
        Ok(menu)
    }

    pub(super) fn handle(&self) -> HMENU {
        self.root
    }
}

impl Drop for PopupMenu {
    fn drop(&mut self) {
        // DestroyMenu는 연결된 하위 메뉴도 함께 파괴한다.
        self.parts.destroy(self.root);
        if self.parts.destroy_failed {
            // 남은 메뉴가 빌린 라벨과 bitmap을 계속 가리킬 수 있어 조기 해제를 피한다.
            std::mem::forget(std::mem::take(&mut self.parts.labels));
            std::mem::forget(std::mem::take(&mut self.parts.bitmaps));
        }
    }
}

impl Parts {
    fn destroy(&mut self, menu: HMENU) {
        // SAFETY: 이 묶음이 만들었고 다른 메뉴에 연결되지 않은 메뉴를 한 번만 파괴한다.
        if let Err(e) = unsafe { DestroyMenu(menu) } {
            tracing::warn!("DestroyMenu failed: {e}");
            self.destroy_failed = true;
        }
    }

    fn fill(&mut self, menu: HMENU, items: &[MenuItem]) {
        // 추가에 실패한 행은 건너뛰므로 실제로 들어간 행 수가 다음 행의 위치다.
        let mut position = 0;
        for item in items {
            if self.append(menu, item, position) {
                position += 1;
            }
        }
    }

    fn append(&mut self, menu: HMENU, item: &MenuItem, position: u32) -> bool {
        if item.is_separator() {
            // SAFETY: menu는 이 묶음이 소유한 살아 있는 메뉴이고 구분선은 문자열을 읽지 않는다.
            let added = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
            if let Err(e) = &added {
                tracing::warn!("AppendMenuW separator failed: {e}");
            }
            return added.is_ok();
        }
        let state = if item.is_active() {
            MF_ENABLED
        } else {
            MF_GRAYED
        };
        let added = match &item.submenu {
            Some(children) => self.append_parent(menu, item, children, state),
            None => self.append_text(menu, MF_STRING | state, item.id as usize, item_text(item)),
        };
        if let Err(e) = added {
            tracing::warn!("AppendMenuW item '{}' failed: {e}", item.label);
            return false;
        }
        if let Some(glyph) = item.icon {
            match MenuBitmap::new(glyph, self.hwnd, item.is_active())
                .and_then(|bitmap| bitmap.attach(menu, position))
            {
                Ok(bitmap) => self.bitmaps.push(bitmap),
                Err(e) => tracing::warn!("native menu icon: {e}"),
            }
        }
        true
    }

    fn append_parent(
        &mut self,
        menu: HMENU,
        item: &MenuItem,
        children: &[MenuItem],
        state: MENU_ITEM_FLAGS,
    ) -> windows::core::Result<()> {
        // SAFETY: 인자가 없는 생성 호출이며 실패는 Err로 받는다.
        let submenu = unsafe { CreatePopupMenu()? };
        self.fill(submenu, children);
        self.attach_submenu(menu, item, submenu, state)
    }

    /// `submenu`를 `menu`의 새 행에 연결한다. 실패하면 `submenu`를 파괴한다.
    fn attach_submenu(
        &mut self,
        menu: HMENU,
        item: &MenuItem,
        submenu: HMENU,
        state: MENU_ITEM_FLAGS,
    ) -> windows::core::Result<()> {
        // MF_POPUP 항목은 id 자리에 하위 메뉴 핸들을 받는다.
        let added = self.append_text(
            menu,
            MF_POPUP | MF_STRING | state,
            submenu.0 as usize,
            item.label.clone(),
        );
        if added.is_err() {
            // 연결하지 못한 하위 메뉴는 최상위 메뉴와 함께 파괴되지 않는다.
            self.destroy(submenu);
        }
        added
    }

    fn append_text(
        &mut self,
        menu: HMENU,
        flags: MENU_ITEM_FLAGS,
        id: usize,
        text: String,
    ) -> windows::core::Result<()> {
        // null로 끝나는 UTF-16. 바깥 Vec이 늘어나도 각 문자열의 버퍼는 움직이지 않는다.
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let text = PCWSTR(wide.as_ptr());
        self.labels.push(wide);
        // SAFETY: menu는 이 묶음이 소유한 살아 있는 메뉴이고 text는 labels가 메뉴 파괴 뒤까지 보관한다.
        unsafe { AppendMenuW(menu, flags, id, text) }
    }
}

/// 탭 뒤 글자는 Win32 메뉴가 항목 오른쪽 단축키 열에 그린다.
fn item_text(item: &MenuItem) -> String {
    match &item.shortcut {
        Some(shortcut) => format!("{}\t{}", item.label, shortcut.display),
        None => item.label.clone(),
    }
}

#[cfg(test)]
#[path = "tests/windows_tree_tests.rs"]
mod tests;

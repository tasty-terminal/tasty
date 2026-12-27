//! 메뉴가 grab으로 받은 바깥 우클릭. grab이 있는 동안의 누름은 winit에 오지 않으므로 누른 자리를 남겨
//! 호출자가 그 자리의 우클릭으로 다시 처리하게 한다.

use std::cell::Cell;
use std::os::raw::c_ulong;
use std::rc::Rc;

use gtk::gdk;
use gtk::gdk::ffi::GDK_BUTTON_SECONDARY;
use gtk::glib::Cast;
use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use x11_dl::xlib;

use super::super::OutsideSecondaryPress;
use crate::x11_errors::ErrorTrap;

/// 메뉴를 연 창과, 그 창 위에서 메뉴를 닫은 우클릭의 자리(물리 화면 좌표).
#[derive(Clone)]
pub(super) struct OutsidePress {
    display: gdkx11::X11Display,
    owner: c_ulong,
    at: Rc<Cell<Option<(f64, f64)>>>,
}

impl OutsidePress {
    pub(super) fn new(display: &gdkx11::X11Display, owner: c_ulong) -> Self {
        Self {
            display: display.clone(),
            owner,
            at: Rc::default(),
        }
    }

    /// 메뉴 밖을 누른 사건을 받는다. 메뉴를 연 창이 그 자리의 맨 위 창일 때만 남긴다. 다른 앱의 창이 가린 자리를
    /// 누른 것이면 메뉴만 닫힌다.
    pub(super) fn note(&self, event: &gdk::EventButton, scale: i32) {
        if event.button() != GDK_BUTTON_SECONDARY as u32 {
            return;
        }
        let (x, y) = event.root();
        let at = (x * f64::from(scale), y * f64::from(scale));
        if self.owner_is_topmost_at(at) {
            self.at.set(Some(at));
        }
    }

    /// 남긴 누름을 꺼낸다. grab을 푼 뒤에 불러야 `held`가 winit에 올 뗌을 뜻한다.
    pub(super) fn take(&self) -> Option<OutsideSecondaryPress> {
        let (x, y) = self.at.take()?;
        let held = self.secondary_held();
        Some(OutsideSecondaryPress { x, y, held })
    }

    fn secondary_held(&self) -> bool {
        let display = self.display.upcast_ref::<gdk::Display>();
        let pointer = display.default_seat().and_then(|seat| seat.pointer());
        let root = display.default_screen().root_window();
        let (Some(pointer), Some(root)) = (pointer, root) else {
            return false;
        };
        let (_, _, _, state) = root.device_position(&pointer);
        state.contains(gdk::ModifierType::BUTTON3_MASK)
    }

    /// 루트에서 그 자리의 자식 창을 따라 내려가 `owner`를 만나는지 본다. 창 관리자의 장식 창이 사이에 있을 수 있다.
    fn owner_is_topmost_at(&self, (x, y): (f64, f64)) -> bool {
        let Ok(lib) = xlib::Xlib::open().inspect_err(|e| {
            tracing::warn!("native context menu: Xlib::open: {e}");
        }) else {
            return false;
        };
        // SAFETY: display는 살아 있는 X11 GDK 디스플레이이고 GDK 스레드에서 부른다.
        let display: *mut xlib::Display =
            unsafe { gdkx11::ffi::gdk_x11_display_get_xdisplay(self.display.to_glib_none().0) }
                .cast();
        // SAFETY: 위에서 얻은 열린 연결이다.
        let root = unsafe { (lib.XDefaultRootWindow)(display) };
        // 내려가는 사이 창이 사라지면 서버가 오류를 낸다. 그때는 자식이 없는 것으로 끝난다.
        let trap = ErrorTrap::open(&lib, display);
        let mut window = root;
        let found = loop {
            let (mut to_x, mut to_y, mut child) = (0, 0, 0);
            // SAFETY: 같은 연결이고 출력 인자는 지역 변수다. 없는 창의 오류는 trap이 받는다.
            let ok = unsafe {
                (lib.XTranslateCoordinates)(
                    display, root, window, x as i32, y as i32, &mut to_x, &mut to_y, &mut child,
                )
            };
            if ok == 0 || child == 0 {
                break false;
            }
            if child == self.owner {
                break true;
            }
            window = child;
        };
        // 창이 사라진 오류는 이미 `found`에 반영됐다.
        let _gone = trap.end_replied();
        found
    }
}

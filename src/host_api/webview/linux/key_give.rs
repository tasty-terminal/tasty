//! X11 에서 키 쥘 곳 WebView 에 OS 키 포커스를 준다. 확인과 변경 사이에 다른 클라이언트가 포커스를 가져가는 경합을
//! 서버 보호(`XGrabServer`)로 막고, 그 구간의 요청 오류는 그 연결·그 요청 범위의 것만 이 요청의 실패로 본다.
//! 계약: `docs/design/systems/webview.md`.

use std::os::raw::{c_int, c_ulong};
use std::sync::Mutex;

use gtk::prelude::*;
use x11_dl::xlib;

use crate::webview::{GiveOutcome, GiveRefusal, KeyMap, WindowSample};

/// X focus 조회의 특수값. 0 은 None(키가 버려짐), 1 은 PointerRoot(포인터 아래 창이 받음)다.
const FOCUS_POINTER_ROOT: c_ulong = 1;

type ErrorHandler = unsafe extern "C" fn(*mut xlib::Display, *mut xlib::XErrorEvent) -> c_int;

/// 열린 오류 칸. 그 연결의 요청 번호 `start` 이후 오류만 이 칸의 것이다.
struct Slot {
    display: usize,
    start: c_ulong,
    previous: Option<ErrorHandler>,
    caught: bool,
}

static SLOT: Mutex<Option<Slot>> = Mutex::new(None);

/// 열린 오류 칸을 잠근다. 칸은 값 하나라 poison 을 복구해도 불변식이 남는다.
fn slot() -> std::sync::MutexGuard<'static, Option<Slot>> {
    static POISONED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    crate::poison::recover_mutex(SLOT.lock(), "X error trap slot", &POISONED)
}

/// 칸에 맞는 오류는 기록하고, 맞지 않는 오류는 칸을 열 때 있던 처리기로 넘긴다.
unsafe extern "C" fn trap_handler(
    display: *mut xlib::Display,
    event: *mut xlib::XErrorEvent,
) -> c_int {
    let previous = {
        let mut slot = slot();
        let Some(slot) = slot.as_mut() else {
            return 0;
        };
        // SAFETY: Xlib 이 넘긴 오류 사건은 이 호출 동안 유효하다.
        let serial = unsafe { (*event).serial };
        if slot.display == display as usize && serial >= slot.start {
            slot.caught = true;
            return 0;
        }
        slot.previous
    };
    match previous {
        // SAFETY: 칸을 열 때 Xlib 이 돌려준 처리기에 같은 인자를 넘긴다.
        Some(handler) => unsafe { handler(display, event) },
        None => 0,
    }
}

/// 이 연결에서 다음에 보낼 요청부터 `end` 까지의 X 오류를 잡는다. 칸이 열린 동안 프로세스의 Xlib 오류 처리기를
/// 바꾼다. 열린 동안에는 다른 연결을 읽지 않는다(호출자가 GDK·GTK 를 부르지 않는다).
pub(super) struct ErrorTrap<'a> {
    xlib: &'a xlib::Xlib,
    display: *mut xlib::Display,
}

impl<'a> ErrorTrap<'a> {
    pub(super) fn open(xlib: &'a xlib::Xlib, display: *mut xlib::Display) -> Self {
        // SAFETY: display 는 호출자가 가진 유효한 연결이고 생성 스레드에서 부른다.
        let start = unsafe { (xlib.XNextRequest)(display) };
        // SAFETY: 생성 스레드에서만 부르며 끝(`end`)에서 이전 처리기로 되돌린다.
        let previous = unsafe { (xlib.XSetErrorHandler)(Some(trap_handler)) };
        *slot() = Some(Slot {
            display: display as usize,
            start,
            previous,
            caught: false,
        });
        Self { xlib, display }
    }

    /// 보낸 요청을 서버가 모두 처리하게 한 뒤 칸을 닫는다. 칸에 든 오류가 있었으면 참이다.
    pub(super) fn end(self) -> bool {
        let caught = self.close(true);
        std::mem::forget(self);
        caught
    }

    /// 칸 안의 마지막 요청이 응답을 기다리는 요청이었을 때 칸을 닫는다. 응답을 받으며 그 요청까지의 오류가 이미
    /// 처리기에 왔으므로 서버를 다시 기다리지 않는다.
    fn end_replied(self) -> bool {
        let caught = self.close(false);
        std::mem::forget(self);
        caught
    }

    fn close(&self, sync: bool) -> bool {
        if sync {
            // SAFETY: 같은 연결·스레드다. 남은 요청의 오류를 이 칸에서 받는다.
            unsafe {
                (self.xlib.XSync)(self.display, 0);
            }
        }
        let slot = slot().take();
        if let Some(slot) = &slot {
            // SAFETY: 생성 스레드에서 칸을 열 때의 처리기로 되돌린다.
            unsafe {
                (self.xlib.XSetErrorHandler)(slot.previous);
            }
        }
        slot.is_some_and(|s| s.caught)
    }
}

impl Drop for ErrorTrap<'_> {
    fn drop(&mut self) {
        // `end` 없이 끝난 경로(되감기)다. 처리기만 되돌리고 잡은 오류는 볼 호출자가 없다.
        let _ = self.close(true);
    }
}

/// 서버 보호 구간. 어느 경로로 끝나도 서버를 놓고 그 요청을 바로 서버에 보낸다.
pub(super) struct ServerGrab<'a> {
    xlib: &'a xlib::Xlib,
    display: *mut xlib::Display,
}

impl<'a> ServerGrab<'a> {
    pub(super) fn take(xlib: &'a xlib::Xlib, display: *mut xlib::Display) -> Self {
        // SAFETY: 유효한 연결·생성 스레드. Drop 이 놓는다.
        unsafe {
            (xlib.XGrabServer)(display);
        }
        Self { xlib, display }
    }
}

impl Drop for ServerGrab<'_> {
    fn drop(&mut self) {
        // SAFETY: 같은 연결·스레드에서 잡은 서버를 놓는다. 놓는 요청이 버퍼에 남으면 다른 클라이언트가 계속 기다린다.
        unsafe {
            (self.xlib.XUngrabServer)(self.display);
            (self.xlib.XFlush)(self.display);
        }
    }
}

/// GDK does not track activation for our foreign X11 toplevel. Deliver the native
/// ownership transition to the widget so WebKit also focuses its input method.
pub(super) fn set_embedded_focus(toplevel: &gtk::Window, focused: bool) {
    use gtk::glib::translate::{ToGlibPtr, ToGlibPtrMut};
    if toplevel.has_toplevel_focus() == focused {
        return;
    }
    let Some(window) = toplevel.window() else {
        return;
    };
    let mut event = gtk::gdk::Event::new(gtk::gdk::EventType::FocusChange);
    // SAFETY: event was allocated as GDK_FOCUS_CHANGE. GDK owns the window
    // reference in the event until it is freed after synchronous delivery.
    unsafe {
        let raw: *mut gtk::gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
        (*raw).focus_change.window = window.to_glib_full();
        (*raw).focus_change.in_ = i16::from(focused);
    }
    toplevel.event(&event);
}

impl super::PlatformWebView {
    /// 키 쥘 곳이 된 이 WebView 에 OS 키 포커스를 준다. 서버를 잡은 채 보임·창 소유를 확인하고, WebView 위젯의 GDK
    /// 창(GDK 가 키 사건을 고른 창, 그 X 자식 창 안에 있다)에 X focus 를 준 뒤 다시 확인한다. Tasty 창이 X focus 를
    /// 갖지 않으면 주지 않는다.
    pub fn give_keyboard_focus(&self) -> GiveOutcome {
        self.assert_origin_thread();
        // 서버를 잡기 전에 GDK 를 묻는다. 잡은 동안 GDK 연결은 서버를 기다린다.
        let Some(target) = self.webview.window().and_then(|w| {
            w.downcast::<gdkx11::X11Window>()
                .ok()
                .map(|w| w.xid() as c_ulong)
        }) else {
            return GiveOutcome::Refused(GiveRefusal::NotViewable);
        };
        let display = self.x11_display as *mut xlib::Display;
        let trap = ErrorTrap::open(&self.xlib, display);
        let outcome = {
            let _grab = ServerGrab::take(&self.xlib, display);
            self.give_while_grabbed(display, target)
        };
        let failed = trap.end();
        match outcome {
            GiveOutcome::Given | GiveOutcome::Refused(GiveRefusal::Raced) if failed => {
                GiveOutcome::Refused(GiveRefusal::Failed)
            }
            GiveOutcome::Given => {
                set_embedded_focus(&self.gtk_window, true);
                self.key_replay.focus_given();
                GiveOutcome::Given
            }
            other => other,
        }
    }

    fn give_while_grabbed(&self, display: *mut xlib::Display, target: c_ulong) -> GiveOutcome {
        // SAFETY: zeroed 는 out 구조체의 초기값이고 Xlib 이 채운다.
        let mut attrs: xlib::XWindowAttributes = unsafe { std::mem::zeroed() };
        // SAFETY: 유효한 연결과 이 WebView 의 X 창. 실패하면 0 이다.
        let ok = unsafe { (self.xlib.XGetWindowAttributes)(display, self.x11_window, &mut attrs) };
        if ok == 0 || attrs.map_state != xlib::IsViewable {
            return GiveOutcome::Refused(GiveRefusal::NotViewable);
        }
        if !self.focus_within(self.x11_focus(), self.parent_x11_window) {
            return GiveOutcome::Refused(GiveRefusal::NotActive);
        }
        // SAFETY: 유효한 연결과 서버에 있는 창(GDK 가 만든 그 WebView 의 창).
        unsafe {
            (self.xlib.XSetInputFocus)(display, target, xlib::RevertToParent, xlib::CurrentTime);
        }
        if self.focus_within(self.x11_focus(), self.x11_window) {
            GiveOutcome::Given
        } else {
            GiveOutcome::Refused(GiveRefusal::Raced)
        }
    }

    /// 이 WebView 를 가진 Tasty 창이 X focus 를 가졌는지. 창 단위 관측이라 자식↔부모 전환에도 `Owned` 다.
    pub fn window_sample(&self) -> WindowSample {
        self.assert_origin_thread();
        let focus = self.x11_focus();
        if focus <= FOCUS_POINTER_ROOT {
            WindowSample::Unknown
        } else if self.focus_within(focus, self.parent_x11_window) {
            WindowSample::Owned
        } else {
            WindowSample::NotOwned
        }
    }

    /// X 서버의 지금 키 상태(`XQueryKeymap`, 한 왕복). 요청 오류면 `None` 이다.
    pub fn key_map(&self) -> Option<KeyMap> {
        self.assert_origin_thread();
        let display = self.x11_display as *mut xlib::Display;
        let mut keys = [0u8; 32];
        let trap = ErrorTrap::open(&self.xlib, display);
        // SAFETY: 유효한 연결(생성 스레드), out 인자는 Xlib 이 정한 32 바이트 배열이다(c_char 와 u8 은 크기가 같다).
        unsafe {
            (self.xlib.XQueryKeymap)(display, keys.as_mut_ptr().cast());
        }
        if trap.end_replied() {
            return None;
        }
        Some(KeyMap(keys))
    }

    fn x11_focus(&self) -> c_ulong {
        let mut focus: c_ulong = 0;
        let mut revert: c_int = 0;
        // SAFETY: 유효한 연결(생성 스레드), out 인자는 살아 있는 스택 변수다.
        unsafe {
            (self.xlib.XGetInputFocus)(self.x11_display as _, &mut focus, &mut revert);
        }
        focus
    }

    /// `focus` 가 `top` 이거나 그 자손인지. None·PointerRoot 는 거짓이다.
    fn focus_within(&self, focus: c_ulong, top: c_ulong) -> bool {
        if focus <= FOCUS_POINTER_ROOT {
            return false;
        }
        let mut w = focus;
        // 손상된 부모 관계에서 무한 순회하지 않도록 깊이를 제한한다.
        for _ in 0..32 {
            if w == top {
                return true;
            }
            match self.x11_parent_of(w) {
                Some(parent) if parent != 0 && parent != w => w = parent,
                _ => return false,
            }
        }
        false
    }
}

/// GDK 연결을 X 서버와 맞춘다(`gdk_display_sync`, 한 왕복). 서버가 이미 처리한 사건이 GDK 대기열에 들어와 바로 뒤의
/// GTK 펌프가 처리한다. GTK 를 초기화하지 않았으면 아무것도 하지 않는다.
pub fn sync_gdk_with_server() {
    if gtk::is_initialized_main_thread()
        && let Some(display) = gtk::gdk::Display::default()
    {
        display.sync();
    }
}

//! 시험 창에 실제 X11 키를 넣는다. XTest 가짜 키는 X 서버가 실제 키보드 입력처럼 포커스 창에 보내므로, winit 이
//! 만드는 `KeyboardInput`·`ModifiersChanged` 가 사용자 입력과 같은 경로로 온다(합성 표지 없음). 키보드 포커스는
//! `XSetInputFocus` 로 준다. 창 관리자가 없는 격리 디스플레이에서 창에 포커스를 주는 방법이다.

use std::ffi::CString;
use std::os::raw::c_ulong;

use x11_dl::xlib::{self, Xlib};
use x11_dl::xtest::Xf86vmode;

pub(super) struct XKeys {
    xlib: Xlib,
    xtest: Xf86vmode,
    display: *mut xlib::Display,
}

impl XKeys {
    /// winit 과 다른 X 연결을 연다. 오류 처리기는 프로세스 전역이라 바꾸지 않는다(winit 의 처리기를 덮지 않는다). 그래서
    /// 오류가 날 수 있는 요청(보이지 않는 창에 포커스 주기)은 보내기 전에 조건을 확인한다.
    pub(super) fn open() -> Self {
        let xlib = Xlib::open().expect("libX11");
        let xtest = Xf86vmode::open().expect("libXtst (XTest) on the test display");
        // SAFETY: XOpenDisplay 에 null 을 주면 DISPLAY 를 연다. 결과는 아래에서 null 인지 확인한다.
        let display = unsafe { (xlib.XOpenDisplay)(std::ptr::null()) };
        assert!(!display.is_null(), "the test DISPLAY does not open");
        let keys = Self {
            xlib,
            xtest,
            display,
        };
        let (mut event, mut error, mut major, mut minor) = (0, 0, 0, 0);
        // SAFETY: display 는 위에서 연 살아 있는 연결이고 인자는 쓸 수 있는 지역 변수다.
        let present = unsafe {
            (keys.xtest.XTestQueryExtension)(
                keys.display,
                &mut event,
                &mut error,
                &mut major,
                &mut minor,
            )
        };
        assert_ne!(present, 0, "the test display has no XTEST extension");
        keys
    }

    /// 창이 보이는 상태(`IsViewable`)면 키보드 포커스를 그 창에 준다. 보였는지를 돌려준다.
    pub(super) fn focus_if_viewable(&self, window: c_ulong) -> bool {
        // SAFETY: 구조체는 Xlib 가 채우는 평범한 C 구조체라 0 으로 시작해도 된다.
        let mut attrs: xlib::XWindowAttributes = unsafe { std::mem::zeroed() };
        // SAFETY: display 는 살아 있고 window 는 winit 이 만든 창이다. 창이 없으면 0 을 돌려준다.
        let got = unsafe { (self.xlib.XGetWindowAttributes)(self.display, window, &mut attrs) };
        if got == 0 || attrs.map_state != xlib::IsViewable {
            return false;
        }
        // SAFETY: 보이는 창에 대한 포커스 요청이라 BadMatch 가 나지 않는다.
        unsafe {
            (self.xlib.XSetInputFocus)(
                self.display,
                window,
                xlib::RevertToParent,
                xlib::CurrentTime,
            );
        }
        self.sync();
        true
    }

    /// 키 이름(`XStringToKeysym` 이름, 예: `a`, `Control_L`, `Escape`, `F9`)의 누름 또는 뗌 하나를 보낸다.
    pub(super) fn send(&self, name: &str, down: bool) {
        let c = CString::new(name).expect("keysym name");
        // SAFETY: The CString remains alive for the duration of this call.
        let sym = unsafe { (self.xlib.XStringToKeysym)(c.as_ptr()) };
        assert_ne!(sym, 0, "unknown keysym {name}");
        // SAFETY: The key symbol is valid and this object owns the live display.
        let code = unsafe { (self.xlib.XKeysymToKeycode)(self.display, sym) };
        assert_ne!(code, 0, "keysym {name} has no keycode on the test display");
        // SAFETY: 위에서 얻은 keycode 로 지연 없이 보낸다.
        unsafe {
            (self.xtest.XTestFakeKeyEvent)(self.display, u32::from(code), i32::from(down), 0);
        }
        self.sync();
    }

    fn sync(&self) {
        // SAFETY: The display is owned by XKeys and is closed only in Drop.
        unsafe { (self.xlib.XSync)(self.display, xlib::False) };
    }
}

impl Drop for XKeys {
    fn drop(&mut self) {
        // SAFETY: open 에서 연 연결을 한 번 닫는다.
        unsafe {
            (self.xlib.XCloseDisplay)(self.display);
        }
    }
}

//! 창 관리자 이름 읽기를 실제 X 서버에서 확인한다. 화면의 루트 프로퍼티는 건드리지 않고 시험이 만든 창을 루트로 쓴다.

use std::ffi::CStr;
use std::os::raw::{c_int, c_uchar, c_ulong};
use std::sync::Mutex;

use x11_dl::xlib;

use super::imp::wm_name_on;

/// winit 의 처리기 자리에 둔 처리기가 받은 오류의 요청 번호.
static SEEN: Mutex<Vec<u8>> = Mutex::new(Vec::new());

unsafe extern "C" fn record(_: *mut xlib::Display, event: *mut xlib::XErrorEvent) -> c_int {
    // SAFETY: Xlib 이 넘긴 오류 사건은 이 호출 동안 유효하다.
    let request = unsafe { (*event).request_code };
    SEEN.lock().expect("recorded errors").push(request);
    0
}

struct Server {
    x: xlib::Xlib,
    dpy: *mut xlib::Display,
}

// SAFETY(모듈 공통): dpy 는 시험이 연 연결이고 모든 호출은 시험 스레드 하나에서 한다.
impl Server {
    fn window(&self) -> c_ulong {
        // SAFETY: 모듈 공통 조건.
        let root = unsafe { (self.x.XDefaultRootWindow)(self.dpy) };
        // SAFETY: 모듈 공통 조건. 화면에 띄우지 않는 1x1 창이다.
        unsafe { (self.x.XCreateSimpleWindow)(self.dpy, root, 0, 0, 1, 1, 0, 0, 0) }
    }

    fn atom(&self, name: &CStr) -> xlib::Atom {
        // SAFETY: 모듈 공통 조건. name 은 NUL 종단 문자열이다.
        unsafe { (self.x.XInternAtom)(self.dpy, name.as_ptr(), xlib::False) }
    }

    /// `win` 의 `_NET_SUPPORTING_WM_CHECK` 를 `target` 으로 둔다.
    fn point(&self, win: c_ulong, target: c_ulong) {
        let name = self.atom(c"_NET_SUPPORTING_WM_CHECK");
        let data = (&raw const target).cast::<c_uchar>();
        // SAFETY: 모듈 공통 조건. format 32 값 하나를 c_ulong 하나로 넘긴다.
        unsafe {
            (self.x.XChangeProperty)(
                self.dpy,
                win,
                name,
                xlib::XA_WINDOW,
                32,
                xlib::PropModeReplace,
                data,
                1,
            )
        };
    }

    fn name(&self, win: c_ulong, name: &str) {
        let (key, utf8) = (self.atom(c"_NET_WM_NAME"), self.atom(c"UTF8_STRING"));
        let len = c_int::try_from(name.len()).expect("a short name");
        // SAFETY: 모듈 공통 조건. format 8 값 len 바이트를 넘긴다.
        unsafe {
            (self.x.XChangeProperty)(
                self.dpy,
                win,
                key,
                utf8,
                8,
                xlib::PropModeReplace,
                name.as_ptr(),
                len,
            )
        };
    }

    fn destroy(&self, win: c_ulong) {
        // SAFETY: 모듈 공통 조건.
        unsafe { (self.x.XDestroyWindow)(self.dpy, win) };
    }

    /// 남은 요청을 서버가 모두 처리하게 한 뒤 그동안 기록된 오류를 꺼낸다.
    fn errors(&self) -> Vec<u8> {
        // SAFETY: 모듈 공통 조건.
        unsafe { (self.x.XSync)(self.dpy, xlib::False) };
        std::mem::take(&mut *SEEN.lock().expect("recorded errors"))
    }
}

/// 오류 처리기가 프로세스에 하나뿐이라 한 시험에서 차례로 본다.
#[test]
fn a_dead_window_manager_leaves_no_error_behind() {
    let x = xlib::Xlib::open().expect("libX11");
    // SAFETY: DISPLAY 의 디스플레이를 연다. 실패하면 null 이다.
    let dpy = unsafe { (x.XOpenDisplay)(std::ptr::null()) };
    assert!(
        !dpy.is_null(),
        "this test needs an X display (DISPLAY={:?})",
        std::env::var_os("DISPLAY")
    );
    // SAFETY: 처리기는 정적 함수다. 끝에서 되돌린다.
    let before = unsafe { (x.XSetErrorHandler)(Some(record)) };
    let s = Server { x, dpy };
    let root = s.window();
    let wm = s.window();
    let read = || wm_name_on(&s.x, s.dpy, root);

    assert_eq!(read(), None, "no window manager");

    s.point(root, wm);
    s.name(wm, "Openbox");
    assert_eq!(read(), None, "the window does not point at itself");
    s.point(wm, wm);
    assert_eq!(read().as_deref(), Some("Openbox"));
    assert_eq!(s.errors(), NO_ERROR, "a running window manager");

    // 루트 프로퍼티를 지우지 않고 끝난 창 관리자.
    s.destroy(wm);
    assert_eq!(read(), None);
    assert_eq!(s.errors(), NO_ERROR, "the stale property's BadWindow");

    // 읽기 전에 보낸 다른 요청의 오류가 읽는 동안 와도 원래 처리기로 간다.
    s.destroy(wm);
    assert_eq!(read(), None);
    assert_eq!(s.errors(), [X_DESTROY_WINDOW], "another request's error");

    // 읽은 뒤에는 원래 처리기가 다시 받는다.
    s.destroy(wm);
    assert_eq!(s.errors(), [X_DESTROY_WINDOW], "the handler is back");

    // SAFETY: 시험이 바꾼 처리기를 되돌린다.
    unsafe { (s.x.XSetErrorHandler)(before) };
    // SAFETY: 시험이 연 연결을 닫는다. 남은 창은 연결과 함께 사라진다.
    unsafe { (s.x.XCloseDisplay)(dpy) };
}

const NO_ERROR: [u8; 0] = [];

/// X 프로토콜의 DestroyWindow 요청 번호.
const X_DESTROY_WINDOW: u8 = 4;

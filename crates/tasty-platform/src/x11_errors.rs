//! Xlib 요청의 오류를 그 요청을 보낸 자리에서 받는다. Xlib 의 오류 처리기는 프로세스에 하나뿐이라 받는 동안만
//! 바꾸고, 이 자리의 것이 아닌 오류는 원래 처리기로 넘긴다. winit 의 처리기까지 간 오류는 winit 이 보관했다가 다음
//! 창 요청의 실패로 본다.

use std::os::raw::{c_int, c_ulong};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard};

use x11_dl::xlib;

type Handler = unsafe extern "C" fn(*mut xlib::Display, *mut xlib::XErrorEvent) -> c_int;

/// 열린 오류 칸. 그 연결의 요청 번호 `start` 이후 오류만 이 칸의 것이다.
struct Slot {
    display: usize,
    start: c_ulong,
    /// 이 요청 번호(X 프로토콜의 major opcode)의 오류만 받는다. 없으면 모두 받는다.
    request: Option<u8>,
    previous: Option<Handler>,
    caught: bool,
}

impl Slot {
    fn owns(&self, display: *mut xlib::Display, error: &xlib::XErrorEvent) -> bool {
        self.display == display as usize
            && error.serial >= self.start
            && self.request.is_none_or(|code| code == error.request_code)
    }
}

static SLOT: Mutex<Option<Slot>> = Mutex::new(None);

/// 값을 통째로 넣고 빼고 표시 하나만 바꿔서 poison 을 복구해도 불변식이 남는다.
fn slot() -> MutexGuard<'static, Option<Slot>> {
    static POISONED: AtomicBool = AtomicBool::new(false);
    tasty_utils::poison::recover_mutex(SLOT.lock(), "X error trap slot", &POISONED)
}

/// 칸에 맞는 오류는 기록하고, 맞지 않는 오류는 칸을 열 때 있던 처리기로 넘긴다.
unsafe extern "C" fn handler(display: *mut xlib::Display, event: *mut xlib::XErrorEvent) -> c_int {
    // SAFETY: Xlib 이 넘긴 오류 사건은 이 호출 동안 유효하다.
    let error = unsafe { &*event };
    let previous = match slot().as_mut() {
        Some(slot) if slot.owns(display, error) => {
            slot.caught = true;
            return 0;
        }
        Some(slot) => slot.previous,
        None => None,
    };
    match previous {
        // SAFETY: 칸을 열 때 Xlib 이 돌려준 처리기에 같은 인자를 넘긴다.
        Some(previous) => unsafe { previous(display, event) },
        None => 0,
    }
}

/// 이 연결에서 다음에 보낼 요청부터 닫을 때까지의 X 오류를 잡는다. 열린 동안에는 다른 연결을 읽지 않고(GDK·GTK 를
/// 부르지 않는다), 같은 스레드에서 겹쳐 열지 않는다.
pub struct ErrorTrap<'a> {
    xlib: &'a xlib::Xlib,
    display: *mut xlib::Display,
}

impl<'a> ErrorTrap<'a> {
    /// 모든 요청의 오류를 잡는다. `display` 는 호출자가 이 스레드에서 쓰는 열린 연결이어야 한다.
    pub fn open(xlib: &'a xlib::Xlib, display: *mut xlib::Display) -> Self {
        Self::start(xlib, display, None)
    }

    /// `request`(major opcode) 요청의 오류만 잡는다. 나머지는 원래 처리기로 간다.
    pub fn open_for(xlib: &'a xlib::Xlib, display: *mut xlib::Display, request: u8) -> Self {
        Self::start(xlib, display, Some(request))
    }

    fn start(xlib: &'a xlib::Xlib, display: *mut xlib::Display, request: Option<u8>) -> Self {
        // SAFETY: display 는 호출자가 가진 유효한 연결이고 그 연결을 쓰는 스레드에서 부른다.
        let start = unsafe { (xlib.XNextRequest)(display) };
        // 처리기를 바꾸기 전에 잠근다. 다른 스레드의 오류는 `previous` 가 채워진 뒤에 넘어간다.
        let mut slot = slot();
        // SAFETY: 처리기는 정적 함수이고 닫을 때 원래 처리기로 되돌린다.
        let previous = unsafe { (xlib.XSetErrorHandler)(Some(handler)) };
        *slot = Some(Slot {
            display: display as usize,
            start,
            request,
            previous,
            caught: false,
        });
        Self { xlib, display }
    }

    /// 보낸 요청을 서버가 모두 처리하게 한 뒤 칸을 닫는다. 칸에 든 오류가 있었으면 참이다.
    pub fn end(self) -> bool {
        let caught = self.close(true);
        std::mem::forget(self);
        caught
    }

    /// 칸 안의 마지막 요청이 응답을 기다리는 요청이었을 때 칸을 닫는다. 응답을 받으며 그 요청까지의 오류가 이미
    /// 처리기에 왔으므로 서버를 다시 기다리지 않는다.
    pub fn end_replied(self) -> bool {
        let caught = self.close(false);
        std::mem::forget(self);
        caught
    }

    fn close(&self, sync: bool) -> bool {
        if sync {
            // SAFETY: 같은 연결·스레드다. 남은 요청의 오류를 이 칸에서 받는다.
            unsafe { (self.xlib.XSync)(self.display, xlib::False) };
        }
        let mut slot = slot();
        let Some(Slot {
            previous, caught, ..
        }) = slot.take()
        else {
            return false;
        };
        // SAFETY: 칸을 열 때의 처리기로 되돌린다.
        unsafe { (self.xlib.XSetErrorHandler)(previous) };
        caught
    }
}

impl Drop for ErrorTrap<'_> {
    fn drop(&mut self) {
        // `end` 없이 끝난 경로(되감기)다. 처리기만 되돌리고 잡은 오류는 볼 호출자가 없다.
        let _ = self.close(true);
    }
}

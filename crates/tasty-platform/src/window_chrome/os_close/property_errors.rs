//! 이미 없는 창의 프로퍼티를 읽어 난 X 오류를 그 읽기 안에서 버린다. Xlib 의 오류 처리기는 프로세스에 하나뿐이라
//! 읽는 동안만 바꾸고, 다른 오류는 원래 처리기로 넘긴다.

use std::os::raw::{c_int, c_ulong};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard};

use x11_dl::xlib;

/// X 프로토콜의 GetProperty 요청 번호.
const X_GET_PROPERTY: u8 = 20;

type Handler = unsafe extern "C" fn(*mut xlib::Display, *mut xlib::XErrorEvent) -> c_int;

struct Slot {
    display: usize,
    /// 이 요청 번호부터의 오류가 버릴 대상이다.
    start: c_ulong,
    previous: Option<Handler>,
}

static SLOT: Mutex<Option<Slot>> = Mutex::new(None);

/// 값을 통째로 넣고 빼기만 해서 poison 을 복구해도 불변식이 남는다.
fn slot() -> MutexGuard<'static, Option<Slot>> {
    static POISONED: AtomicBool = AtomicBool::new(false);
    tasty_utils::poison::recover_mutex(SLOT.lock(), "X property error slot", &POISONED)
}

unsafe extern "C" fn handler(display: *mut xlib::Display, event: *mut xlib::XErrorEvent) -> c_int {
    // SAFETY: Xlib 이 넘긴 오류 사건은 이 호출 동안 유효하다.
    let error = unsafe { &*event };
    let previous = match slot().as_ref() {
        Some(slot)
            if slot.display == display as usize
                && error.serial >= slot.start
                && error.request_code == X_GET_PROPERTY =>
        {
            return 0;
        }
        Some(slot) => slot.previous,
        None => None,
    };
    match previous {
        // SAFETY: 바꾸기 전에 Xlib 이 쓰던 처리기에 같은 인자를 넘긴다.
        Some(previous) => unsafe { previous(display, event) },
        None => 0,
    }
}

/// 살아 있는 동안 `dpy` 에 보낸 프로퍼티 읽기의 오류를 버린다. 프로퍼티 읽기는 응답을 기다리므로 그 오류는 값이
/// 사라지기 전에 온다. 같은 스레드에서 겹쳐 만들지 않는다.
pub(super) struct PropertyErrors<'a> {
    x: &'a xlib::Xlib,
}

impl<'a> PropertyErrors<'a> {
    pub(super) fn discard(x: &'a xlib::Xlib, dpy: *mut xlib::Display) -> Self {
        // SAFETY: dpy 는 호출자가 가진 열린 연결이다.
        let start = unsafe { (x.XNextRequest)(dpy) };
        // 처리기를 바꾸기 전에 잠근다. 다른 스레드의 오류는 `previous` 가 채워진 뒤에 넘어간다.
        let mut slot = slot();
        // SAFETY: 처리기는 정적 함수이고 Drop 이 원래 처리기로 되돌린다.
        let previous = unsafe { (x.XSetErrorHandler)(Some(handler)) };
        *slot = Some(Slot {
            display: dpy as usize,
            start,
            previous,
        });
        Self { x }
    }
}

impl Drop for PropertyErrors<'_> {
    fn drop(&mut self) {
        let mut slot = slot();
        if let Some(Slot { previous, .. }) = slot.take() {
            // SAFETY: `discard` 가 바꾸기 전의 처리기로 되돌린다.
            unsafe { (self.x.XSetErrorHandler)(previous) };
        }
    }
}

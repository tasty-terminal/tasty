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
    id: u64,
    display: usize,
    start: c_ulong,
    /// 이 요청 번호(X 프로토콜의 major opcode)의 오류만 받는다. 없으면 모두 받는다.
    request: Option<u8>,
    caught: bool,
}

impl Slot {
    fn owns(&self, display: usize, serial: c_ulong, request: u8) -> bool {
        self.display == display
            && serial >= self.start
            && self.request.is_none_or(|code| code == request)
    }
}

/// 열려 있는 칸들. 나중에 연 칸이 뒤에 온다.
struct Slots {
    open: Vec<Slot>,
    /// 첫 칸을 열 때 있던 처리기. 칸이 모두 닫히면 이것으로 되돌린다.
    previous: Option<Handler>,
    next_id: u64,
}

impl Slots {
    const fn new() -> Self {
        Self {
            open: Vec::new(),
            previous: None,
            next_id: 0,
        }
    }

    fn push(&mut self, display: usize, start: c_ulong, request: Option<u8>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.open.push(Slot {
            id,
            display,
            start,
            request,
            caught: false,
        });
        id
    }

    /// 가장 나중에 연 칸부터 보고 맞는 칸에 오류를 적는다. 맞는 칸이 없으면 거짓이다.
    fn catch(&mut self, display: usize, serial: c_ulong, request: u8) -> bool {
        let owner = self
            .open
            .iter_mut()
            .rev()
            .find(|slot| slot.owns(display, serial, request));
        match owner {
            Some(slot) => {
                slot.caught = true;
                true
            }
            None => false,
        }
    }

    /// 칸을 빼고 그 칸이 오류를 받았는지 돌려준다.
    fn remove(&mut self, id: u64) -> bool {
        let at = self.open.iter().position(|slot| slot.id == id);
        at.is_some_and(|at| self.open.remove(at).caught)
    }
}

static SLOTS: Mutex<Slots> = Mutex::new(Slots::new());

/// 칸을 통째로 넣고 빼고 표시 하나만 바꿔서 poison 을 복구해도 불변식이 남는다.
fn slots() -> MutexGuard<'static, Slots> {
    static POISONED: AtomicBool = AtomicBool::new(false);
    tasty_utils::poison::recover_mutex(SLOTS.lock(), "X error trap slots", &POISONED)
}

/// 칸에 맞는 오류는 기록하고, 맞지 않는 오류는 첫 칸을 열 때 있던 처리기로 넘긴다.
unsafe extern "C" fn handler(display: *mut xlib::Display, event: *mut xlib::XErrorEvent) -> c_int {
    // SAFETY: Xlib 이 넘긴 오류 사건은 이 호출 동안 유효하다.
    let error = unsafe { &*event };
    let previous = {
        let mut slots = slots();
        if slots.catch(display as usize, error.serial, error.request_code) {
            return 0;
        }
        slots.previous
    };
    match previous {
        // SAFETY: 칸을 열 때 Xlib 이 돌려준 처리기에 같은 인자를 넘긴다.
        Some(previous) => unsafe { previous(display, event) },
        None => 0,
    }
}

/// 이 연결에서 다음에 보낼 요청부터 닫을 때까지의 X 오류를 잡는다. 열린 동안에는 다른 연결을 읽지 않고(GDK·GTK 를
/// 부르지 않는다). 겹쳐 열면 안쪽 칸이 연 뒤의 오류 가운데 자기 것을 먼저 받고 나머지는 바깥 칸으로 간다.
pub struct ErrorTrap<'a> {
    xlib: &'a xlib::Xlib,
    display: *mut xlib::Display,
    id: u64,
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
        let mut slots = slots();
        if slots.open.is_empty() {
            // SAFETY: 처리기는 정적 함수이고 마지막 칸을 닫을 때 원래 처리기로 되돌린다.
            slots.previous = unsafe { (xlib.XSetErrorHandler)(Some(handler)) };
        }
        let id = slots.push(display as usize, start, request);
        drop(slots);
        Self { xlib, display, id }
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
        let mut slots = slots();
        let caught = slots.remove(self.id);
        if slots.open.is_empty() {
            // SAFETY: 첫 칸을 열 때의 처리기로 되돌린다.
            unsafe { (self.xlib.XSetErrorHandler)(slots.previous.take()) };
        }
        caught
    }
}

impl Drop for ErrorTrap<'_> {
    fn drop(&mut self) {
        // `end` 없이 끝난 경로(되감기)다. 처리기만 되돌리고 잡은 오류는 볼 호출자가 없다.
        let _ = self.close(true);
    }
}

#[cfg(test)]
#[path = "x11_errors/tests/nested_trap_tests.rs"]
mod nested_trap_tests;

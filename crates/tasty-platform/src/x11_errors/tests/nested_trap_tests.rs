//! 겹쳐 연 오류 칸이 오류를 나눠 받는 순서와, 모두 닫은 뒤 원래 처리기로 돌아가는지 본다.

use std::os::raw::{c_int, c_ulong};
use std::sync::atomic::{AtomicUsize, Ordering};

use x11_dl::xlib;

use super::{ErrorTrap, Slots};

const MAP_WINDOW: u8 = 8;
const GET_PROPERTY: u8 = 20;

#[test]
fn the_innermost_matching_slot_takes_the_error() {
    let mut slots = Slots::new();
    let outer = slots.push(1, 10, None);
    let inner = slots.push(1, 20, Some(GET_PROPERTY));

    assert!(slots.catch(1, 25, GET_PROPERTY));
    assert!(slots.remove(inner), "the inner slot took its own request");
    assert!(!slots.remove(outer), "the outer slot saw nothing");
}

#[test]
fn an_error_the_inner_slot_does_not_own_goes_to_the_outer_one() {
    let mut slots = Slots::new();
    let outer = slots.push(1, 10, None);
    let inner = slots.push(1, 20, Some(GET_PROPERTY));

    assert!(slots.catch(1, 25, MAP_WINDOW), "another request");
    assert!(!slots.remove(inner));
    assert!(slots.remove(outer));

    let outer = slots.push(1, 10, None);
    let inner = slots.push(1, 20, None);
    assert!(slots.catch(1, 15, MAP_WINDOW), "sent before the inner slot");
    assert!(!slots.remove(inner));
    assert!(slots.remove(outer));
}

#[test]
fn an_error_no_slot_owns_is_left_to_the_previous_handler() {
    let mut slots = Slots::new();
    let id = slots.push(1, 10, None);
    assert!(!slots.catch(2, 25, MAP_WINDOW), "another connection");
    assert!(!slots.catch(1, 9, MAP_WINDOW), "sent before the slot");
    assert!(!slots.remove(id));
}

static PASSED_ON: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn count(_: *mut xlib::Display, _: *mut xlib::XErrorEvent) -> c_int {
    PASSED_ON.fetch_add(1, Ordering::SeqCst);
    0
}

/// 처리기가 프로세스에 하나라서 다른 X 시험과 겹치지 않게 따로 실행한다.
#[test]
fn nested_traps_restore_the_original_handler() {
    if tasty_test_support::rerun_alone(module_path!(), "nested_traps_restore_the_original_handler")
    {
        return;
    }
    let x = xlib::Xlib::open().expect("libX11");
    // SAFETY: 시험이 연 연결을 이 스레드에서만 쓰고 끝에 닫는다.
    // 사유: 같은 연결을 쓰는 호출이 이어지고 안전 근거가 하나다.
    #[allow(clippy::multiple_unsafe_ops_per_block)]
    unsafe {
        let dpy = (x.XOpenDisplay)(std::ptr::null());
        assert!(!dpy.is_null(), "an X server");
        let original = (x.XSetErrorHandler)(Some(count));
        let missing: c_ulong = 0x1fff_ffff;

        let outer = ErrorTrap::open(&x, dpy);
        let inner = ErrorTrap::open_for(&x, dpy, GET_PROPERTY);
        (x.XMapWindow)(dpy, missing);
        assert!(!inner.end(), "the inner trap only takes GetProperty");
        (x.XMapWindow)(dpy, missing);
        assert!(outer.end(), "the outer trap takes the rest");
        assert_eq!(PASSED_ON.load(Ordering::SeqCst), 0);

        (x.XMapWindow)(dpy, missing);
        (x.XSync)(dpy, xlib::False);
        assert_eq!(PASSED_ON.load(Ordering::SeqCst), 1, "handler restored");
        (x.XSetErrorHandler)(original);
        (x.XCloseDisplay)(dpy);
    }
}

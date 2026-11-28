//! X11 에서 키 쥘 곳이 아닌 WebView 가 받은 키를 Tasty 창(부모 X 창)으로 다시 보낸다. 부모 창에는 winit 이 키
//! 사건을 골라 두었으므로(`KeyPressMask`·`KeyReleaseMask`) `XSendEvent` 로 보낸 사건을 winit 이 창 키로 처리한다.
//! X focus 가 부모 창 밖이면 보내지 않는다(Tasty 창 키로 만들지 않는다). X focus 가 자식 창 안이면 winit 이 활성
//! 창을 모르므로 먼저 X focus 를 부모로 돌린다. 창 소유 확인부터 송신까지는 서버 보호 구간 안에서 해, 그 사이 다른
//! 클라이언트가 옮긴 포커스를 덮거나 소유를 잃은 창에 키를 보내지 않는다. 계약: `docs/design/systems/webview.md`.

use std::os::raw::{c_int, c_long, c_uint, c_ulong};

use x11_dl::xlib;

use super::key_give::{ErrorTrap, ServerGrab};

/// X focus 조회의 특수값. 0 은 None, 1 은 PointerRoot 다.
const FOCUS_POINTER_ROOT: c_ulong = 1;
/// X 사건 state 의 core 수식키·버튼 비트(0–12). GDK 가 더한 가상 비트(Super·Hyper·Meta 등)는 이 밖이다.
const CORE_STATE_MASK: c_uint = 0x1fff;
/// X 사건 state 의 group 비트 위치(13·14).
const GROUP_SHIFT: c_uint = 13;

/// 다시 보낼 키 사건의 원본 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct KeyFields {
    pub(super) press: bool,
    pub(super) keycode: u16,
    /// GDK 사건의 state 비트.
    pub(super) state: u32,
    /// GDK 사건의 keyboard group.
    pub(super) group: u8,
    /// GDK 사건 시각(X 서버 ms).
    pub(super) time: u32,
}

/// 부모 창 기준 포인터 조회 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pointer {
    /// 부모 창과 같은 화면에 있다.
    SameScreen {
        x: c_int,
        y: c_int,
        x_root: c_int,
        y_root: c_int,
    },
    /// 다른 화면에 있다(조회가 거짓을 돌려줌).
    OtherScreen,
    /// 조회가 X 오류로 끝났다.
    Failed,
}

/// 보낸 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sent {
    /// 보냈다. `focus_returned` 는 보내기 전에 이 WebView 에서 X focus 를 부모로 돌렸는지다.
    Sent { focus_returned: bool },
    /// 보내지 않았다(X focus 가 부모 창 밖, 포인터 조회 오류, 송신 실패).
    NotSent,
}

/// 송신이 쓰는 X 연산. 시험은 기록하는 대역을 쓴다.
pub(super) trait XKeyOps {
    /// 서버 보호 구간 안에서 `f` 를 부른다. 그동안 다른 클라이언트의 요청은 서버가 처리하지 않는다.
    fn protected<R>(&self, f: impl FnOnce() -> R) -> R;
    fn input_focus(&self) -> c_ulong;
    /// `window` 가 `top` 이거나 그 자손인지.
    fn within(&self, window: c_ulong, top: c_ulong) -> bool;
    fn query_pointer(&self, window: c_ulong) -> Pointer;
    fn set_input_focus(&self, window: c_ulong);
    /// 보냈으면 참이다(Xlib 반환이 0 이 아니고 그 요청의 X 오류가 없음).
    fn send_event(
        &self,
        window: c_ulong,
        propagate: bool,
        mask: c_long,
        event: &mut xlib::XKeyEvent,
    ) -> bool;
}

/// 부모 창에 보낼 X 키 사건. `window` 는 부모 XID, `root` 는 부모 창 화면의 root, `subwindow` 는 0 이다. state 에는
/// core 비트와 group 만 둔다.
pub(super) fn key_event(
    fields: KeyFields,
    display: *mut xlib::Display,
    parent: c_ulong,
    root: c_ulong,
    pointer: Pointer,
) -> xlib::XKeyEvent {
    let (x, y, x_root, y_root, same_screen) = match pointer {
        Pointer::SameScreen {
            x,
            y,
            x_root,
            y_root,
        } => (x, y, x_root, y_root, xlib::True),
        Pointer::OtherScreen | Pointer::Failed => (0, 0, 0, 0, xlib::False),
    };
    xlib::XKeyEvent {
        type_: if fields.press {
            xlib::KeyPress
        } else {
            xlib::KeyRelease
        },
        serial: 0,
        send_event: xlib::True,
        display,
        window: parent,
        root,
        subwindow: 0,
        time: c_ulong::from(fields.time),
        x,
        y,
        x_root,
        y_root,
        state: (fields.state & CORE_STATE_MASK)
            | (c_uint::from(fields.group & 0b11) << GROUP_SHIFT),
        keycode: c_uint::from(fields.keycode),
        same_screen,
    }
}

/// X focus 가 `parent` 창 안(부모 자신이나 그 자손)인지. None·PointerRoot 는 밖이다. 부모가 없어졌으면 자손 순회가
/// 부모에 닿지 않아 밖이다.
fn focus_within(ops: &impl XKeyOps, focus: c_ulong, parent: c_ulong) -> bool {
    focus > FOCUS_POINTER_ROOT && ops.within(focus, parent)
}

/// 키 사건 하나를 부모 창으로 보낸다. `own` 은 키를 받은 WebView 의 X 창이다. 먼저 서버를 잡지 않고 창 소유를 보고,
/// 소유했으면 서버 보호 구간 안에서 다시 확인한 뒤 포커스 반환·포인터 조회·송신을 한다.
pub(super) fn send_to_parent(
    ops: &impl XKeyOps,
    fields: KeyFields,
    display: *mut xlib::Display,
    parent: c_ulong,
    root: c_ulong,
    own: c_ulong,
) -> Sent {
    if !focus_within(ops, ops.input_focus(), parent) {
        tracing::debug!("stray WebView key: X focus is outside the Tasty window");
        return Sent::NotSent;
    }
    ops.protected(|| send_while_protected(ops, fields, display, parent, root, own))
}

fn send_while_protected(
    ops: &impl XKeyOps,
    fields: KeyFields,
    display: *mut xlib::Display,
    parent: c_ulong,
    root: c_ulong,
    own: c_ulong,
) -> Sent {
    let focus = ops.input_focus();
    if !focus_within(ops, focus, parent) {
        tracing::debug!(
            focus,
            "stray WebView key: the Tasty window lost the X focus before the resend"
        );
        return Sent::NotSent;
    }
    // X focus 가 자식 창 안이면 winit 은 활성 창을 모른다. 같은 연결의 요청은 차례로 처리되므로 부모의 FocusIn 이
    // 보낸 키보다 먼저 생긴다.
    let focus_returned = focus != parent;
    let returned_from_own = focus_returned && ops.within(focus, own);
    if focus_returned {
        ops.set_input_focus(parent);
    }
    let pointer = ops.query_pointer(parent);
    if pointer == Pointer::Failed {
        tracing::debug!("stray WebView key: pointer query failed");
        return Sent::NotSent;
    }
    let mut event = key_event(fields, display, parent, root, pointer);
    let mask = if fields.press {
        xlib::KeyPressMask
    } else {
        xlib::KeyReleaseMask
    };
    if ops.send_event(parent, false, mask, &mut event) {
        Sent::Sent {
            focus_returned: returned_from_own,
        }
    } else {
        tracing::debug!("stray WebView key: XSendEvent failed");
        Sent::NotSent
    }
}

/// WebView 를 만든 X 연결로 보내는 X 연산. 부모 창 화면의 root 는 만들 때 한 번 읽는다.
pub(super) struct X11KeyOps {
    xlib: xlib::Xlib,
    display: *mut xlib::Display,
    pub(super) parent: c_ulong,
    pub(super) root: c_ulong,
    pub(super) own: c_ulong,
}

impl X11KeyOps {
    /// Xlib 을 열지 못했거나 부모 창 속성을 읽지 못하면 None 이다(그러면 엇나간 키를 보내지 않고 버린다).
    pub(super) fn new(display: *mut xlib::Display, parent: c_ulong, own: c_ulong) -> Option<Self> {
        let xlib = xlib::Xlib::open().ok()?;
        // SAFETY: zeroed 는 out 구조체의 초기값이고 Xlib 이 채운다.
        let mut attrs: xlib::XWindowAttributes = unsafe { std::mem::zeroed() };
        // SAFETY: 생성 스레드에서 유효한 연결과 winit 이 만든 부모 창을 묻는다.
        let ok = unsafe { (xlib.XGetWindowAttributes)(display, parent, &mut attrs) };
        (ok != 0).then_some(Self {
            xlib,
            display,
            parent,
            root: attrs.root,
            own,
        })
    }

    pub(super) fn display(&self) -> *mut xlib::Display {
        self.display
    }

    fn parent_of(&self, window: c_ulong) -> Option<c_ulong> {
        let (mut root, mut parent) = (0, 0);
        let mut children: *mut c_ulong = std::ptr::null_mut();
        let mut count: c_uint = 0;
        // SAFETY: 유효한 연결(생성 스레드), out 인자는 살아 있는 스택 변수다. children 은 아래에서 해제한다.
        let ok = unsafe {
            (self.xlib.XQueryTree)(
                self.display,
                window,
                &mut root,
                &mut parent,
                &mut children,
                &mut count,
            )
        };
        if !children.is_null() {
            // SAFETY: 바로 위 XQueryTree 가 할당한 배열이다.
            unsafe {
                (self.xlib.XFree)(children.cast());
            }
        }
        (ok != 0).then_some(parent)
    }
}

impl XKeyOps for X11KeyOps {
    fn protected<R>(&self, f: impl FnOnce() -> R) -> R {
        let _grab = ServerGrab::take(&self.xlib, self.display);
        f()
    }

    fn input_focus(&self) -> c_ulong {
        let (mut focus, mut revert): (c_ulong, c_int) = (0, 0);
        // SAFETY: 유효한 연결, out 인자는 살아 있는 스택 변수다.
        unsafe {
            (self.xlib.XGetInputFocus)(self.display, &mut focus, &mut revert);
        }
        focus
    }

    fn within(&self, window: c_ulong, top: c_ulong) -> bool {
        let mut w = window;
        // 손상된 부모 관계에서 무한 순회하지 않도록 깊이를 제한한다.
        for _ in 0..32 {
            if w == top {
                return true;
            }
            match self.parent_of(w) {
                Some(parent) if parent != 0 && parent != w => w = parent,
                _ => return false,
            }
        }
        false
    }

    fn query_pointer(&self, window: c_ulong) -> Pointer {
        let trap = ErrorTrap::open(&self.xlib, self.display);
        let (mut root, mut child) = (0, 0);
        let (mut x_root, mut y_root, mut x, mut y) = (0, 0, 0, 0);
        let mut mask: c_uint = 0;
        // SAFETY: 유효한 연결, out 인자는 살아 있는 스택 변수다.
        let same = unsafe {
            (self.xlib.XQueryPointer)(
                self.display,
                window,
                &mut root,
                &mut child,
                &mut x_root,
                &mut y_root,
                &mut x,
                &mut y,
                &mut mask,
            )
        };
        if trap.end() {
            Pointer::Failed
        } else if same != 0 {
            Pointer::SameScreen {
                x,
                y,
                x_root,
                y_root,
            }
        } else {
            Pointer::OtherScreen
        }
    }

    fn set_input_focus(&self, window: c_ulong) {
        // SAFETY: 유효한 연결과 winit 이 만든 부모 창이다.
        unsafe {
            (self.xlib.XSetInputFocus)(
                self.display,
                window,
                xlib::RevertToParent,
                xlib::CurrentTime,
            );
        }
    }

    fn send_event(
        &self,
        window: c_ulong,
        propagate: bool,
        mask: c_long,
        event: &mut xlib::XKeyEvent,
    ) -> bool {
        let trap = ErrorTrap::open(&self.xlib, self.display);
        // SAFETY: XKeyEvent 는 XEvent 공용체의 한 갈래이고 Xlib 은 type 으로 크기를 읽는다. 유효한 연결이다.
        let status = unsafe {
            (self.xlib.XSendEvent)(
                self.display,
                window,
                c_int::from(propagate),
                mask,
                (event as *mut xlib::XKeyEvent).cast(),
            )
        };
        let failed = trap.end();
        status != 0 && !failed
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    const PARENT: c_ulong = 100;
    const ROOT: c_ulong = 1000;
    const OWN: c_ulong = 200;
    const OTHER_CHILD: c_ulong = 300;
    const OUTSIDE: c_ulong = 900;

    /// 부모 아래 자식 둘(OWN·OTHER_CHILD)과 바깥 창 하나가 있는 대역. 부른 연산을 차례로 적는다.
    struct FakeOps {
        focus: Cell<c_ulong>,
        /// 서버 보호 구간을 잡을 때 다른 클라이언트가 이미 옮겨 둔 X focus.
        focus_at_grab: Option<c_ulong>,
        pointer: Pointer,
        send_ok: bool,
        calls: RefCell<Vec<String>>,
        sent: RefCell<Vec<(c_ulong, bool, c_long, xlib::XKeyEvent)>>,
    }

    impl FakeOps {
        fn new(focus: c_ulong) -> Self {
            Self {
                focus: Cell::new(focus),
                focus_at_grab: None,
                pointer: Pointer::SameScreen {
                    x: 5,
                    y: 6,
                    x_root: 50,
                    y_root: 60,
                },
                send_ok: true,
                calls: RefCell::default(),
                sent: RefCell::default(),
            }
        }
    }

    impl XKeyOps for FakeOps {
        fn protected<R>(&self, f: impl FnOnce() -> R) -> R {
            self.calls.borrow_mut().push("grab".into());
            if let Some(focus) = self.focus_at_grab {
                self.focus.set(focus);
            }
            let r = f();
            self.calls.borrow_mut().push("ungrab".into());
            r
        }

        fn input_focus(&self) -> c_ulong {
            self.focus.get()
        }

        fn within(&self, window: c_ulong, top: c_ulong) -> bool {
            window == top || (top == PARENT && (window == OWN || window == OTHER_CHILD))
        }

        fn query_pointer(&self, _window: c_ulong) -> Pointer {
            self.pointer
        }

        fn set_input_focus(&self, window: c_ulong) {
            self.calls.borrow_mut().push(format!("focus {window}"));
        }

        fn send_event(
            &self,
            window: c_ulong,
            propagate: bool,
            mask: c_long,
            event: &mut xlib::XKeyEvent,
        ) -> bool {
            self.calls.borrow_mut().push(format!("send {window}"));
            self.sent
                .borrow_mut()
                .push((window, propagate, mask, *event));
            self.send_ok
        }
    }

    fn fields(press: bool) -> KeyFields {
        KeyFields {
            press,
            keycode: 38,
            // Shift(1) | Control(4) | GDK Meta(1 << 28)
            state: 0b101 | (1 << 28),
            group: 1,
            time: 1234,
        }
    }

    fn send(ops: &FakeOps, press: bool) -> Sent {
        send_to_parent(ops, fields(press), std::ptr::null_mut(), PARENT, ROOT, OWN)
    }

    /// 사건 구성: core 비트와 group 비트, Meta 같은 GDK 가상 비트는 뺀다. root 는 부모 화면의 root, subwindow 0. 좌표
    /// 세 경우: 같은 화면은 그대로, 다른 화면은 0·0 과 `same_screen` 거짓, 조회 오류는 보내지 않는다.
    #[test]
    fn the_resent_key_event_carries_the_core_state_and_the_group() {
        let ev = key_event(
            fields(true),
            std::ptr::null_mut(),
            PARENT,
            ROOT,
            Pointer::SameScreen {
                x: 5,
                y: 6,
                x_root: 50,
                y_root: 60,
            },
        );
        assert_eq!(ev.type_, xlib::KeyPress);
        assert_eq!(ev.state, 0b101 | (1 << 13));
        assert_eq!((ev.window, ev.root, ev.subwindow), (PARENT, ROOT, 0));
        assert_eq!((ev.x, ev.y, ev.x_root, ev.y_root), (5, 6, 50, 60));
        assert_eq!(ev.same_screen, xlib::True);
        assert_eq!((ev.keycode, ev.time), (38, 1234));
        let other = key_event(
            fields(false),
            std::ptr::null_mut(),
            PARENT,
            ROOT,
            Pointer::OtherScreen,
        );
        assert_eq!(other.type_, xlib::KeyRelease);
        assert_eq!((other.x, other.y, other.same_screen), (0, 0, xlib::False));
        let mut ops = FakeOps::new(PARENT);
        ops.pointer = Pointer::Failed;
        assert_eq!(send(&ops, true), Sent::NotSent);
        assert!(ops.sent.borrow().is_empty(), "조회 오류면 보내지 않는다");
    }

    /// 송신 인자: 부모 XID, propagate 거짓, 누름은 KeyPressMask, 뗌은 KeyReleaseMask.
    #[test]
    fn the_key_goes_to_the_parent_without_propagation() {
        for (press, mask) in [(true, xlib::KeyPressMask), (false, xlib::KeyReleaseMask)] {
            let ops = FakeOps::new(PARENT);
            assert_eq!(
                send(&ops, press),
                Sent::Sent {
                    focus_returned: false
                }
            );
            let sent = ops.sent.borrow();
            assert_eq!(sent.len(), 1);
            assert_eq!((sent[0].0, sent[0].1, sent[0].2), (PARENT, false, mask));
            assert_eq!(
                *ops.calls.borrow(),
                ["grab", "send 100", "ungrab"],
                "포커스를 돌리지 않는다"
            );
        }
        let mut ops = FakeOps::new(PARENT);
        ops.send_ok = false;
        assert_eq!(send(&ops, true), Sent::NotSent, "송신 실패");
    }

    /// 송신 직전 X focus 가 부모 밖·None·PointerRoot 면 보내지 않는다.
    #[test]
    fn no_key_is_sent_while_the_x_focus_is_outside_the_window() {
        for focus in [OUTSIDE, 0, FOCUS_POINTER_ROOT] {
            let ops = FakeOps::new(focus);
            assert_eq!(send(&ops, true), Sent::NotSent, "focus {focus}");
            assert!(ops.calls.borrow().is_empty(), "focus {focus}");
        }
    }

    /// X focus 가 자식 안이면 부모로 먼저 돌린 뒤 보낸다. 키를 받은 WebView 에서 돌렸으면 그 사실을 돌려준다.
    #[test]
    fn the_x_focus_returns_to_the_parent_before_the_key_is_sent() {
        for (focus, own) in [(OWN, true), (OTHER_CHILD, false)] {
            let ops = FakeOps::new(focus);
            assert_eq!(
                send(&ops, true),
                Sent::Sent {
                    focus_returned: own
                }
            );
            assert_eq!(
                *ops.calls.borrow(),
                ["grab", "focus 100", "send 100", "ungrab"],
                "focus {focus}"
            );
        }
    }

    /// 서버를 잡지 않은 첫 확인 뒤 다른 클라이언트가 X focus 를 창 밖으로 옮겼으면, 보호 구간 안의 확인이 그것을 보고
    /// 포커스를 돌리지도 보내지도 않는다. 첫 확인 때 X focus 가 자식(포커스를 돌릴 경우)이든 부모든 같다. 창이 없어진
    /// 경우(X focus 가 None 으로 돌아감)도 같다.
    #[test]
    fn an_activation_by_another_client_before_the_grab_stops_the_resend() {
        for (first, at_grab) in [(OWN, OUTSIDE), (PARENT, OUTSIDE), (OWN, 0)] {
            let mut ops = FakeOps::new(first);
            ops.focus_at_grab = Some(at_grab);
            assert_eq!(send(&ops, true), Sent::NotSent, "{first} -> {at_grab}");
            assert_eq!(
                *ops.calls.borrow(),
                ["grab", "ungrab"],
                "{first} -> {at_grab}"
            );
        }
    }
}

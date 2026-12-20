//! X11 에서 키 쥘 곳이 아닌 WebView 가 받은 키를 Tasty 창(부모 X 창)으로 다시 보낸다. 부모 창에는 winit 이 키
//! 사건을 골라 두었으므로(`KeyPressMask`·`KeyReleaseMask`) `XSendEvent` 로 보낸 사건을 winit 이 창 키로 처리한다.
//! X focus 가 부모 창 밖이면 보내지 않는다(Tasty 창 키로 만들지 않는다). X focus 가 자식 창 안이면 winit 이 활성
//! 창을 모르므로 먼저 X focus 를 부모로 돌린다. 창 소유 확인부터 송신까지는 서버 보호 구간 안에서 해, 그 사이 다른
//! 클라이언트가 옮긴 포커스를 덮거나 소유를 잃은 창에 키를 보내지 않는다. 계약: `docs/design/systems/webview.md`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::raw::{c_int, c_long, c_uint, c_ulong};

use x11_dl::xlib;

use super::super::StrayDecision;
use super::super::keys::WebViewKeySink;
use super::super::press_book::{PressId, carry_tag};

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
    /// 수식키 자신의 누름·뗌인지.
    pub(super) modifier: bool,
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

/// 다시 보낸 결과. 포커스 반환과 송신은 따로 정산한다: 포커스를 돌린 뒤 송신이 실패해도 그 창은 포커스를 잃었다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Resend {
    /// 키를 보냈다. 거짓이면 X focus 가 부모 창 밖이었거나 포인터 조회·송신이 실패했다.
    pub(super) sent: bool,
    /// X focus 를 부모로 돌린 부모의 자식 창(X focus 가 있던 창이거나 그 조상). 돌리지 않았거나 돌리는 요청이 X
    /// 오류로 끝났으면 None 이다.
    pub(super) returned_from: Option<c_ulong>,
}

impl Resend {
    const NOT_SENT: Self = Self {
        sent: false,
        returned_from: None,
    };
}

/// 송신이 쓰는 X 연산. 시험은 기록하는 대역을 쓴다.
pub(super) trait XKeyOps {
    /// 서버 보호 구간 안에서 `f` 를 부른다. 그동안 다른 클라이언트의 요청은 서버가 처리하지 않는다.
    fn protected<R>(&self, f: impl FnOnce() -> R) -> R;
    fn input_focus(&self) -> c_ulong;
    /// `window` 가 `top` 이거나 그 자손인지.
    fn within(&self, window: c_ulong, top: c_ulong) -> bool;
    /// `window` 가 `top` 의 자손이면 `top` 의 자식 가운데 `window` 를 품은 창이다.
    fn child_holding(&self, window: c_ulong, top: c_ulong) -> Option<c_ulong>;
    fn query_pointer(&self, window: c_ulong) -> Pointer;
    /// 돌렸으면 참이다(그 요청의 X 오류가 없음).
    fn set_input_focus(&self, window: c_ulong) -> bool;
    /// 보냈으면 참이다(Xlib 반환이 0 이 아니고 그 요청의 X 오류가 없음).
    fn send_event(
        &self,
        window: c_ulong,
        propagate: bool,
        mask: c_long,
        event: &mut xlib::XKeyEvent,
    ) -> bool;
    /// `window` 에 서버의 지금 수식키 상태를 알린다(`modifier_notify`).
    fn notify_modifiers(&self, window: c_ulong, time: u32);
}

/// 부모 창에 보낼 X 키 사건. `window` 는 부모 XID, `root` 는 부모 창 화면의 root, `subwindow` 는 운반 표지
/// (`press_book::carry_tag`)다. 창 입구가 그 표지로 운반 번호를 찾는다. state 에는 core 비트와 group 만 둔다.
pub(super) fn key_event(
    fields: KeyFields,
    display: *mut xlib::Display,
    parent: c_ulong,
    root: c_ulong,
    tag: c_ulong,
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
        subwindow: tag,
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

/// 엇나간 키 하나를 창으로 운반한다. 그 누름의 결정을 다시 읽어 버린 누름이면 보내지 않고, 운반 번호를 예약해
/// (다 썼으면 보내지 못한 것으로 본다) 그 표지를 단 키를 `send` 로 보낸 뒤, 송신 결과를 장부에 적는다. 보내지 못한
/// 번호는 다시 쓰지 않는다. 표지 없이 보내지 않는다.
pub(super) fn carry_to_parent(
    bridge: &dyn WebViewKeySink,
    press: Option<PressId>,
    send: impl FnOnce(c_ulong) -> Resend,
) -> Resend {
    let Some(number) = bridge.reserve_carry(press) else {
        tracing::debug!("stray WebView key: no carry number for the resend");
        return Resend::NOT_SENT;
    };
    let resend = send(c_ulong::from(carry_tag(number)));
    bridge.carry_sent(number, press, resend.sent);
    resend
}

/// 키 사건 하나를 부모 창으로 보낸다(`subwindow` 는 운반 표지 `tag`). 먼저 서버를 잡지 않고 창 소유를 보고,
/// 소유했으면 서버 보호 구간 안에서 다시 확인한 뒤 포커스 반환·포인터 조회·송신을 한다.
pub(super) fn send_to_parent(
    ops: &impl XKeyOps,
    fields: KeyFields,
    display: *mut xlib::Display,
    parent: c_ulong,
    root: c_ulong,
    tag: c_ulong,
) -> Resend {
    if !focus_within(ops, ops.input_focus(), parent) {
        tracing::debug!("stray WebView key: X focus is outside the Tasty window");
        return Resend::NOT_SENT;
    }
    ops.protected(|| send_while_protected(ops, fields, display, parent, root, tag))
}

fn send_while_protected(
    ops: &impl XKeyOps,
    fields: KeyFields,
    display: *mut xlib::Display,
    parent: c_ulong,
    root: c_ulong,
    tag: c_ulong,
) -> Resend {
    let focus = ops.input_focus();
    if !focus_within(ops, focus, parent) {
        tracing::debug!(
            focus,
            "stray WebView key: the Tasty window lost the X focus before the resend"
        );
        return Resend::NOT_SENT;
    }
    // X focus 가 자식 창 안이면 winit 은 활성 창을 모른다. 같은 연결의 요청은 차례로 처리되므로 부모의 FocusIn 이
    // 보낸 키보다 먼저 생긴다. 돌리는 요청이 실패해도 키는 보낸다(winit 이 부모의 FocusIn 을 못 볼 뿐 창은 X focus
    // 를 가졌다).
    let returned_from = if focus == parent {
        None
    } else {
        let child = ops.child_holding(focus, parent);
        if ops.set_input_focus(parent) {
            child
        } else {
            tracing::debug!(focus, "stray WebView key: returning the X focus failed");
            None
        }
    };
    let pointer = ops.query_pointer(parent);
    if pointer == Pointer::Failed {
        tracing::debug!("stray WebView key: pointer query failed");
        return Resend {
            sent: false,
            returned_from,
        };
    }
    let mut event = key_event(fields, display, parent, root, tag, pointer);
    let mask = if fields.press {
        xlib::KeyPressMask
    } else {
        xlib::KeyReleaseMask
    };
    let sent = ops.send_event(parent, false, mask, &mut event);
    if !sent {
        tracing::debug!("stray WebView key: XSendEvent failed");
    } else if fields.modifier {
        // 키의 state 는 바뀌기 전 상태라 winit 이 그 값으로 되돌아간다. 바뀐 상태를 이어 알린다.
        ops.notify_modifiers(parent, fields.time);
    }
    Resend {
        sent,
        returned_from,
    }
}

thread_local! {
    /// 이 GUI 스레드의 WebView X 창(부모의 자식 창)과 그 surface. 포커스를 돌린 창을 surface 로 바꾼다.
    static PAGE_WINDOWS: RefCell<HashMap<c_ulong, u32>> = RefCell::default();
}

/// WebView 의 X 창을 그 surface 로 적는다. 창을 지울 때 [`forget_page_window`] 한다.
pub(super) fn note_page_window(window: c_ulong, surface_id: u32) {
    PAGE_WINDOWS.with(|w| w.borrow_mut().insert(window, surface_id));
}

pub(super) fn forget_page_window(window: c_ulong) {
    PAGE_WINDOWS.with(|w| w.borrow_mut().remove(&window));
}

fn page_of_window(window: c_ulong) -> Option<u32> {
    PAGE_WINDOWS.with(|w| w.borrow().get(&window).copied())
}

/// 다시 보낸 결과를 다리에 적는다. 포커스를 돌린 창의 surface 는 송신 결과와 상관없이 회수 기록에 넣는다. 창으로
/// 보내야 했던 새 누름을 보내지 못했으면(`resend` 가 None 이면 보낼 수단이 없음) 그 누름의 반복·뗌은 버리게 한다.
/// 열린 누름의 결정을 따른 누름(`follows`, 반복)을 보내지 못했으면 그 사건만 버리고 결정은 바꾸지 않는다. 이후
/// 사건은 그때의 결정과 펌프 규칙을 따른다. 끝으로 그 누름의 송신 결과가 나왔음을 장부에 알린다(뗌을 보냈으면
/// 기록은 운반 참조로 남고, 못 보냈으면 지운다).
pub(super) fn settle(
    bridge: &dyn WebViewKeySink,
    decision: StrayDecision,
    press: bool,
    resend: Option<Resend>,
    page_of: impl Fn(c_ulong) -> Option<u32>,
) {
    let resend = resend.unwrap_or(Resend::NOT_SENT);
    if let Some(sid) = resend.returned_from.and_then(page_of) {
        bridge.note_focus_returned(sid);
    }
    if press
        && !decision.follows
        && !resend.sent
        && let Some(id) = decision.press
    {
        bridge.note_stray_dropped(id);
    }
    if let Some(id) = decision.press {
        bridge.stray_settled(id);
    }
}

/// [`settle`] 에 이 스레드의 WebView 창 표를 쓴다.
pub(super) fn settle_with_page_windows(
    bridge: &dyn WebViewKeySink,
    decision: StrayDecision,
    press: bool,
    resend: Option<Resend>,
) {
    settle(bridge, decision, press, resend, page_of_window);
}

/// WebView 를 만든 X 연결로 보내는 X 연산. 부모 창 화면의 root 는 만들 때 한 번 읽는다.
pub(super) struct X11KeyOps {
    xlib: xlib::Xlib,
    display: *mut xlib::Display,
    pub(super) parent: c_ulong,
    pub(super) root: c_ulong,
}

impl X11KeyOps {
    /// Xlib 을 열지 못했거나 부모 창 속성을 읽지 못하면 None 이다(그러면 엇나간 키를 보내지 않고 버린다).
    pub(super) fn new(display: *mut xlib::Display, parent: c_ulong) -> Option<Self> {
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
        window == top || self.child_holding(window, top).is_some()
    }

    fn child_holding(&self, window: c_ulong, top: c_ulong) -> Option<c_ulong> {
        let mut w = window;
        // 손상된 부모 관계에서 무한 순회하지 않도록 깊이를 제한한다.
        for _ in 0..32 {
            match self.parent_of(w) {
                Some(parent) if parent == top => return Some(w),
                Some(parent) if parent != 0 && parent != w => w = parent,
                _ => return None,
            }
        }
        None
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

    fn set_input_focus(&self, window: c_ulong) -> bool {
        let trap = ErrorTrap::open(&self.xlib, self.display);
        // SAFETY: 유효한 연결과 winit 이 만든 부모 창이다.
        unsafe {
            (self.xlib.XSetInputFocus)(
                self.display,
                window,
                xlib::RevertToParent,
                xlib::CurrentTime,
            );
        }
        !trap.end()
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

    fn notify_modifiers(&self, window: c_ulong, time: u32) {
        if let Err(error) = super::modifier_notify::send(self.display, window, time) {
            tracing::warn!("stray WebView key: the modifier state was not sent: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    const PARENT: c_ulong = 100;
    const ROOT: c_ulong = 1000;
    const OWN: c_ulong = 200;
    /// OWN 안의 창(WebView 위젯의 GDK 창). 포커스를 줄 때 X focus 는 여기 있다.
    const OWN_INNER: c_ulong = 201;
    const OTHER_CHILD: c_ulong = 300;
    const OUTSIDE: c_ulong = 900;

    const SENT_NOT_RETURNED: Resend = Resend {
        sent: true,
        returned_from: None,
    };

    /// 부모 아래 자식 둘(OWN·OTHER_CHILD, OWN 안에 OWN_INNER)과 바깥 창 하나가 있는 대역. 부른 연산을 차례로 적는다.
    struct FakeOps {
        focus: Cell<c_ulong>,
        /// 서버 보호 구간을 잡을 때 다른 클라이언트가 이미 옮겨 둔 X focus.
        focus_at_grab: Option<c_ulong>,
        pointer: Pointer,
        focus_ok: bool,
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
                focus_ok: true,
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
            window == top || self.child_holding(window, top).is_some()
        }

        fn child_holding(&self, window: c_ulong, top: c_ulong) -> Option<c_ulong> {
            match (window, top) {
                (OWN | OWN_INNER, PARENT) => Some(OWN),
                (OTHER_CHILD, PARENT) => Some(OTHER_CHILD),
                (OWN_INNER, OWN) => Some(OWN_INNER),
                _ => None,
            }
        }

        fn query_pointer(&self, _window: c_ulong) -> Pointer {
            self.pointer
        }

        fn set_input_focus(&self, window: c_ulong) -> bool {
            self.calls.borrow_mut().push(format!("focus {window}"));
            if self.focus_ok {
                self.focus.set(window);
            }
            self.focus_ok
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

        fn notify_modifiers(&self, window: c_ulong, time: u32) {
            self.calls
                .borrow_mut()
                .push(format!("modifiers {window} at {time}"));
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
            modifier: false,
        }
    }

    /// 시험 운반 표지.
    const TAG: c_ulong = 0x8000_0003;

    fn send(ops: &FakeOps, press: bool) -> Resend {
        send_to_parent(ops, fields(press), std::ptr::null_mut(), PARENT, ROOT, TAG)
    }

    /// 사건 구성: core 비트와 group 비트, Meta 같은 GDK 가상 비트는 뺀다. root 는 부모 화면의 root, subwindow 는 운반
    /// 표지. 좌표
    /// 세 경우: 같은 화면은 그대로, 다른 화면은 0·0 과 `same_screen` 거짓, 조회 오류는 보내지 않는다.
    #[test]
    fn the_resent_key_event_carries_the_core_state_and_the_group() {
        let ev = key_event(
            fields(true),
            std::ptr::null_mut(),
            PARENT,
            ROOT,
            TAG,
            Pointer::SameScreen {
                x: 5,
                y: 6,
                x_root: 50,
                y_root: 60,
            },
        );
        assert_eq!(ev.type_, xlib::KeyPress);
        assert_eq!(ev.state, 0b101 | (1 << 13));
        assert_eq!((ev.window, ev.root, ev.subwindow), (PARENT, ROOT, TAG));
        assert_eq!((ev.x, ev.y, ev.x_root, ev.y_root), (5, 6, 50, 60));
        assert_eq!(ev.same_screen, xlib::True);
        assert_eq!((ev.keycode, ev.time), (38, 1234));
        let other = key_event(
            fields(false),
            std::ptr::null_mut(),
            PARENT,
            ROOT,
            TAG,
            Pointer::OtherScreen,
        );
        assert_eq!(other.type_, xlib::KeyRelease);
        assert_eq!((other.x, other.y, other.same_screen), (0, 0, xlib::False));
        let mut ops = FakeOps::new(PARENT);
        ops.pointer = Pointer::Failed;
        assert_eq!(send(&ops, true), Resend::NOT_SENT);
        assert!(ops.sent.borrow().is_empty(), "조회 오류면 보내지 않는다");
    }

    /// 송신 인자: 부모 XID, propagate 거짓, 누름은 KeyPressMask, 뗌은 KeyReleaseMask.
    #[test]
    fn the_key_goes_to_the_parent_without_propagation() {
        for (press, mask) in [(true, xlib::KeyPressMask), (false, xlib::KeyReleaseMask)] {
            let ops = FakeOps::new(PARENT);
            assert_eq!(send(&ops, press), SENT_NOT_RETURNED);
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
        assert_eq!(send(&ops, true), Resend::NOT_SENT, "송신 실패");
    }

    /// 수식키는 누름·뗌 모두 키를 보낸 뒤 같은 보호 구간에서 수식키 상태를 알린다. 키를 보내지 못했으면 알리지 않는다.
    #[test]
    fn a_resent_modifier_is_followed_by_the_modifier_state() {
        let send = |ops: &FakeOps, press| {
            let fields = KeyFields {
                modifier: true,
                ..fields(press)
            };
            send_to_parent(ops, fields, std::ptr::null_mut(), PARENT, ROOT, TAG)
        };
        for press in [true, false] {
            let ops = FakeOps::new(PARENT);
            assert_eq!(send(&ops, press), SENT_NOT_RETURNED);
            assert_eq!(
                *ops.calls.borrow(),
                ["grab", "send 100", "modifiers 100 at 1234", "ungrab"],
                "press {press}"
            );
        }
        let mut ops = FakeOps::new(PARENT);
        ops.send_ok = false;
        assert_eq!(send(&ops, true), Resend::NOT_SENT);
        assert_eq!(*ops.calls.borrow(), ["grab", "send 100", "ungrab"]);
    }

    /// 송신 직전 X focus 가 부모 밖·None·PointerRoot 면 서버를 잡지도 보내지도 않는다.
    #[test]
    fn no_key_is_sent_while_the_x_focus_is_outside_the_window() {
        for focus in [OUTSIDE, 0, FOCUS_POINTER_ROOT] {
            let ops = FakeOps::new(focus);
            assert_eq!(send(&ops, true), Resend::NOT_SENT, "focus {focus}");
            assert!(ops.calls.borrow().is_empty(), "focus {focus}");
        }
    }

    /// X focus 가 자식 안이면 부모로 먼저 돌린 뒤 보낸다. 돌린 창은 X focus 를 품은 부모의 자식 창이다: 키를 받은
    /// WebView 안(그 GDK 창)이든 다른 자식이든 그 창을 돌려준다.
    #[test]
    fn the_x_focus_returns_to_the_parent_before_the_key_is_sent() {
        for (focus, from) in [(OWN_INNER, OWN), (OWN, OWN), (OTHER_CHILD, OTHER_CHILD)] {
            let ops = FakeOps::new(focus);
            assert_eq!(
                send(&ops, true),
                Resend {
                    sent: true,
                    returned_from: Some(from)
                },
                "focus {focus}"
            );
            assert_eq!(
                *ops.calls.borrow(),
                ["grab", "focus 100", "send 100", "ungrab"],
                "focus {focus}"
            );
        }
    }

    /// 포커스 반환은 송신과 따로 정산한다: [자식 쥠, 포인터 조회 실패]·[자식 쥠, 송신 실패]는 돌린 창을 싣고 보내지
    /// 않았다고 한다. [반환 요청 오류, 송신 성공]은 돌리지 않았다고 한다.
    #[test]
    fn the_focus_return_is_settled_apart_from_the_send() {
        let mut query_fails = FakeOps::new(OWN_INNER);
        query_fails.pointer = Pointer::Failed;
        let mut send_fails = FakeOps::new(OWN_INNER);
        send_fails.send_ok = false;
        for (label, ops) in [("query", &query_fails), ("send", &send_fails)] {
            assert_eq!(
                send(ops, true),
                Resend {
                    sent: false,
                    returned_from: Some(OWN)
                },
                "{label}"
            );
        }
        let mut focus_fails = FakeOps::new(OWN_INNER);
        focus_fails.focus_ok = false;
        assert_eq!(send(&focus_fails, true), SENT_NOT_RETURNED);
        assert_eq!(
            *focus_fails.calls.borrow(),
            ["grab", "focus 100", "send 100", "ungrab"]
        );
    }

    /// 서버를 잡지 않은 첫 확인 뒤 다른 클라이언트가 X focus 를 창 밖으로 옮겼으면, 보호 구간 안의 확인이 그것을 보고
    /// 포커스를 돌리지도 보내지도 않는다. 첫 확인 때 X focus 가 자식(포커스를 돌릴 경우)이든 부모든 같다. 창이 없어진
    /// 경우(X focus 가 None 으로 돌아감)도 같다.
    #[test]
    fn an_activation_by_another_client_before_the_grab_stops_the_resend() {
        for (first, at_grab) in [(OWN_INNER, OUTSIDE), (PARENT, OUTSIDE), (OWN_INNER, 0)] {
            let mut ops = FakeOps::new(first);
            ops.focus_at_grab = Some(at_grab);
            assert_eq!(send(&ops, true), Resend::NOT_SENT, "{first} -> {at_grab}");
            assert_eq!(
                *ops.calls.borrow(),
                ["grab", "ungrab"],
                "{first} -> {at_grab}"
            );
        }
    }

    /// 다리 정산: 돌린 창의 surface 는 송신 결과와 상관없이 포커스 반환으로 적고, 보내지 못한 누름은 버림으로 적는다.
    /// 표에 없는 창(WebView 가 아닌 자식)은 적지 않는다. 보낼 수단이 없으면(None) 버림이다.
    #[test]
    fn the_bridge_records_the_page_that_lost_the_focus_and_the_dropped_press() {
        use crate::webview::{StrayRoute, WebViewKeyBridge};
        const B: u32 = 7;
        const L: u32 = 9;
        let page_of = |w| match w {
            OWN => Some(B),
            OTHER_CHILD => Some(L),
            _ => None,
        };
        let cases = [
            (
                Some(Resend {
                    sent: false,
                    returned_from: Some(OWN),
                }),
                vec![B],
                true,
            ),
            (
                Some(Resend {
                    sent: true,
                    returned_from: Some(OTHER_CHILD),
                }),
                vec![L],
                false,
            ),
            (Some(SENT_NOT_RETURNED), vec![], false),
            (
                Some(Resend {
                    sent: true,
                    returned_from: Some(OUTSIDE),
                }),
                vec![],
                false,
            ),
            (None, vec![], true),
        ];
        for (resend, returned, dropped) in cases {
            let bridge = WebViewKeyBridge::new();
            let press = bridge.stray_decision(B, 38, true);
            assert_eq!(press.route, StrayRoute::Window);
            assert!(!press.follows, "새 판정");
            settle(&bridge, press, true, resend, page_of);
            assert_eq!(bridge.take_focus_returned(), returned, "{resend:?}");
            let next = if dropped {
                StrayRoute::Drop
            } else {
                StrayRoute::Window
            };
            assert_eq!(bridge.stray_route(B, 38, true), next, "반복 {resend:?}");
            assert_eq!(bridge.stray_route(B, 38, false), next, "뗌 {resend:?}");
        }
    }

    /// 서버가 뗀 것으로 본 창 행의 기다림(표시 뒤 시작한 GTK 펌프)이 끝난 뒤 온 누름은 새 판정으로 그 행을 덮는다
    /// (`follows` 거짓). 그 누름을 보내지 못하면 버림 행이 되어 뒤 반복·뗌을 버린다.
    #[test]
    fn a_failed_new_press_over_a_released_row_after_the_pump_drops_the_key() {
        use crate::webview::{KeyMap, StrayRoute, WebViewKeyBridge};
        const B: u32 = 7;
        let bridge = WebViewKeyBridge::new();
        let first = bridge.stray_decision(B, 38, true);
        settle(&bridge, first, true, Some(SENT_NOT_RETURNED), |_| None);
        bridge.settle_window_keys(Some(KeyMap::default()));
        bridge.begin_gtk_pump();
        bridge.end_gtk_pump();
        assert!(!bridge.window_key_held(), "기다림이 끝났다");
        let press = bridge.stray_decision(B, 38, true);
        assert_eq!(press.route, StrayRoute::Window, "새 판정의 행선");
        assert!(!press.follows, "펌프가 끝난 행의 누름은 새 판정");
        settle(&bridge, press, true, Some(Resend::NOT_SENT), |_| None);
        assert_eq!(
            bridge.stray_route(B, 38, true),
            StrayRoute::Drop,
            "새 누름 실패 뒤 반복"
        );
        assert_eq!(
            bridge.stray_route(B, 38, false),
            StrayRoute::Drop,
            "새 누름 실패 뒤 뗌"
        );
    }

    /// 창 행을 따른 누름(반복)을 보내지 못하면 그 사건만 버린다: 행은 창에 남아 뒤 반복·뗌을 창으로 판정한다.
    #[test]
    fn a_failed_repeat_send_keeps_the_window_row() {
        use crate::webview::{StrayRoute, WebViewKeyBridge};
        const B: u32 = 7;
        let bridge = WebViewKeyBridge::new();
        let press = bridge.stray_decision(B, 38, true);
        assert_eq!((press.route, press.follows), (StrayRoute::Window, false));
        assert!(press.press.is_some());
        settle(&bridge, press, true, Some(SENT_NOT_RETURNED), |_| None);
        let repeat = bridge.stray_decision(B, 38, true);
        assert_eq!(
            (repeat.route, repeat.follows, repeat.press),
            (StrayRoute::Window, true, press.press),
            "반복"
        );
        settle(&bridge, repeat, true, Some(Resend::NOT_SENT), |_| None);
        assert!(bridge.window_key_held(), "행이 창에 남는다");
        assert_eq!(
            bridge.stray_route(B, 38, true),
            StrayRoute::Window,
            "뒤 반복"
        );
        assert_eq!(
            bridge.stray_route(B, 38, false),
            StrayRoute::Window,
            "뒤 뗌"
        );
    }

    /// 서버가 뗀 것으로 본 창 행이 GTK 펌프를 기다리는 동안 그 행을 따른 반복을 보내지 못해도 행은 같은 표시로 남는다:
    /// 미룸은 이어지고, 표시 뒤 시작한 그 펌프가 끝나면 끝나며, 뒤 뗌은 창으로 판정한다.
    #[test]
    fn a_failed_repeat_send_keeps_a_waiting_released_row() {
        use crate::webview::{KeyMap, StrayRoute, WebViewKeyBridge};
        const B: u32 = 7;
        let bridge = WebViewKeyBridge::new();
        let press = bridge.stray_decision(B, 38, true);
        settle(&bridge, press, true, Some(SENT_NOT_RETURNED), |_| None);
        bridge.settle_window_keys(Some(KeyMap::default()));
        bridge.begin_gtk_pump();
        let repeat = bridge.stray_decision(B, 38, true);
        assert_eq!(repeat.route, StrayRoute::Window, "반복");
        assert!(repeat.follows, "기존 행을 따른다");
        settle(&bridge, repeat, true, Some(Resend::NOT_SENT), |_| None);
        assert!(bridge.window_key_held(), "기다리는 행이 남는다");
        bridge.end_gtk_pump();
        assert!(
            !bridge.window_key_held(),
            "표시 뒤 시작한 펌프가 끝나 미룸 끝"
        );
        assert_eq!(
            bridge.stray_route(B, 38, false),
            StrayRoute::Window,
            "뒤 뗌"
        );
    }

    /// 운반 송신 순서(§2.4): 번호를 예약해 그 표지로 보내고, 보냈으면 운반 표에 적는다. 보내지 못한 번호는 적지 않아
    /// 창에 와도 누름을 찾지 않는다. 버린 누름과 번호 고갈이면 보내지 않는다.
    #[test]
    fn a_carried_key_is_tagged_and_recorded_only_when_sent() {
        use crate::webview::WebViewKeyBridge;
        use crate::webview::press_book::{WindowKey, WindowOrigin, carry_of_tag};
        const B: u32 = 7;
        let bridge = WebViewKeyBridge::new();
        let press = bridge.stray_decision(B, 38, true).press;
        let tags = RefCell::new(Vec::new());
        let sent = carry_to_parent(&bridge, press, |tag| {
            tags.borrow_mut().push(tag);
            SENT_NOT_RETURNED
        });
        assert_eq!(sent, SENT_NOT_RETURNED);
        let unsent = carry_to_parent(&bridge, press, |tag| {
            tags.borrow_mut().push(tag);
            Resend::NOT_SENT
        });
        assert_eq!(unsent, Resend::NOT_SENT);
        let numbers: Vec<u32> = tags
            .into_inner()
            .into_iter()
            .map(|tag| carry_of_tag(u32::try_from(tag).unwrap()).expect("운반 표지"))
            .collect();
        assert_eq!(numbers.len(), 2);
        assert_ne!(numbers[0], numbers[1]);
        bridge.note_stray_dropped(press.unwrap());
        let effect = |n| bridge.window_key(38, true, WindowOrigin::Carry(n)).0;
        assert_eq!(effect(numbers[1]), WindowKey::Pass, "보내지 못한 번호");
        assert_eq!(
            effect(numbers[0]),
            WindowKey::Swallow,
            "보낸 번호는 그 누름"
        );
        let called = Cell::new(false);
        let resend = carry_to_parent(&bridge, press, |_| {
            called.set(true);
            SENT_NOT_RETURNED
        });
        assert_eq!(resend, Resend::NOT_SENT, "버린 누름");
        assert!(!called.get());
    }

    /// GTK 뗌을 창으로 운반하면 그 누름의 down 운반이 이미 도착했어도 기록은 송신 결과까지 남는다. 보냈으면 뗌 운반이
    /// 도착할 때까지 남고, 보내지 못했으면 `settle` 에서 지운다.
    #[test]
    fn a_carried_release_keeps_its_press_until_the_send_settles() {
        use crate::webview::WebViewKeyBridge;
        use crate::webview::press_book::{WindowKey, WindowOrigin, carry_of_tag};
        const B: u32 = 7;
        let number = |tag: c_ulong| carry_of_tag(u32::try_from(tag).unwrap()).expect("운반 표지");
        for result in [SENT_NOT_RETURNED, Resend::NOT_SENT] {
            let bridge = WebViewKeyBridge::new();
            let tag = Cell::new(0);
            let down = bridge.stray_decision(B, 38, true);
            let resend = carry_to_parent(&bridge, down.press, |t| {
                tag.set(t);
                SENT_NOT_RETURNED
            });
            settle(&bridge, down, true, Some(resend), |_| None);
            let (effect, _) = bridge.window_key(38, true, WindowOrigin::Carry(number(tag.get())));
            assert_eq!(effect, WindowKey::Pass);
            assert_eq!(bridge.stray_records(), 1, "열린 누름");
            let up = bridge.stray_decision(B, 38, false);
            let resend = carry_to_parent(&bridge, up.press, |t| {
                tag.set(t);
                result
            });
            settle(&bridge, up, false, Some(resend), |_| None);
            if result.sent {
                assert_eq!(bridge.stray_records(), 1, "뗌 운반이 누름을 가리킨다");
                bridge.window_key(38, false, WindowOrigin::Carry(number(tag.get())));
            }
            assert_eq!(bridge.stray_records(), 0, "{result:?}");
        }
    }

    /// 운반 번호를 다 썼으면 보내지 못한 것과 같다: 창으로 보내야 했던 새 누름은 버리고 그 반복·뗌도 버린다.
    #[test]
    fn an_exhausted_carry_number_drops_the_new_press() {
        use crate::webview::press_book::{CARRY_TAG, set_next_carry_number};
        use crate::webview::{StrayRoute, WebViewKeyBridge};
        const B: u32 = 7;
        let bridge = WebViewKeyBridge::new();
        set_next_carry_number(CARRY_TAG);
        let press = bridge.stray_decision(B, 38, true);
        let called = Cell::new(false);
        let resend = carry_to_parent(&bridge, press.press, |_| {
            called.set(true);
            SENT_NOT_RETURNED
        });
        set_next_carry_number(0);
        assert_eq!(resend, Resend::NOT_SENT);
        assert!(!called.get(), "표지 없이 보내지 않는다");
        settle(&bridge, press, true, Some(resend), |_| None);
        assert_eq!(bridge.stray_route(B, 38, true), StrayRoute::Drop);
        assert_eq!(bridge.stray_route(B, 38, false), StrayRoute::Drop);
    }
}

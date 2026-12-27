//! 하위 메뉴를 실제 GTK 메뉴와 XTest 포인터·키 입력으로 확인한다. 실제 메뉴가 뜨고 입력을 주입하므로
//! 격리 X11 디스플레이(Xvfb 등)에서만 실행한다. GTK는 처음 초기화한 스레드에서만 쓸 수 있고 시험 하네스는
//! 시험마다 스레드를 새로 만들므로, 시험 하나를 프로세스 하나로 실행한다
//! (`docs/dev-guide/context-menu.md`의 "Linux 구현").

use super::*;
use crate::native_menu::MenuHandle;
use x11_dl::{xlib, xtest};

/// 메뉴를 여는 창과 입력을 GTK와 다른 X 연결에 둔다. 앱에서도 winit 창은 GTK의 연결에 속하지 않으므로
/// 메뉴 밖 클릭은 grab을 통해서만 메뉴에 전달된다.
struct Driver {
    xlib: xlib::Xlib,
    xtest: xtest::Xf86vmode,
    display: *mut xlib::Display,
    anchor: xlib::Window,
}

const SCREEN_MARGIN: i32 = 4;

// SAFETY(모듈 공통): display는 Driver가 소유한 연결이고 모든 호출은 시험 스레드 하나에서 한다.
#[allow(clippy::multiple_unsafe_ops_per_block)]
impl Driver {
    fn new() -> Self {
        // 메뉴를 열지 못한 이유는 백엔드가 경고 로그로만 알린다.
        // 한 시험이 Driver를 여러 번 만들면 두 번째부터는 이미 설정돼 있다.
        let _already_set = tracing_subscriber::fmt().with_test_writer().try_init();
        assert!(ensure_gtk(), "이 시험은 X11 디스플레이가 있어야 한다");
        let xlib = xlib::Xlib::open().expect("libX11");
        let xtest = xtest::Xf86vmode::open().expect("libXtst");
        // SAFETY: 위 모듈 공통 조건. 창은 이 연결이 만들고 Drop에서 연결과 함께 사라진다.
        let (display, anchor) = unsafe {
            let display = (xlib.XOpenDisplay)(std::ptr::null());
            assert!(!display.is_null(), "X display");
            let root = (xlib.XDefaultRootWindow)(display);
            let anchor = (xlib.XCreateSimpleWindow)(display, root, 0, 0, 900, 500, 0, 0, 0);
            (xlib.XSelectInput)(display, anchor, xlib::ButtonPressMask);
            (xlib.XMapRaised)(display, anchor);
            (xlib.XSync)(display, xlib::False);
            (display, anchor)
        };
        let driver = Self {
            xlib,
            xtest,
            display,
            anchor,
        };
        driver.move_to(SCREEN_MARGIN, 490);
        driver
    }

    fn sync(&self) {
        // SAFETY: 모듈 공통 조건.
        unsafe { (self.xlib.XSync)(self.display, xlib::False) };
    }

    fn screen_width(&self) -> i32 {
        // SAFETY: 모듈 공통 조건. 기본 화면의 폭만 읽는다.
        unsafe { (self.xlib.XDisplayWidth)(self.display, (self.xlib.XDefaultScreen)(self.display)) }
    }

    fn move_to(&self, x: i32, y: i32) {
        // SAFETY: 모듈 공통 조건.
        unsafe { (self.xtest.XTestFakeMotionEvent)(self.display, -1, x, y, 0) };
        self.sync();
    }

    fn button(&self, button: std::os::raw::c_uint, pressed: std::os::raw::c_int) {
        // SAFETY: 모듈 공통 조건.
        unsafe { (self.xtest.XTestFakeButtonEvent)(self.display, button, pressed, 0) };
        self.sync();
    }

    fn click(&self) {
        self.button(1, xlib::True);
        self.button(1, xlib::False);
    }

    fn key(&self, keysym: std::os::raw::c_uint) {
        for pressed in [xlib::True, xlib::False] {
            // SAFETY: 모듈 공통 조건.
            unsafe {
                let code = (self.xlib.XKeysymToKeycode)(self.display, keysym.into());
                (self.xtest.XTestFakeKeyEvent)(self.display, code.into(), pressed, 0);
            }
        }
        self.sync();
    }

    /// 다른 클라이언트가 포인터나 키보드를 잡고 있지 않은지. 잡아 보고 바로 푼다.
    fn no_grab_left(&self) -> bool {
        // SAFETY: 모듈 공통 조건.
        unsafe {
            let pointer = (self.xlib.XGrabPointer)(
                self.display,
                self.anchor,
                xlib::False,
                0,
                xlib::GrabModeAsync,
                xlib::GrabModeAsync,
                0,
                0,
                xlib::CurrentTime,
            );
            let keyboard = (self.xlib.XGrabKeyboard)(
                self.display,
                self.anchor,
                xlib::False,
                xlib::GrabModeAsync,
                xlib::GrabModeAsync,
                xlib::CurrentTime,
            );
            (self.xlib.XUngrabPointer)(self.display, xlib::CurrentTime);
            (self.xlib.XUngrabKeyboard)(self.display, xlib::CurrentTime);
            self.sync();
            pointer == xlib::GrabSuccess && keyboard == xlib::GrabSuccess
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        // SAFETY: 이 객체가 연 연결을 한 번만 닫는다.
        unsafe { (self.xlib.XCloseDisplay)(self.display) };
    }
}

struct Open<'a> {
    driver: &'a Driver,
    handle: Option<MenuHandle>,
    tree: tree::MenuTree,
    result: Option<Option<u32>>,
}

impl<'a> Open<'a> {
    fn new(driver: &'a Driver, x: f64, items: &[MenuItem]) -> Self {
        let MenuOutcome::Pending(handle) =
            show_context_menu(&super::tests::XlibWindow(driver.anchor), x, 30.0, items)
        else {
            panic!("GTK must return Pending");
        };
        let super::super::HandleImpl::Gtk(gtk_handle) = &handle.0 else {
            panic!("GTK handle");
        };
        let (tree, grabbed) = (gtk_handle.tree.clone(), Rc::clone(&gtk_handle.grabbed));
        let mut open = Self {
            driver,
            handle: Some(handle),
            tree,
            result: None,
        };
        open.until("메뉴가 뜨고 grab을 잡는다", |o| {
            o.mapped(0) && grabbed.get()
        });
        open
    }

    fn mapped(&self, menu: usize) -> bool {
        self.tree.menus().get(menu).is_some_and(|m| m.is_mapped())
    }

    fn pump(&mut self) {
        match self.handle.as_mut() {
            Some(handle) if self.result.is_none() => self.result = handle.poll(),
            _ => {
                while gtk::events_pending() {
                    gtk::main_iteration_do(false);
                }
            }
        }
        tasty_utils::time::sleep(Duration::from_millis(5));
    }

    // holds_by 로 바꾸지 않는다. poll 이 GTK 이벤트를 처리하는 진행이라 관측만으로는 상태가 바뀌지 않는다.
    fn until(&mut self, what: &str, cond: impl Fn(&Self) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !cond(self) {
            assert!(std::time::Instant::now() < deadline, "시간 초과: {what}");
            self.pump();
        }
    }

    fn pump_for(&mut self, time: Duration) {
        let end = std::time::Instant::now() + time;
        while std::time::Instant::now() < end {
            self.pump();
        }
    }

    /// `menu`번째 메뉴(부모가 앞에 오는 순서)의 `row`번째 행 가운데로 포인터를 옮긴다.
    fn hover(&mut self, menu: usize, row: usize) {
        let menu = self.tree.menus()[menu].clone();
        let (_, x, y) = menu.window().expect("menu window").origin();
        let row = menu.children()[row].allocation();
        self.driver.move_to(
            x + row.x() + row.width() / 2,
            y + row.y() + row.height() / 2,
        );
    }

    /// 실제 마우스처럼 여러 이동 이벤트로 나눠 옮긴다. GTK는 한 번에 건너뛴 이동으로는 펼친 하위 메뉴를 접지 않는다.
    fn glide(&mut self, menu: usize, from: usize, to: usize) {
        let menu = self.tree.menus()[menu].clone();
        let (_, x, y) = menu.window().expect("menu window").origin();
        let center = |row: usize| {
            let row = menu.children()[row].allocation();
            (
                x + row.x() + row.width() / 2,
                y + row.y() + row.height() / 2,
            )
        };
        let ((x0, y0), (x1, y1)) = (center(from), center(to));
        for step in 1..=20 {
            let at = |a: i32, b: i32| a + (b - a) * step / 20;
            self.driver.move_to(at(x0, x1), at(y0, y1));
            self.pump_for(Duration::from_millis(15));
        }
    }

    /// 부모 행 위로 옮겨 `child`번째 메뉴를 펼친다.
    fn expand(&mut self, menu: usize, row: usize, child: usize) {
        self.hover(menu, row);
        self.until("하위 메뉴가 펼쳐진다", |o| o.mapped(child));
    }

    fn key(&mut self, keysym: std::os::raw::c_uint) {
        self.driver.key(keysym);
        self.pump_for(Duration::from_millis(50));
    }

    fn finish(&mut self) -> Option<u32> {
        self.until("메뉴가 닫힌다", |o| o.result.is_some());
        self.assert_closed();
        self.result.flatten()
    }

    /// 펼침 지연이 지난 뒤에도 메뉴 창과 grab이 남지 않는다.
    fn assert_closed(&mut self) {
        self.pump_for(Duration::from_millis(600));
        for (i, menu) in self.tree.menus().iter().enumerate() {
            assert!(!menu.is_mapped(), "{i}번째 메뉴 창이 남았다");
        }
        assert!(self.driver.no_grab_left(), "grab이 남았다");
    }
}

/// 메뉴 순서: 0 최상위, 1 "Move to", 2 "Nested". 비활성 부모와 자식 없는 부모도 둔다.
fn items() -> Vec<MenuItem> {
    vec![
        MenuItem::new(1, "Rename"),
        MenuItem::submenu(
            "Move to",
            vec![
                MenuItem::new(11, "First"),
                MenuItem::separator(),
                MenuItem::disabled(12, "Disabled child").with_tooltip("Unavailable"),
                MenuItem::submenu("Nested", vec![MenuItem::new(21, "Deep")]),
            ],
        ),
        MenuItem {
            enabled: false,
            ..MenuItem::submenu("Disabled parent", vec![MenuItem::new(31, "Unreachable")])
        },
        MenuItem::submenu("Empty parent", Vec::new()),
        MenuItem::new(2, "Close"),
    ]
}

#[test]
#[ignore]
fn submenu_child_click_returns_the_child_id() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    let rows = open.tree.menus()[1].children();
    assert!(!rows[2].is_sensitive());
    assert_eq!(rows[2].tooltip_text().as_deref(), Some("Unavailable"));
    open.hover(1, 0);
    driver.click();
    assert_eq!(open.finish(), Some(11));
}

#[test]
#[ignore]
fn submenu_of_a_submenu_returns_its_child_id() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    open.expand(1, 3, 2);
    open.hover(2, 0);
    driver.click();
    assert_eq!(open.finish(), Some(21));
}

#[test]
#[ignore]
fn submenu_parent_and_disabled_child_clicks_keep_the_menu_open() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    driver.click();
    open.pump_for(Duration::from_millis(100));
    assert!(open.result.is_none() && open.mapped(1), "부모 클릭");
    open.hover(1, 2);
    driver.click();
    open.pump_for(Duration::from_millis(100));
    assert!(open.result.is_none() && open.mapped(1), "비활성 자식 클릭");
    open.handle.as_mut().unwrap().dismiss();
    assert_eq!(open.finish(), None);
}

#[test]
#[ignore]
fn submenu_outside_click_closes_every_menu() {
    for nested in [false, true] {
        let driver = Driver::new();
        let mut open = Open::new(&driver, 30.0, &items());
        open.expand(0, 1, 1);
        if nested {
            open.expand(1, 3, 2);
        }
        driver.move_to(800, 450);
        driver.click();
        assert_eq!(open.finish(), None, "nested={nested}");
    }
}

/// 메뉴를 연 창 위의 우클릭은 누른 자리와 버튼이 아직 눌려 있는지를 남긴다. 좌클릭과 다른 창 위의 우클릭은 남기지 않는다.
#[test]
#[ignore]
fn an_outside_right_press_leaves_its_place() {
    use crate::native_menu::OutsideSecondaryPress;
    let driver = Driver::new();
    let press = |held| {
        let (x, y) = (800.0, 450.0);
        Some(OutsideSecondaryPress { x, y, held })
    };
    for (button, at, held, expected) in [
        (3, (800, 450), false, press(false)),
        (3, (800, 450), true, press(true)),
        (1, (800, 450), false, None),
        (3, (950, 550), false, None),
    ] {
        let mut open = Open::new(&driver, 30.0, &items());
        driver.move_to(at.0, at.1);
        driver.button(button, xlib::True);
        if !held {
            driver.button(button, xlib::False);
        }
        open.until("메뉴가 닫힌다", |o| o.result.is_some());
        let left = open.handle.as_mut().unwrap().take_outside_secondary_press();
        if held {
            driver.button(button, xlib::False);
        }
        assert_eq!(left, expected, "button={button} at={at:?} held={held}");
        assert_eq!(open.finish(), None);
    }
}

/// 하위 메뉴가 접힌 뒤에도 바깥 클릭이 메뉴에 전달돼야 한다.
#[test]
#[ignore]
fn submenu_folded_again_still_closes_on_an_outside_click() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    open.glide(0, 1, 4);
    open.until("하위 메뉴가 접힌다", |o| !o.mapped(1));
    assert!(open.mapped(0) && open.result.is_none());
    driver.move_to(800, 450);
    driver.click();
    assert_eq!(open.finish(), None);
}

#[test]
#[ignore]
fn submenu_dismiss_closes_open_and_about_to_open_menus() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    open.expand(1, 3, 2);
    open.handle.as_mut().unwrap().dismiss();
    assert_eq!(open.finish(), None);

    // 펼침 지연이 흐르는 중에 닫는다.
    let mut open = Open::new(&driver, 30.0, &items());
    open.hover(0, 1);
    open.pump();
    assert!(!open.mapped(1), "아직 펼쳐지지 않았다");
    open.handle.as_mut().unwrap().dismiss();
    assert_eq!(open.finish(), None);
}

#[test]
#[ignore]
fn submenu_is_closed_by_the_watchdog() {
    let _timeout =
        tasty_test_support::EnvVarGuard::set("TASTY_DEBUG_NATIVE_MENU_TIMEOUT_MS", "1500");
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    open.expand(1, 3, 2);
    assert_eq!(open.finish(), None);
}

/// 먼저 닫힌 메뉴의 결과를 회수하기 전에 워치독이 발화해도 정리가 끝난다. 발화한 once 소스는 스스로 사라진다.
#[test]
#[ignore]
fn watchdog_firing_after_a_dismiss_still_cleans_up() {
    const TIMEOUT: Duration = Duration::from_millis(1500);
    let _timeout =
        tasty_test_support::EnvVarGuard::set("TASTY_DEBUG_NATIVE_MENU_TIMEOUT_MS", "1500");
    let driver = Driver::new();
    for collect in [true, false] {
        let mut open = Open::new(&driver, 30.0, &items());
        open.handle.as_mut().unwrap().dismiss();
        // 닫힌 뒤 아무도 poll하지 않는 동안 기한이 지난다.
        tasty_utils::time::sleep(TIMEOUT);
        if collect {
            assert_eq!(open.finish(), None);
        } else {
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            drop(open.handle.take());
            open.assert_closed();
        }
    }
}

#[test]
#[ignore]
fn submenu_is_closed_when_the_handle_is_dropped() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    open.expand(1, 3, 2);
    // 창이 실제로 사라지는지 보려고 메뉴를 시험이 붙들고 있는다.
    let menus = open.tree.menus();
    drop(open.handle.take());
    open.assert_closed();
    assert_eq!(menus.len(), 4);
}

#[test]
#[ignore]
fn submenu_of_a_disabled_or_empty_parent_does_not_open() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    for row in [2, 3] {
        assert!(!open.tree.menus()[0].children()[row].is_sensitive());
        open.hover(0, row);
        driver.click();
        open.pump_for(Duration::from_millis(600));
        let mapped = open.tree.menus().iter().filter(|m| m.is_mapped()).count();
        assert_eq!((mapped, open.result), (1, None), "row={row}");
    }
    open.handle.as_mut().unwrap().dismiss();
    assert_eq!(open.finish(), None);
}

#[test]
#[ignore]
fn submenu_opens_closes_and_selects_with_the_keyboard() {
    use x11_dl::keysym::{XK_Down, XK_Escape, XK_Left, XK_Return, XK_Right};
    let driver = Driver::new();
    let mut open = Open::new(&driver, 30.0, &items());
    open.key(XK_Down);
    open.key(XK_Down);
    open.key(XK_Right);
    open.until("오른쪽 키로 펼쳐진다", |o| o.mapped(1));
    open.key(XK_Return);
    assert_eq!(open.finish(), Some(11));

    // 왼쪽 키는 부모 행으로 돌아가고, 하위 메뉴는 다른 행으로 옮길 때 접힌다(GTK의 동작).
    let mut open = Open::new(&driver, 30.0, &items());
    open.key(XK_Down);
    open.key(XK_Down);
    open.key(XK_Right);
    open.until("오른쪽 키로 펼쳐진다", |o| o.mapped(1));
    open.key(XK_Left);
    open.key(XK_Down);
    open.until("아래 행으로 옮기면 접힌다", |o| !o.mapped(1));
    assert!(open.mapped(0) && open.result.is_none());
    open.key(XK_Return);
    assert_eq!(open.finish(), Some(2));

    let mut open = Open::new(&driver, 30.0, &items());
    open.expand(0, 1, 1);
    open.key(XK_Escape);
    assert_eq!(open.finish(), None);
}

/// 오른쪽에 자리가 없으면 GTK가 하위 메뉴를 부모의 왼쪽에 펼친다.
#[test]
#[ignore]
fn submenu_at_the_right_edge_opens_to_the_left() {
    let driver = Driver::new();
    let mut open = Open::new(&driver, f64::from(driver.screen_width() - 2), &items());
    open.expand(0, 1, 1);
    let left = |i: usize| open.tree.menus()[i].window().unwrap().origin().1;
    assert!(left(1) < left(0), "{} < {}", left(1), left(0));
    open.hover(1, 0);
    driver.click();
    assert_eq!(open.finish(), Some(11));
}

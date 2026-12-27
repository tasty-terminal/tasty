//! X11 에서 포인터가 창을 떠났다가 다시 들어온 뒤, 떠나기 전 마지막 자리로 돌아가는 motion 이
//! `CursorMoved` 로 보고되는지 고정한다.
//!
//! winit 은 같은 자리로의 motion 을 마지막으로 보고한 좌표와 비교해 버린다. 진입이 그 좌표를
//! 기록하지 않으면 캐시에 떠나기 전 좌표가 남아, 그 자리로 돌아가는 motion 이 사라진다. 그러면
//! egui 는 옛 포인터 위치로 누름을 만들고, 명령 팔레트가 열린 채 웹 화면을 누르면 팔레트 행이 눌린다.
//!
//! 포인터가 멈춘 채 다시 들어오게 하려고, W 위에 덮개 창 C 를 올렸다가 내린다.
//! 시험 프로세스 안에서 winit 이벤트 루프를 만들고 X 포인터를 움직이므로 다른 시험과 묶지 않는다. `gui_tests`에 넣으면
//! `scripts/ci-gui-tests.sh`의 `--ignored` 실행에 딸려 돈다.
//! 실행: `TASTY_E2E_DISPLAY="$DISPLAY" cargo test --locked --test x11_cursor_reentry -- --ignored --exact a_motion_back_to_the_last_spot_before_leaving_is_reported_after_reentry`
//! (xvfb-run 같은 래퍼 안의 셸에서 `$DISPLAY` 를 펼친다. 래퍼가 정한 DISPLAY 를 그대로 쓰려면 `TASTY_E2E_DISPLAY=inherit`).
#![cfg(all(target_os = "linux", feature = "gui"))]

#[path = "../src/x11_test_loop.rs"]
mod x11_test_loop;

use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::{Window, WindowId};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, MapState, StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;

const DISPLAY_ENV: &str = "TASTY_E2E_DISPLAY";
/// 부모 화면을 그대로 쓴다는 값. GUI 시험 하네스와 같은 값이다(`tests/spawn_diag`).
const DISPLAY_INHERIT: &str = "inherit";
const STEP_DEADLINE: Duration = Duration::from_secs(2);

/// W 의 위치·크기(물리 픽셀).
const W_POS: (i32, i32) = (100, 100);
const W_SIZE: (u32, u32) = (400, 300);
/// W 기준 좌표. R 은 첫 진입, P 는 떠나기 전 마지막 자리, Q 는 덮개 C 아래 자리다.
const R: (i16, i16) = (50, 50);
const P: (i16, i16) = (200, 150);
const Q: (i16, i16) = (320, 220);
/// C 의 한 변. Q 를 가운데에 둔다.
const C_SIDE: u16 = 40;

#[derive(Debug, Clone, PartialEq)]
enum Seen {
    Entered,
    Left,
    Moved(f64, f64),
    Other(String),
}

#[derive(Default)]
struct Recorder {
    window: Option<Window>,
    create_error: Option<String>,
    events: Vec<(WindowId, Seen)>,
}

impl ApplicationHandler for Recorder {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() || self.create_error.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("x11-cursor-reentry")
            .with_position(PhysicalPosition::new(W_POS.0, W_POS.1))
            .with_inner_size(PhysicalSize::new(W_SIZE.0, W_SIZE.1));
        match event_loop.create_window(attributes) {
            Ok(window) => self.window = Some(window),
            Err(error) => self.create_error = Some(format!("{error:?}")),
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let seen = match event {
            WindowEvent::CursorEntered { .. } => Seen::Entered,
            WindowEvent::CursorLeft { .. } => Seen::Left,
            WindowEvent::CursorMoved { position, .. } => Seen::Moved(position.x, position.y),
            WindowEvent::RedrawRequested => return,
            other => Seen::Other(format!("{other:?}").chars().take(80).collect()),
        };
        self.events.push((id, seen));
    }
}

/// 포인터 조회 결과. `child` 는 루트 바로 아래에서 포인터가 든 창이다.
#[derive(Debug)]
struct Pointer {
    in_w: (i16, i16),
    child: u32,
}

struct Harness {
    event_loop: EventLoop<()>,
    app: Recorder,
    conn: RustConnection,
    root: u32,
    w: u32,
    w_id: WindowId,
    /// x11rb 연결이 받은 W 의 XI2 Motion 좌표(W 기준). 서버가 motion 을 냈는지 가른다.
    raw_motions: Vec<(i16, i16)>,
}

impl Harness {
    fn pump(&mut self) {
        self.event_loop
            .pump_app_events(Some(Duration::from_millis(10)), &mut self.app);
        while let Some(event) = self.conn.poll_for_event().expect("x11rb event") {
            if let Event::XinputMotion(motion) = event
                && motion.event == self.w
            {
                // Fp1616 의 정수부. 워프 좌표는 정수다.
                let at = (motion.event_x >> 16, motion.event_y >> 16);
                self.raw_motions.push((at.0 as i16, at.1 as i16));
            }
        }
    }

    /// `done` 이 참이 되거나 기한이 지날 때까지 pump 한다. 기한을 넘기면 false.
    fn pump_until(&mut self, deadline: Instant, mut done: impl FnMut(&Self) -> bool) -> bool {
        loop {
            self.pump();
            if done(self) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
    }

    fn pump_to(&mut self, deadline: Instant) {
        while Instant::now() < deadline {
            self.pump();
        }
    }

    fn warp_in_w(&self, (x, y): (i16, i16)) {
        self.conn
            .warp_pointer(x11rb::NONE, self.w, 0, 0, 0, 0, x, y)
            .expect("warp send")
            .check()
            .expect("warp");
    }

    fn pointer(&self) -> Pointer {
        let root = self
            .conn
            .query_pointer(self.root)
            .expect("query root send")
            .reply()
            .expect("query root");
        let in_w = self
            .conn
            .query_pointer(self.w)
            .expect("query W send")
            .reply()
            .expect("query W");
        Pointer {
            in_w: (in_w.win_x, in_w.win_y),
            child: root.child,
        }
    }

    fn viewable(&self, window: u32) -> bool {
        self.conn
            .get_window_attributes(window)
            .expect("attributes send")
            .reply()
            .expect("attributes")
            .map_state
            == MapState::VIEWABLE
    }

    /// `from` 번째부터의 사건 중 W 의 것만. 다른 창의 사건이 있으면 실패한다.
    fn w_events(&self, from: usize) -> Vec<Seen> {
        self.app.events[from..]
            .iter()
            .map(|(id, seen)| {
                assert_eq!(
                    *id,
                    self.w_id,
                    "W 가 아닌 창의 사건이다: {seen:?}\nevents: {:?}",
                    &self.app.events[from..]
                );
                seen.clone()
            })
            .collect()
    }
}

fn moved(at: (i16, i16)) -> Seen {
    Seen::Moved(f64::from(at.0), f64::from(at.1))
}

fn require_display() {
    let pinned = std::env::var(DISPLAY_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty());
    let Some(pinned) = pinned else {
        panic!(
            "{DISPLAY_ENV}가 지정되지 않았다. 이 시험에 쓸 X11 디스플레이를 명시한다.\n\
             예: xvfb-run -a --server-args=\"-screen 0 1920x1080x24 -noreset\" sh -c '{DISPLAY_ENV}=\"$DISPLAY\" cargo test --locked --test x11_cursor_reentry -- --ignored'\n\
             부모 화면(DISPLAY) 사용이 의도라면 {DISPLAY_ENV}={DISPLAY_INHERIT}로 지정한다."
        );
    };
    let display = std::env::var("DISPLAY").ok().filter(|v| !v.is_empty());
    // winit 과 x11rb 는 둘 다 DISPLAY 로 연결한다. 환경은 바꾸지 않고 같은 서버인지만 본다.
    if pinned.trim() == DISPLAY_INHERIT {
        assert!(
            display.is_some(),
            "{DISPLAY_ENV}={DISPLAY_INHERIT}인데 DISPLAY 가 비었다"
        );
    } else {
        assert_eq!(
            display.as_deref(),
            Some(pinned.as_str()),
            "winit 과 x11rb 는 DISPLAY 로 연결한다. DISPLAY 를 {DISPLAY_ENV}와 같게 둔다"
        );
    }
}

#[test]
#[ignore = "Linux X11 디스플레이가 필요하고 포인터를 움직여 기본 실행·CI 에서 돌리지 않는다"]
fn a_motion_back_to_the_last_spot_before_leaving_is_reported_after_reentry() {
    require_display();
    let mut event_loop = x11_test_loop::x11_event_loop::<()>();
    let mut app = Recorder::default();
    let start = Instant::now();
    while app.window.is_none() && app.create_error.is_none() {
        event_loop.pump_app_events(Some(Duration::from_millis(10)), &mut app);
        assert!(start.elapsed() < STEP_DEADLINE, "W 가 만들어지지 않았다");
    }
    if let Some(error) = &app.create_error {
        panic!("W 를 만들지 못했다: {error}");
    }
    let w_id = app.window.as_ref().expect("W").id();
    let w = u32::try_from(u64::from(w_id)).expect("X11 window id");
    let (conn, screen_num) = x11rb::connect(None).expect("x11rb connect");
    let root = conn.setup().roots[screen_num].root;
    let mut h = Harness {
        event_loop,
        app,
        conn,
        root,
        w,
        w_id,
        raw_motions: Vec::new(),
    };

    // 0. 준비: W 의 map 처리를 끝내고, Q 위에 덮개 C 를 올린다. 포인터는 W 밖에 둔다.
    let deadline = Instant::now() + STEP_DEADLINE;
    assert!(
        h.pump_until(deadline, |h| h.viewable(h.w)),
        "W 가 VIEWABLE 이 되지 않았다. events: {:?}",
        h.app.events
    );
    h.pump_to(Instant::now() + Duration::from_millis(200));
    // winit 이 W 에 XI2 를 구독하면 서버는 그 창의 핵심 MotionNotify 를 다른 클라이언트에 주지 않는다.
    // 그래서 원본 motion 도 XI2 로 따로 구독한다(XI2 구독은 클라이언트마다 따로 둔다).
    h.conn
        .xinput_xi_query_version(2, 0)
        .expect("XI2 version send")
        .reply()
        .expect("XI2 version");
    h.conn
        .xinput_xi_select_events(
            w,
            &[xinput::EventMask {
                deviceid: xinput::Device::ALL_MASTER.into(),
                mask: vec![xinput::XIEventMask::MOTION],
            }],
        )
        .expect("select motion send")
        .check()
        .expect("select motion");
    let q_root = h
        .conn
        .translate_coordinates(w, root, Q.0, Q.1)
        .expect("translate send")
        .reply()
        .expect("translate");
    let half = (C_SIDE / 2) as i16;
    let c = h.conn.generate_id().expect("C id");
    h.conn
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            c,
            root,
            q_root.dst_x - half,
            q_root.dst_y - half,
            C_SIDE,
            C_SIDE,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1),
        )
        .expect("create C send")
        .check()
        .expect("create C");
    h.conn
        .map_window(c)
        .expect("map C send")
        .check()
        .expect("map C");
    h.conn
        .configure_window(c, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))
        .expect("raise C send")
        .check()
        .expect("raise C");
    h.conn
        .warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, 5, 5)
        .expect("warp out send")
        .check()
        .expect("warp out");
    h.pump_to(Instant::now() + Duration::from_millis(300));
    assert!(
        h.viewable(w) && h.viewable(c),
        "W·C 가 모두 VIEWABLE 이어야 한다"
    );
    let pointer = h.pointer();
    assert!(
        pointer.child != w && pointer.child != c,
        "포인터가 W·C 밖에 있어야 한다: {pointer:?}"
    );
    h.app.events.clear();
    h.raw_motions.clear();

    // 1. 진입: R 로 워프하면 CursorEntered 와 CursorMoved(R) 가 온다.
    let from = h.app.events.len();
    h.warp_in_w(R);
    let deadline = Instant::now() + STEP_DEADLINE;
    let ok = h.pump_until(deadline, |h| {
        let seen = h.w_events(from);
        seen.contains(&Seen::Entered) && seen.contains(&moved(R))
    });
    assert!(
        ok,
        "1단계(R 진입): CursorEntered·CursorMoved(R) 가 오지 않았다. events: {:?}, pointer: {:?}",
        h.w_events(from),
        h.pointer()
    );

    // 2. 심기: 같은 창 안 P 로 워프하면 진입 없이 CursorMoved(P) 가 온다. 캐시에 P 가 남는다.
    let from = h.app.events.len();
    h.warp_in_w(P);
    let deadline = Instant::now() + STEP_DEADLINE;
    let ok = h.pump_until(deadline, |h| h.w_events(from).contains(&moved(P)));
    let seen = h.w_events(from);
    assert!(
        ok && !seen.contains(&Seen::Entered),
        "2단계(P 심기): 진입 없는 CursorMoved(P) 가 와야 한다. events: {seen:?}, pointer: {:?}",
        h.pointer()
    );
    let after_p = from
        + 1
        + seen
            .iter()
            .position(|s| *s == moved(P))
            .expect("2단계에서 CursorMoved(P) 를 확인했다");

    // 3. 떠나기: Q 로 워프하면 포인터는 C 위에 있고 W 는 CursorLeft 를 받는다.
    //    5단계는 winit 이 기억한 마지막 커서 위치가 P 일 때만 고치기 전 동작(같은 좌표 motion 버림)을 드러낸다.
    //    그래서 2단계에서 P 를 받은 뒤 이 단계가 끝날 때까지 W 에 P 가 아닌 CursorMoved 가 오면 안 된다.
    //    오면 고치기 전 winit 도 기억한 위치가 바뀌어 5단계를 거짓으로 통과한다.
    let from = h.app.events.len();
    h.warp_in_w(Q);
    let pointer = h.pointer();
    assert!(
        pointer.child == c && pointer.in_w == Q,
        "3단계(Q 떠나기): 포인터가 C 위 Q 에 있어야 한다: {pointer:?}"
    );
    let deadline = Instant::now() + STEP_DEADLINE;
    let ok = h.pump_until(deadline, |h| h.w_events(from).contains(&Seen::Left));
    h.pump_to(deadline);
    let seen = h.w_events(from);
    let stray: Vec<Seen> = h
        .w_events(after_p)
        .into_iter()
        .filter(|s| matches!(s, Seen::Moved(..)) && *s != moved(P))
        .collect();
    assert!(
        ok && stray.is_empty(),
        "3단계(Q 떠나기): P 를 받은 뒤 P 가 아닌 CursorMoved 없이 CursorLeft 가 와야 한다. \
         stray: {stray:?}, events: {seen:?}, pointer: {pointer:?}"
    );

    // 4. 재진입: 포인터를 멈춘 채 C 를 내리면 W 가 CursorEntered 와 CursorMoved(Q) 를 받는다.
    let from = h.app.events.len();
    h.conn
        .unmap_window(c)
        .expect("unmap C send")
        .check()
        .expect("unmap C");
    let pointer = h.pointer();
    assert!(
        pointer.child == w && pointer.in_w == Q,
        "4단계(재진입): 포인터가 W 위 Q 에 있어야 한다: {pointer:?}"
    );
    let deadline = Instant::now() + STEP_DEADLINE;
    let ok = h.pump_until(deadline, |h| {
        let seen = h.w_events(from);
        seen.contains(&Seen::Entered) && seen.contains(&moved(Q))
    });
    h.pump_to(deadline);
    let seen = h.w_events(from);
    let moves = seen.iter().filter(|s| matches!(s, Seen::Moved(..))).count();
    assert!(
        ok && moves == 1,
        "4단계(재진입): CursorEntered 와 CursorMoved(Q) 하나만 와야 한다. events: {seen:?}, pointer: {pointer:?}"
    );

    // 5. 돌아가기: 떠나기 전 마지막 자리 P 로 워프하면 CursorMoved(P) 가 와야 한다.
    let from = h.app.events.len();
    let raw_from = h.raw_motions.len();
    h.warp_in_w(P);
    let pointer = h.pointer();
    assert!(
        pointer.child == w && pointer.in_w == P,
        "5단계(P 돌아가기): 포인터가 W 위 P 에 있어야 한다: {pointer:?}"
    );
    let deadline = Instant::now() + STEP_DEADLINE;
    let raw_ok = h.pump_until(deadline, |h| h.raw_motions[raw_from..].contains(&P));
    assert!(
        raw_ok,
        "5단계(P 돌아가기): 서버가 W 에 P 로의 XI2 Motion 을 내지 않았다. raw: {:?}, pointer: {pointer:?}",
        &h.raw_motions[raw_from..]
    );
    let ok = h.pump_until(deadline, |h| h.w_events(from).contains(&moved(P)));
    assert!(
        ok,
        "5단계(P 돌아가기): 재진입 뒤 P 로 돌아간 motion 이 CursorMoved(P) 로 오지 않았다. \
         events: {:?}, raw: {:?}, pointer: {pointer:?}",
        h.w_events(from),
        &h.raw_motions[raw_from..]
    );
}

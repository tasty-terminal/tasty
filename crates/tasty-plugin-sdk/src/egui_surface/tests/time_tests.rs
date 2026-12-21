//! 호스트가 프레임 시각을 보내지 않을 때(`RawInputWire::time = None`) 코어가 채우는 egui 시각 시험.
//!
//! 모의 실행: 코어의 플러그인 시계를 모의 시각에 맞춘다. 외부 입력 프레임은 직전 프레임 + δ에
//! 오고, 그 밖의 프레임은 `pending_self_repaint`가 건 기한에만 온다(기한 타이머는 하나이며
//! 걸린 동안 새 요청을 버린다 — `SelfRepaintTimer::arm`). 같은 사례를 `time: Some(모의 시각)`으로
//! 돌린 대조 실행과 비교하므로 egui 툴팁 지연 값에 기대지 않는다.

use std::cell::RefCell;
use std::time::Duration;

use egui::epaint::Shape;
use egui::{Context, LayerId, Order, Pos2, Rect, pos2};
use tasty_plugin_protocol::{
    EditRequestWire, ModifiersWire, RawInputEventWire as Ev, RawInputWire,
};

use super::EguiMeshCore;

/// 프레임 사이 최소 간격(초).
const DELTA: f64 = 1.0 / 60.0;
const EPS: f64 = 1e-9;
const W: u32 = 600;
const H: u32 = 300;
const TIP: &str = "tooltip-a-text";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Clock {
    /// 호스트가 시각을 보내지 않는다(`time: None`).
    Absent,
    /// 대조: 호스트가 모의 시각을 보낸다.
    Present,
}

#[derive(Default)]
struct UiState {
    widget: Option<Rect>,
    /// 이번 프레임 패스마다의 (egui 시각, 포인터 정지).
    passes: Vec<(f64, bool)>,
    /// 마지막 패스에서 툴팁 층에 툴팁 글자가 있었는가.
    visible: bool,
}

fn collect_text(shape: &Shape, out: &mut Vec<String>) {
    match shape {
        Shape::Text(t) => out.push(t.galley.text().to_owned()),
        Shape::Vec(v) => v.iter().for_each(|s| collect_text(s, out)),
        _ => {}
    }
}

/// 버튼 하나에 hover 툴팁을 단다. 툴팁이 실제로 그려졌는지는 툴팁 층의 글자로 본다.
fn draw(ctx: &Context, st: &RefCell<UiState>) {
    let pass = ctx.input(|i| (i.time, i.pointer.is_still()));
    let mut widget = Rect::NOTHING;
    ctx.root_ui(|root_ui| {
        egui::CentralPanel::default().show(root_ui, |ui| {
            let a = ui.add_sized([200.0, 40.0], egui::Button::new("A"));
            widget = a.rect;
            a.on_hover_ui(|ui| {
                ui.label(TIP);
            });
        })
    });
    let layers: Vec<LayerId> = ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order == Order::Tooltip)
            .collect()
    });
    let mut texts = Vec::new();
    ctx.graphics(|g| {
        for l in &layers {
            if let Some(list) = g.get(*l) {
                for c in list.all_entries() {
                    collect_text(&c.shape, &mut texts);
                }
            }
        }
    });
    let mut s = st.borrow_mut();
    s.widget = Some(widget);
    s.passes.push(pass);
    s.visible = texts.iter().any(|t| t.contains(TIP));
}

struct Frame {
    t: f64,
    still: bool,
    visible: bool,
    delay: Option<Duration>,
    timer: bool,
}

struct Sim {
    core: EguiMeshCore,
    clock: Clock,
    t: f64,
    last_frame_t: Option<f64>,
    /// 걸린 self-repaint 기한(모의 시각).
    deadline: Option<f64>,
    st: RefCell<UiState>,
    frames: Vec<Frame>,
}

impl Sim {
    fn new(clock: Clock) -> Self {
        Self {
            core: EguiMeshCore::new(),
            clock,
            t: 0.0,
            last_frame_t: None,
            deadline: None,
            st: RefCell::new(UiState::default()),
            frames: Vec::new(),
        }
    }

    fn render(&mut self, events: Vec<Ev>, timer: bool) {
        if self.deadline.is_some_and(|d| d <= self.t + EPS) {
            self.deadline = None;
        }
        self.core.clock.set_plugin_now(self.t);
        let wire = RawInputWire {
            time: (self.clock == Clock::Present).then_some(self.t),
            focused: true,
            events,
            ..Default::default()
        };
        self.st.borrow_mut().passes.clear();
        let st = &self.st;
        // 송신 여부는 이 시험과 무관하다. 다음 렌더 요청만 본다.
        let _frame = self
            .core
            .run_frame(W, H, 1.0, None, &wire, false, |ctx| draw(ctx, st));
        let delay = self.core.pending_self_repaint();
        if self.deadline.is_none() {
            self.deadline = delay.map(|d| self.t + d.as_secs_f64());
        }
        self.last_frame_t = Some(self.t);
        let s = self.st.borrow();
        let still = s.passes.last().is_some_and(|p| p.1);
        self.frames.push(Frame {
            t: self.t,
            still,
            visible: s.visible,
            delay,
            timer,
        });
    }

    /// 걸린 기한에만 오는 다음 프레임. 기한이 없으면 프레임이 오지 않는다.
    fn timer_frame(&mut self) -> bool {
        let Some(d) = self.deadline else {
            return false;
        };
        self.t = d.max(self.last_frame_t.map_or(0.0, |l| l + DELTA));
        self.render(Vec::new(), true);
        true
    }

    /// 외부 입력 프레임. 직전 프레임 + δ에 온다.
    fn external(&mut self, events: Vec<Ev>) {
        self.t = self.last_frame_t.map_or(0.0, |l| l + DELTA);
        self.render(events, false);
    }

    fn moves(&mut self, pts: &[Pos2]) {
        for p in pts {
            self.external(vec![Ev::PointerMoved { x: p.x, y: p.y }]);
        }
    }

    fn widget(&self) -> Rect {
        self.st.borrow().widget.expect("drawn at least once")
    }

    /// 첫 프레임과 egui 자체 요청을 소진하고, 포인터가 빈 곳에 들어와 머문다(이동 이력이 있는 상태).
    fn enter_popup(&mut self) {
        self.external(Vec::new());
        for _ in 0..30 {
            if !self.timer_frame() {
                break;
            }
        }
        for _ in 0..40 {
            self.external(Vec::new());
        }
        let y = H as f32 - 40.0;
        self.moves(&[pos2(100.0, y), pos2(104.0, y)]);
        for _ in 0..40 {
            self.external(Vec::new());
        }
    }

    /// 위젯 위에서 한 방향으로 2px씩 `n`프레임 움직인 뒤 멈춘다.
    fn move_onto_widget(&mut self, n: usize) {
        let r = self.widget();
        let x0 = r.left() + 20.0;
        let pts: Vec<Pos2> = (0..n)
            .map(|i| pos2(x0 + 2.0 * i as f32, r.center().y))
            .collect();
        self.moves(&pts);
    }
}

/// 정지 뒤의 결과: 툴팁이 처음 보인 모의 경과와, 정지 확인 뒤 기한 타이머가 건 양수 지연 수.
#[derive(Debug, PartialEq)]
struct Hover {
    visible_after: f64,
    positive_waits: usize,
}

/// 정지 뒤 기한 프레임만으로 진행하며 툴팁이 보일 때까지 기다린다.
/// `inject`: 포인터 정지가 확인된 첫 프레임 뒤에 끼울 빈 입력 프레임 수.
fn wait_visible(sim: &mut Sim, inject: usize) -> Hover {
    let stop = sim.frames.len() - 1;
    let t_stop = sim.t;
    let mut injected = inject == 0;
    let mut shown = None;
    for _ in 0..1000 {
        let still_seen = sim.frames[stop + 1..].iter().any(|f| f.still);
        if still_seen && !injected {
            injected = true;
            for _ in 0..inject {
                sim.external(Vec::new());
            }
        } else if !sim.timer_frame() {
            break;
        }
        let f = sim.frames.last().expect("rendered");
        if f.visible {
            shown = Some(f.t - t_stop);
            break;
        }
    }
    let visible_after = shown.expect("tooltip never became visible");
    let positive_waits = sim.frames[stop + 1..]
        .iter()
        .filter(|f| f.timer && f.still && f.delay.is_some_and(|d| d > Duration::ZERO))
        .count();
    Hover {
        visible_after,
        positive_waits,
    }
}

fn hover_case(clock: Clock, moves: usize, inject: usize) -> Hover {
    let mut sim = Sim::new(clock);
    sim.enter_popup();
    sim.move_onto_widget(moves);
    wait_visible(&mut sim, inject)
}

#[test]
fn absent_time_shows_tooltip_after_egui_delay_like_real_time() {
    for moves in [3, 10, 30] {
        let absent = hover_case(Clock::Absent, moves, 0);
        let present = hover_case(Clock::Present, moves, 0);
        assert!(
            (absent.visible_after - present.visible_after).abs() <= DELTA + EPS,
            "moves={moves}: absent {absent:?} vs present {present:?}"
        );
    }
}

#[test]
fn absent_time_delay_does_not_depend_on_interleaved_frames() {
    for inject in [0, 10, 25] {
        let absent = hover_case(Clock::Absent, 3, inject);
        let present = hover_case(Clock::Present, 3, inject);
        assert!(
            (absent.visible_after - present.visible_after).abs() <= DELTA + EPS,
            "inject={inject}: absent {absent:?} vs present {present:?}"
        );
        assert_eq!(
            absent.positive_waits, present.positive_waits,
            "inject={inject}: positive waits"
        );
    }
}

/// 코어에 한 프레임씩 넣고 각 패스의 egui 시각을 모은다.
struct Mixed {
    core: EguiMeshCore,
    times: Vec<f64>,
}

impl Mixed {
    fn new(plugin_now: f64) -> Self {
        let mut core = EguiMeshCore::new();
        core.clock.set_plugin_now(plugin_now);
        Self {
            core,
            times: Vec::new(),
        }
    }

    fn set_plugin_now(&mut self, now: f64) {
        self.core.clock.set_plugin_now(now);
    }

    /// 호스트 입력 프레임. 이 프레임 마지막 패스의 egui 시각을 돌려준다.
    fn host(&mut self, time: Option<f64>) -> f64 {
        let wire = RawInputWire {
            time,
            ..Default::default()
        };
        let times = &mut self.times;
        let _frame = self
            .core
            .run_frame(320, 200, 1.0, None, &wire, false, |ctx| {
                times.push(ctx.input(|i| i.time));
            });
        *self.times.last().expect("one pass")
    }

    /// 입력 없는 다시 그리기(`repaint_last`, 시각 없음).
    fn repaint(&mut self) -> f64 {
        let times = &mut self.times;
        let _frame = self.core.repaint_last(|ctx| {
            times.push(ctx.input(|i| i.time));
        });
        *self.times.last().expect("one pass")
    }

    fn assert_monotonic(&self, case: &str) {
        for w in self.times.windows(2) {
            assert!(w[1] >= w[0], "{case}: egui time went back {:?}", self.times);
        }
    }
}

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= EPS,
        "{what}: {actual} != {expected}"
    );
}

#[test]
fn mixed_present_and_absent_time_stays_monotonic() {
    // (a) 정상 혼합: 호스트 원점이 플러그인보다 크거나 작아도 두 Some 사이 간격이 보존된다.
    for (case, plugin0, host0) in [("a-host-ahead", 0.0, 1000.0), ("a-host-behind", 50.0, 3.0)] {
        let mut m = Mixed::new(plugin0);
        let first = m.host(Some(host0));
        assert_close(first, host0, case);
        m.set_plugin_now(plugin0 + 0.1);
        assert_close(m.repaint(), host0 + 0.1, case);
        m.set_plugin_now(plugin0 + 0.2);
        let second = m.host(Some(host0 + 0.2));
        assert_close(second - first, 0.2, case);
        m.assert_monotonic(case);
    }

    // (b) 호스트 값이 채운 값을 따라잡지 못함: 출력은 줄지 않고, 그 뒤 Some 간격은 보존된다.
    let mut m = Mixed::new(0.0);
    m.host(Some(100.0));
    m.set_plugin_now(0.3);
    let filled = m.repaint();
    assert_close(filled, 100.3, "b-filled");
    m.set_plugin_now(0.31);
    let rebased = m.host(Some(100.2));
    assert!(rebased >= filled, "b: {rebased} < {filled}");
    m.set_plugin_now(0.5);
    let next = m.host(Some(100.4));
    assert_close(next - rebased, 0.2, "b-gap-after-rebase");
    m.assert_monotonic("b");

    // (c) None으로 시작한 뒤 첫 Some: 호스트 값이 더 작아도 크더라도 줄지 않는다.
    for (case, host) in [("c-host-behind", 1.0), ("c-host-ahead", 100.0)] {
        let mut m = Mixed::new(5.0);
        let start = m.host(None);
        m.set_plugin_now(5.1);
        let first = m.host(Some(host));
        assert!(first >= start, "{case}: {first} < {start}");
        let second = m.host(Some(host + 0.2));
        assert_close(second - first, 0.2, case);
        m.assert_monotonic(case);
    }

    // (d) 연속 None은 플러그인 시계대로 나아간다.
    let mut m = Mixed::new(2.0);
    let t0 = m.host(None);
    m.set_plugin_now(2.25);
    let t1 = m.host(None);
    m.set_plugin_now(2.75);
    let t2 = m.repaint();
    assert_close(t1 - t0, 0.25, "d-1");
    assert_close(t2 - t1, 0.5, "d-2");
    m.assert_monotonic("d");
}

#[test]
fn absent_time_is_shared_by_edit_request_passes() {
    let mut m = Mixed::new(1.0);
    m.host(None);
    m.set_plugin_now(1.5);
    let key = |pressed| Ev::Key {
        key: "NotAKey".into(),
        pressed,
        repeat: false,
        modifiers: ModifiersWire::default(),
    };
    let wire = RawInputWire {
        time: None,
        events: vec![
            key(true),
            Ev::EditRequest {
                edit_id: 1,
                edit: EditRequestWire::Copy,
            },
            key(false),
        ],
        ..Default::default()
    };
    m.times.clear();
    let times = &mut m.times;
    let _frame = m.core.run_frame(320, 200, 1.0, None, &wire, false, |ctx| {
        times.push(ctx.input(|i| i.time));
    });
    let passes = m.times.clone();
    assert_eq!(passes.len(), 3, "edit request splits into 3 passes");
    assert!(
        passes.iter().all(|t| *t == passes[0]),
        "passes share one time: {passes:?}"
    );
    m.set_plugin_now(1.6);
    let next = m.host(None);
    assert_close(
        next - passes[0],
        0.1,
        "next frame advances by the plugin clock",
    );
}

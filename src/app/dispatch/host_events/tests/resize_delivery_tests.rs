//! `surface.resized`의 발행 끝단. 레이아웃 스윕이 낸 효과를 적용한 뒤 `surface.*`를 구독한 플러그인이 받는 값을 본다.

use std::time::{Duration, Instant};

use crate::app::frame::frame_effect::GeometryEffect;
use crate::core::origin::IntentOrigin;
use crate::intent::Intent;
use crate::model::{PhysicalPx, PhysicalRect};
use crate::runtime::engine::engine_session::EngineSession;
use crate::runtime::surfaces::surface_sizes::RESIZE_EVENT_INTERVAL;
use crate::state::{PendingHostEvent, RequestContext};

const PLUGIN: &str = "com.example.resize";

struct Bench {
    state: RequestContext,
    session: EngineSession,
    mgr: crate::plugin::PluginManager,
    stub: tasty_host_plugin::manager::CallerStub,
    surface: u32,
}

impl Bench {
    fn new() -> Self {
        crate::i18n::init("en");
        let (state, session) = crate::state::tests::test_state();
        let workspaces = session.core_state.workspaces();
        let surface = workspaces
            .iter()
            .next()
            .expect("workspace")
            .all_surface_ids()[0];
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let stub = mgr.attach_caller_stub_for_test(PLUGIN);
        mgr.event_bus
            .set_plugin_declarations(PLUGIN, vec!["surface.*".into()], vec![]);
        mgr.event_bus
            .subscribe_plugin(PLUGIN, 1, "surface.*".into())
            .expect("subscribes");
        Self {
            state,
            session,
            mgr,
            stub,
            surface,
        }
    }

    /// 창 너비 `width`로 한 프레임을 스윕하고 효과를 적용한다.
    fn frame(&mut self, width: f32) {
        let mut engine = self.session.borrow_mut();
        let rect = PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(width),
            height: PhysicalPx(600.0),
        };
        self.state.take_pending_intents();
        self.state.resize_all(&engine.read(), rect, 8.0, 16.0, 1.0);
        for intent in self.state.take_pending_intents() {
            if let Intent::Frame(effect) = intent.body {
                effect.apply(&mut engine, None, &intent.origin);
            }
        }
    }

    fn drag_boundary(&mut self) {
        let effect: crate::app::frame::frame_effect::FrameEffect =
            GeometryEffect::DragBoundary.into();
        effect.apply(&mut self.session.borrow_mut(), None, &IntentOrigin::System);
    }

    /// 메인 루프가 `now`에 한 번 돈 것처럼 이벤트를 내고 받은 너비를 꺼낸다.
    fn widths_at(&mut self, now: Instant) -> Vec<u64> {
        let mut engine = self.session.borrow_mut();
        engine.enqueue_due_surface_sizes(now);
        for event in super::take_current_host_events(&mut engine) {
            if let PendingHostEvent::SurfaceResized {
                surface_id,
                width_px,
                height_px,
            } = event
            {
                super::surface::emit_resized(&mut self.mgr, surface_id, width_px, height_px);
            }
        }
        self.stub
            .drain_requests()
            .into_iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_EVENT_DISPATCH)
            .map(|(_, params)| {
                assert_eq!(params["envelope"]["key"], "surface.resized");
                let payload = &params["envelope"]["payload"];
                assert_eq!(payload["surface_id"], self.surface);
                assert!(payload["height_px"].as_u64().is_some_and(|h| h > 0));
                payload["width_px"].as_u64().expect("width")
            })
            .collect()
    }
}

/// 같은 크기로 다시 그린 프레임은 알리지 않고, 바뀐 첫 크기는 바로, 그 뒤 마지막 크기는 더 그리지 않아도 간격 뒤에 온다.
#[test]
fn subscribers_receive_the_first_and_the_last_size() {
    let mut bench = Bench::new();
    bench.frame(800.0);
    bench.frame(800.0);
    assert!(bench.widths_at(Instant::now()).is_empty());

    bench.frame(790.0);
    let start = Instant::now();
    bench.frame(780.0);
    bench.frame(770.0);
    assert_eq!(bench.widths_at(start), [790]);
    assert_eq!(bench.widths_at(start + RESIZE_EVENT_INTERVAL), [770]);
    assert!(bench.widths_at(start + Duration::from_secs(5)).is_empty());
}

/// 끌기를 끝내면 간격을 기다리지 않고 마지막 크기가 온다.
#[test]
fn ending_a_drag_delivers_the_last_size_at_once() {
    let mut bench = Bench::new();
    bench.frame(800.0);
    bench.drag_boundary();
    bench.frame(790.0);
    let start = Instant::now();
    bench.frame(780.0);
    assert_eq!(bench.widths_at(start), [790]);
    bench.drag_boundary();
    assert_eq!(bench.widths_at(start), [780]);
    bench.drag_boundary();
    assert!(bench.widths_at(start).is_empty());
}

/// 창이 그리지 않는 동안의 스윕은 알리지 않고, 다시 그린 첫 프레임이 달라진 크기를 알린다.
#[test]
fn a_hidden_surface_is_told_when_it_is_drawn_again() {
    let mut bench = Bench::new();
    bench.frame(800.0);
    bench.state.window_drawn = false;
    bench.frame(700.0);
    assert!(bench.widths_at(Instant::now()).is_empty());
    bench.state.window_drawn = true;
    bench.frame(700.0);
    assert_eq!(bench.widths_at(Instant::now()), [700]);
}

/// 닫기 이벤트가 먼저 나간 surface의 남은 크기는 보내지 않는다.
#[test]
fn a_closed_surface_sends_no_size() {
    let mut bench = Bench::new();
    let mut engine = bench.session.borrow_mut();
    let live = engine.workspace_at(0).expect("workspace").all_surface_ids()[0];
    drop(engine.take_pending_host_events());
    for surface_id in [live, 9_999] {
        engine.enqueue_host_event(PendingHostEvent::SurfaceResized {
            surface_id,
            width_px: 10,
            height_px: 10,
        });
    }
    let left: Vec<_> = super::take_current_host_events(&mut engine)
        .into_iter()
        .filter_map(|event| match event {
            PendingHostEvent::SurfaceResized { surface_id, .. } => Some(surface_id),
            _ => None,
        })
        .collect();
    assert_eq!(left, [live]);
}

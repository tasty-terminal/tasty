//! `process.started`의 발행 끝단. 큐에 먼저 쌓여도 같은 surface의 생성 뒤에 나가고, 구독자가 실행한 명령을 받는다.

use crate::core::host_event::Unlogged;
use crate::state::PendingHostEvent;

const PLUGIN: &str = "com.example.process";

fn created(surface_id: u32) -> PendingHostEvent {
    PendingHostEvent::SurfaceCreated {
        surface_id,
        kind: "terminal",
        tab_id: 1,
        pane_id: 1,
        workspace_id: 1,
        created_by_plugin: None,
    }
}

#[test]
fn a_start_follows_the_creation_of_its_surface_and_reaches_subscribers() {
    let (_state, mut session) = crate::state::tests::two_pane_fixture();
    let mut engine = session.borrow_mut();
    let (surface, other) = (101, 201);
    let generation = engine.runtime.terminals.generation(surface).expect("live");
    drop(engine.take_pending_host_events());
    let start = |surface_id, pid| PendingHostEvent::ProcessStarted {
        surface_id,
        generation,
        pid,
        command: Unlogged("/bin/sh -li".into()),
    };
    for event in [
        start(surface, 10),
        start(other, 11),
        created(5),
        created(surface),
    ] {
        engine.enqueue_host_event(event);
    }

    let mut mgr = crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    mgr.event_bus
        .set_plugin_declarations(PLUGIN, vec!["process.*".into()], vec![]);
    mgr.event_bus
        .subscribe_plugin(PLUGIN, 1, "process.*".into())
        .expect("subscribes");

    let mut order = Vec::new();
    let services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    for event in deliver(&services, &mut session, false) {
        let shown = format!("{event:?}");
        assert!(!shown.contains("/bin/sh"), "{shown}");
        match event {
            PendingHostEvent::SurfaceCreated { surface_id, .. } => {
                order.push(("created", surface_id));
            }
            PendingHostEvent::ProcessStarted {
                surface_id,
                pid,
                command,
                ..
            } => {
                order.push(("started", surface_id));
                super::misc::emit_process_started(&mut mgr, surface_id, pid, command);
            }
            _ => {}
        }
    }
    assert_eq!(
        order,
        [
            ("started", other),
            ("created", 5),
            ("created", surface),
            ("started", surface)
        ]
    );
    let received: Vec<_> = stub
        .drain_requests()
        .into_iter()
        .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_EVENT_DISPATCH)
        .map(|(_, params)| {
            assert_eq!(params["envelope"]["key"], "process.started");
            params["envelope"]["payload"].clone()
        })
        .collect();
    assert_eq!(
        received,
        [
            serde_json::json!({"surface_id": other, "pid": 11, "command": "/bin/sh -li"}),
            serde_json::json!({"surface_id": surface, "pid": 10, "command": "/bin/sh -li"}),
        ]
    );
}

/// 이 파일의 시험은 세대를 보지 않으므로 살아 있는 터미널의 것을 쓴다.
fn start(
    engine: &crate::runtime::engine::engine_access::EngineMut<'_>,
    surface_id: u32,
) -> PendingHostEvent {
    let live = engine.workspace_at(0).expect("workspace").all_surface_ids()[0];
    PendingHostEvent::ProcessStarted {
        surface_id,
        generation: engine.runtime.terminals.generation(live).expect("live"),
        pid: 1,
        command: Unlogged("/bin/sh".into()),
    }
}

fn exit(surface_id: u32) -> PendingHostEvent {
    PendingHostEvent::ProcessExited {
        surface_id,
        exit_code: Some(1),
    }
}

/// App과 같이 세션 하나를 발행한다. `waiting`이면 생성 알림을 아직 기다린다.
fn deliver(
    services: &crate::app::services::AppServices,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    waiting: bool,
) -> Vec<PendingHostEvent> {
    super::drain_host_events(
        services,
        std::iter::once(session),
        std::time::Instant::now(),
        |_| waiting,
    )
}

/// 나간 프로세스·생성 이벤트를 짧은 이름으로 바꾼다.
fn names(events: Vec<PendingHostEvent>) -> Vec<(&'static str, u32)> {
    events
        .into_iter()
        .filter_map(|event| match event {
            PendingHostEvent::SurfaceCreated { surface_id, .. } => Some(("created", surface_id)),
            PendingHostEvent::ProcessStarted { surface_id, .. } => Some(("started", surface_id)),
            PendingHostEvent::ProcessExited { surface_id, .. } => Some(("exited", surface_id)),
            _ => None,
        })
        .collect()
}

/// 같은 큐에 생성이 마지막으로 들어와도 생성, 시작, 종료 순서다. 다른 surface의 순서와, 생성 알림이 없는
/// respawn에서 옛 프로세스의 종료가 새 시작보다 앞서는 순서는 그대로다.
#[test]
fn an_exit_stays_behind_its_start_when_the_creation_comes_last() {
    let services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    let (_state, mut session) = crate::state::tests::two_pane_fixture();
    let mut engine = session.borrow_mut();
    drop(engine.take_pending_host_events());
    for event in [
        start(&engine, 101),
        exit(201),
        start(&engine, 201),
        exit(101),
        created(101),
    ] {
        engine.enqueue_host_event(event);
    }
    assert_eq!(
        names(deliver(&services, &mut session, false)),
        [
            ("exited", 201),
            ("started", 201),
            ("created", 101),
            ("started", 101),
            ("exited", 101)
        ]
    );
}

/// 생성 알림을 기다리는 동안 시작과 종료를 함께 붙잡고, 생성이 온 회차에 차례대로 낸다.
#[test]
fn an_exit_waits_with_its_start_for_the_creation() {
    let services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    let (_state, mut session) = crate::state::tests::two_pane_fixture();
    let surface = 101;
    let mut engine = session.borrow_mut();
    drop(engine.take_pending_host_events());
    for event in [start(&engine, surface), exit(surface)] {
        engine.enqueue_host_event(event);
    }
    for _ in 0..2 {
        assert_eq!(names(deliver(&services, &mut session, true)), []);
    }
    session.borrow_mut().enqueue_host_event(created(surface));
    assert_eq!(
        names(deliver(&services, &mut session, false)),
        [
            ("created", surface),
            ("started", surface),
            ("exited", surface)
        ]
    );
    // 기다릴 생성이 없으면 종료를 바로 낸다.
    session.borrow_mut().enqueue_host_event(exit(surface));
    assert_eq!(
        names(deliver(&services, &mut session, false)),
        [("exited", surface)]
    );
}

/// 기다리는 사이 surface가 닫히면 시작과 종료를 닫기 뒤에 내지 않는다. 시작을 이미 알린 프로세스의 종료는 낸다.
#[test]
fn a_process_whose_surface_closed_while_waiting_is_not_told() {
    let services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    let (_state, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    drop(engine.take_pending_host_events());
    let gone = 9_999;
    assert!(!engine.has_surface(gone));
    for event in [start(&engine, gone), exit(gone)] {
        engine.enqueue_host_event(event);
    }
    assert_eq!(names(deliver(&services, &mut session, true)), []);
    assert_eq!(names(deliver(&services, &mut session, false)), []);
    assert!(session.runtime.pending_host_events.is_empty());

    session.borrow_mut().enqueue_host_event(exit(gone));
    assert_eq!(
        names(deliver(&services, &mut session, false)),
        [("exited", gone)]
    );
}

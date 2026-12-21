//! 조합 중인 surface를 실제로 닫거나 다른 종류로 바꾸고 구독자가 받는 순서를 잰다. 닫힌 뒤에는 조합의 끝이 오지
//! 않고, 종류가 바뀌면 앞 조합의 끝과 새 조합의 시작이 나뉜다.

use super::process_start::round;
use super::*;
use crate::app::dispatch::host_events::{observe_window_focus, surface};
use crate::core::host_event::PendingHostEvent;
use crate::state::focusing::input_destination::InputDestination;
use crate::view::main::keys::ime::ImeRoute;
use winit::event::Ime;

const PLUGIN: &str = "com.example.composition";

#[test]
fn closing_a_composing_surface_is_the_end_its_subscribers_see() {
    let (mut session, mut journal) = boot();
    let mut state = crate::state::tests::test_state().0;
    let services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    let created = send(
        &mut journal,
        request("workspace.create", serde_json::json!({}), None, 701),
    );
    let created = finish(&mut journal, &mut session, &created).result.unwrap();
    let composing = created["surface_id"].as_u64().unwrap() as u32;
    drop(session.borrow_mut().take_pending_host_events());
    journal.commands.completed_host_events.clear();

    let mut mgr = crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    let keys = ["ime.*", "surface.closed"];
    mgr.event_bus
        .set_plugin_declarations(PLUGIN, keys.map(String::from).to_vec(), vec![]);
    for (id, key) in (1..).zip(keys) {
        mgr.event_bus
            .subscribe_plugin(PLUGIN, id, key.into())
            .expect("subscribes");
    }

    let to = ImeRoute::To(InputDestination::Terminal(composing));
    let preedit = Ime::Preedit("ㅎ".into(), Some((3, 3)));
    state.ime_composition.observe(
        &session.read(),
        to,
        &preedit,
        false,
        &mut state.pending_host_events,
    );
    let _reply = send(
        &mut journal,
        request(
            "workspace.close",
            serde_json::json!({"id": created["id"]}),
            None,
            702,
        ),
    );
    let mut stall = StallBudget::new(&journal);
    let mut closed = false;
    let mut later = 0;
    // 닫힌 뒤에도 두 회차를 더 돌려 늦게 오는 끝이 없는지 본다.
    while later < 2 {
        later += usize::from(closed);
        // App과 같이 닫기 큐를 호스트 이벤트 큐보다 먼저 낸다.
        for event in std::mem::take(&mut session.runtime.pending_lifecycle_events) {
            closed |= event.surface_id == composing;
            surface::emit_closed(&mut mgr, event);
        }
        observe_window_focus(&mut state, &mut session.borrow_mut());
        for event in round(&mut journal, &mut session, &services) {
            match event {
                PendingHostEvent::ImeCompositionStart { surface_id } => {
                    surface::emit_ime_start(&mut mgr, surface_id)
                }
                PendingHostEvent::ImeCompositionEnd { surface_id } => {
                    surface::emit_ime_end(&mut mgr, surface_id)
                }
                _ => {}
            }
        }
        if !closed {
            stall.nap("close notice");
        }
    }
    assert!(!session.core_state.has_surface(composing));
    let received: Vec<_> = stub
        .drain_requests()
        .into_iter()
        .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_EVENT_DISPATCH)
        .map(|(_, params)| {
            let envelope = &params["envelope"];
            assert_eq!(envelope["payload"]["surface_id"], composing);
            envelope["key"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(received, ["ime.composition_start", "surface.closed"]);
}

/// 조합 중인 터미널을 로컬에서 mesh 종류로 바꾸면 앞 조합이 끝나고 새 대상의 조합이 시작한다. 같은 종류로 다시 여는
/// 것은 조합을 끊지 않는다.
#[test]
fn converting_a_composing_surface_separates_its_compositions() {
    use crate::view::main::keys::ime_events::tests::{Seen, compose, told};
    let (mut session, mut journal) = boot();
    let mut state = crate::state::tests::test_state().0;
    let mut reader = crate::runtime::surfaces::surface_registry::test_definition("reader");
    reader.capabilities.mirror_content = true;
    reader.create = Arc::new(|id, _, _| {
        Ok(
            crate::runtime::surfaces::surface_registry::PreparedKind::local(Box::new(
                crate::model::AttachMeshSurface::new(
                    id,
                    "reader",
                    PLUGIN.into(),
                    "reader".into(),
                    false,
                ),
            )),
        )
    });
    session.runtime.surface_registry.register(reader);
    let created = send(
        &mut journal,
        request("workspace.create", serde_json::json!({}), None, 711),
    );
    let created = finish(&mut journal, &mut session, &created).result.unwrap();
    let surface = created["surface_id"].as_u64().unwrap() as u32;
    let kind = |session: &EngineSession| {
        let descriptor = session.core_state.find_surface_by_id(surface).unwrap();
        descriptor.kind.clone()
    };
    let open = |journal: &mut JournalApplication, session: &mut EngineSession, id| {
        let params = serde_json::json!({
            "surface_id": surface, "kind": "reader", "path": "/a.reader",
        });
        let sent = send(journal, request("surface.file.open", params, None, id));
        let mut stall = StallBudget::new(journal);
        loop {
            journal.poll_bootstrap(&mut [&mut *session], None).unwrap();
            for (ticket, _) in journal.requests_needing_resolution() {
                journal.resolve_public_creation(ticket, session);
            }
            if let Ok(response) = sent.try_recv() {
                assert!(response.error.is_none(), "{response:?}");
                break;
            }
            stall.nap("surface.file.open reply");
        }
    };

    compose(
        &mut state,
        &session.read(),
        InputDestination::Terminal(surface),
    );
    assert_eq!(
        told(&mut state, &mut session.borrow_mut()),
        [Seen::Start(surface)]
    );
    assert_eq!(kind(&session), "terminal");
    open(&mut journal, &mut session, 712);
    assert_eq!(kind(&session), "reader");
    let mesh = InputDestination::EguiMesh(surface);
    compose(&mut state, &session.read(), mesh);
    assert_eq!(
        told(&mut state, &mut session.borrow_mut()),
        [Seen::End(surface), Seen::Start(surface)]
    );
    open(&mut journal, &mut session, 713);
    compose(&mut state, &session.read(), mesh);
    assert_eq!(told(&mut state, &mut session.borrow_mut()), []);
}

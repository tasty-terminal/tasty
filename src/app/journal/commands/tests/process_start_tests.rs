//! 생성 요청을 App의 회차 순서(journal 처리 → 발행 → 생성 알림을 engine 큐로 옮김)대로 돌려, 프로세스의 시작과
//! 종료가 surface 생성보다 앞선 회차에 나가지 않는지 잰다.

use super::*;
use crate::app::command::CoreEvent;
use crate::app::dispatch::host_events::drain_host_events;
use crate::app::services::AppServices;
use crate::core::host_event::PendingHostEvent;
use std::time::Instant;

/// 한 회차를 돌고 나간 호스트 이벤트를 돌려준다.
pub(super) fn round(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
    services: &AppServices,
) -> Vec<PendingHostEvent> {
    journal.poll_bootstrap(&mut [&mut *session], None).unwrap();
    let sessions = std::iter::once(&mut *session);
    let events = drain_host_events(services, sessions, Instant::now(), |surface| {
        journal.creation_unannounced(surface)
    });
    for (ticket, request) in journal.requests_needing_resolution() {
        // 실제 창(view_completion)과 같이 respawn도 공개 생성 경로로 푼다.
        match request.method.as_str() {
            "workspace.create" => journal.resolve_workspace_creation(ticket, session, None),
            "surface.respawn_terminal" => journal.resolve_public_creation(ticket, session),
            _ => journal.resolve_ipc_for_engine(ticket, session),
        }
    }
    for (_, event) in std::mem::take(&mut journal.commands.completed_host_events) {
        if let notification::Notification::Ready(event) = event {
            session.borrow_mut().enqueue_host_event(event);
        }
    }
    events
}

/// 끝난 프로세스를 거둬 종료 이벤트를 쌓는다. 종료한 surface를 닫는 요청은 내지 않는다.
fn observe_exits(session: &mut EngineSession, services: &mut AppServices) {
    let mut engine = session.borrow_mut();
    let surfaces: Vec<u32> = engine
        .workspaces()
        .iter()
        .flat_map(|workspace| workspace.all_surface_ids())
        .collect();
    for surface in surfaces {
        for event in services.process_pty_output(&mut engine, surface).events {
            if let CoreEvent::TerminalProcessExited {
                surface_id,
                generation,
            } = event
            {
                let retire = crate::app::shutdown::process_exit::observe(
                    services,
                    &mut engine,
                    surface_id,
                    generation,
                );
                assert!(retire.is_some());
            }
        }
    }
}

/// 한 회차를 돌고 나간 생성·시작·종료를 순서대로 돌려준다.
fn told(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
    services: &mut AppServices,
) -> Vec<(&'static str, u32)> {
    observe_exits(session, services);
    round(journal, session, services)
        .into_iter()
        .filter_map(|event| match event {
            PendingHostEvent::SurfaceCreated { surface_id, .. } => Some(("created", surface_id)),
            PendingHostEvent::ProcessStarted { surface_id, .. } => Some(("started", surface_id)),
            PendingHostEvent::ProcessExited { surface_id, .. } => Some(("exited", surface_id)),
            _ => None,
        })
        .collect()
}

/// 요청 하나가 끝나고 `wanted`개가 나갈 때까지 돌리며 나간 순서를 모은다.
fn delivered(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
    sent: JsonRpcRequest,
    wanted: usize,
) -> (JsonRpcResponse, Vec<(&'static str, u32)>) {
    let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    let receiver = send(journal, sent);
    let mut stall = StallBudget::new(journal);
    let mut order = Vec::new();
    let mut response = None;
    loop {
        order.extend(told(journal, session, &mut services));
        if response.is_none() {
            response = receiver.try_recv().ok();
        }
        if order.len() >= wanted
            && session.runtime.pending_host_events.is_empty()
            && let Some(response) = response.take()
        {
            return (response, order);
        }
        stall.nap("structural IPC reply");
    }
}

fn respawn(surface: u32, id: u64) -> JsonRpcRequest {
    request(
        "surface.respawn_terminal",
        serde_json::json!({"surface_id": surface}),
        None,
        id,
    )
}

#[test]
fn a_process_start_waits_for_the_round_that_announces_its_surface() {
    let (mut session, mut journal) = boot();
    drop(session.borrow_mut().take_pending_host_events());
    let (response, order) = delivered(
        &mut journal,
        &mut session,
        request("workspace.create", serde_json::json!({}), None, 601),
        2,
    );
    assert!(response.error.is_none(), "{response:?}");
    let surface = response.result.unwrap()["surface_id"].as_u64().unwrap() as u32;
    assert_eq!(order, [("created", surface), ("started", surface)]);

    // 이미 있는 surface의 새 프로세스에는 기다릴 생성 알림이 없다.
    let (response, order) = delivered(&mut journal, &mut session, respawn(surface, 602), 1);
    assert!(response.error.is_none(), "{response:?}");
    assert_eq!(order, [("started", surface)]);
}

/// 뜨자마자 끝나는 프로세스도 생성, 시작, 종료 순서로 나간다. 생성 알림이 없는 respawn의 종료도 막히지 않는다.
#[test]
fn a_process_that_ends_at_once_is_told_in_order() {
    let (mut session, mut journal) = boot();
    drop(session.borrow_mut().take_pending_host_events());
    session.runtime.settings.general.startup_command = "exit 3".into();
    let (response, order) = delivered(
        &mut journal,
        &mut session,
        request("workspace.create", serde_json::json!({}), None, 611),
        3,
    );
    assert!(response.error.is_none(), "{response:?}");
    let surface = response.result.unwrap()["surface_id"].as_u64().unwrap() as u32;
    assert_eq!(
        order,
        [
            ("created", surface),
            ("started", surface),
            ("exited", surface)
        ]
    );

    let (response, order) = delivered(&mut journal, &mut session, respawn(surface, 612), 1);
    assert!(response.error.is_none(), "{response:?}");
    assert_eq!(order, [("started", surface)]);
    // respawn은 시작 명령을 다시 넣지 않으므로 새 셸에 직접 쳐서 끝낸다.
    let terminal = session.runtime.terminals.get_mut(surface);
    terminal.expect("respawned").send_key("exit 3\n");
    let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    let mut stall = StallBudget::new(&journal);
    loop {
        let order = told(&mut journal, &mut session, &mut services);
        if !order.is_empty() {
            assert_eq!(order, [("exited", surface)]);
            break;
        }
        stall.nap("exit after respawn");
    }
}

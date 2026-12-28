//! 행 판정을 실제 `App` 의 행 상태로 잰다. 새 프로세스에서 혼자 돈다(`test_rig`).

use super::*;
use crate::adapters::ui::popup::kinds::remote_row::popup_kind;
use crate::app::attach::attach_client::workspace_close::MirrorDisconnect;
use crate::app::attach::auto_attach::test_rig::{ROW, app_with_saved_row, event_loop};
use tasty_ui_widgets::{RemoteRowPopupKind, RemoteRowState};

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// Given 사용자가 끊은 저장 행, When 팝업 Reconnect 로 다시 붙은 뒤 끊겨 재연결 시간이 지나면,
/// Then 팝업은 GaveUp 이고 그 행을 쓰는 요청은 user_disconnected 로 거절되지 않는다.
#[test]
fn an_explicit_reconnect_clears_the_user_disconnect_mark() {
    alone!("an_explicit_reconnect_clears_the_user_disconnect_mark");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Connected));
    assert!(matches!(
        app.disconnect_mirror_workspace(ROW),
        MirrorDisconnect::Disconnected { .. }
    ));
    assert!(app.remote.user_disconnected.contains(&ROW));

    app.connect_saved_row(ROW, true);
    assert!(!app.remote.user_disconnected.contains(&ROW));

    // 다시 붙었다가 끊기고 재연결 시간이 지났다.
    app.remote.active.remove(&ROW);
    app.remote.sessions[0].state.phase = SessionState::Reconnecting;
    app.enter_disconnected(ROW);
    let name = app.row_state_name(ROW);
    assert_eq!(name, "disconnected");
    let view = app.row_view(ROW, name);
    assert_eq!(
        popup_kind(RemoteRowState::Disconnected, view, false),
        RemoteRowPopupKind::GaveUp
    );
    let decision = decide(app.row_facts(ROW));
    assert!(
        !matches!(decision, RowUse::Refuse(ref refusal) if refusal.reason == "user_disconnected"),
        "{decision:?}"
    );
}

fn remote_attach(app: &mut App) -> serde_json::Value {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "remote.attach",
        "params": {"profile": "rv", "remote_workspace": 3},
    }))
    .unwrap();
    let cmd = crate::ipc::server::IpcCommand::new(request, tx);
    app.attach_to_saved_row(&cmd, &crate::ipc::caller::CallerContext::local(), ROW, 3);
    let response = rx.try_recv().expect("an immediate response");
    serde_json::to_value(response).unwrap()["result"].clone()
}

/// Given 연결을 시도 중인 저장 행, When `remote.attach` 가 그 시도에 합류하고 시도가 끝내 실패하면,
/// Then 합류한 요청의 run 도 실패로 끝나 CLI 가 rc 1 을 낸다.
#[test]
fn a_joined_remote_attach_gets_the_final_failure() {
    alone!("a_joined_remote_attach_gets_the_final_failure");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    app.remote.active.insert(ROW);
    let result = remote_attach(&mut app);
    let run = result["run"].as_u64().expect("a joined request has a run");

    app.advance_row_waits();
    assert_eq!(
        crate::request_runs::lookup(run, None).unwrap()["state"],
        "running"
    );

    app.enter_disconnected(ROW);
    app.advance_row_waits();
    let ended = crate::request_runs::lookup(run, None).unwrap();
    assert_eq!(ended["state"], "failed", "{ended}");
}

/// Given 연결을 시도 중인 저장 행, When 합류한 뒤 그 시도가 연결되면, Then 합류한 run 은 성공이다.
#[test]
fn a_joined_remote_attach_gets_the_final_success() {
    alone!("a_joined_remote_attach_gets_the_final_success");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    app.remote.active.insert(ROW);
    let run = remote_attach(&mut app)["run"].as_u64().unwrap();
    app.remote.active.remove(&ROW);
    app.remote.sessions[0].state.phase = SessionState::Connected;
    app.advance_row_waits();
    assert_eq!(
        crate::request_runs::lookup(run, None).unwrap()["state"],
        "succeeded"
    );
}

/// Given 자동 첫 연결을 시도 중인 형상 없는 저장 행에 보류한 요청과 합류한 `remote.attach` run,
/// When 원격 연결 팝업이 같은 행을 넘겨받으면, Then 팝업 연결이 끝날 때까지 행은 connecting 이고 요청과
/// run 은 기다린다. 팝업 연결이 실패하면 둘 다 그 연결의 실패로 끝난다.
#[test]
fn a_popup_takeover_keeps_held_requests_and_joined_runs_for_its_result() {
    alone!("a_popup_takeover_keeps_held_requests_and_joined_runs_for_its_result");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    app.ensure_row_token(ROW);
    app.remote.active.insert(ROW);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 7, "method": "terminal.spawn", "params": {"workspace": ROW},
    }))
    .unwrap();
    let held = Gated::Ipc {
        cmd: crate::ipc::server::IpcCommand::new(request, tx),
        progress: Default::default(),
    };
    app.hold_for_remote_row(held, RowUse::Wait(ROW));
    let run = remote_attach(&mut app)["run"].as_u64().unwrap();

    app.take_over_saved_row(ROW);
    app.advance_row_waits();
    assert_eq!(app.row_state_name(ROW), "connecting");
    assert!(rx.try_recv().is_err(), "the held request still waits");
    assert_eq!(
        crate::request_runs::lookup(run, None).unwrap()["state"],
        "running"
    );

    let engine = app
        .engines
        .all_sessions()
        .find(|engine| engine.core_state.has_workspace(ROW))
        .unwrap()
        .id;
    let popup = crate::app::attach::attach_client::pending::PendingMirrorInstall {
        engine,
        row: Some(ROW),
        window: None,
        view: None,
        selection: None,
        activate: true,
        binding: Some(crate::app::attach::auto_attach::test_rig::binding()),
        row_token: None,
        reconnect: None,
        resync: false,
        run: None,
        user: true,
        user_connect: false,
        explicit: false,
        manual: None,
        profile: Some("rv".to_string()),
        remote_workspace: Some(3),
        resolve_attempt: None,
        graph_surface: None,
        tutorial: None,
        endpoint_port: None,
        sent_resume: None,
    };
    let ticket = tasty_remote::pending_connection::ConnectionTicket(1);
    let token = app.remote.begin_attempt(Some(ROW), None).unwrap();
    app.remote.hold_failed(
        ticket,
        token,
        tasty_remote::transport::OccupiedRefusal {
            holder: Some(9),
            server: Some(1),
        }
        .into(),
    );
    let message = app.remote.connection_error(ticket).expect("a failure");
    app.fail_pending_mirror(ticket, &popup, message);
    app.advance_row_waits();
    let answered =
        serde_json::to_value(rx.try_recv().expect("the held request is answered")).unwrap();
    assert_eq!(
        answered["error"]["data"]["reason"], "occupied",
        "{answered}"
    );
    let ended = crate::request_runs::lookup(run, None).unwrap();
    assert_eq!(ended["state"], "failed", "{ended}");
    assert!(
        ended.to_string().contains("another client holds"),
        "{ended}"
    );
}

/// 손실 뒤 재동기화(Resync) 중인 행: 단계는 Connected 지만 소켓을 놓았다.
fn resyncing_app(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>) -> App {
    let mut app = app_with_saved_row(event_loop, Some(SessionState::Connected));
    app.ensure_row_token(ROW);
    app.remote.sessions[0].state.resync_pending = Some(0);
    crate::app::attach::attach_client::tests::settle_transport_end(
        &app.remote.sessions[0],
        tasty_remote::transport_end::EndReason::Lost,
    );
    app
}

/// Given 재동기화 중인 저장 행, When `remote.attach`가 그 행에 오고 재동기화가 끝나 다시 살아나면,
/// Then 요청은 붙는 중으로 답하고 run 은 버려지지 않고 성공으로 끝난다.
#[test]
fn a_remote_attach_during_resync_gets_its_success() {
    alone!("a_remote_attach_during_resync_gets_its_success");
    let event_loop = event_loop();
    let mut app = resyncing_app(&event_loop);
    let result = remote_attach(&mut app);
    assert_eq!(result["attaching"], true, "{result}");
    let run = result["run"].as_u64().unwrap();
    app.advance_row_waits();
    assert_eq!(
        crate::request_runs::lookup(run, None).unwrap()["state"],
        "running"
    );

    app.remote.sessions[0].state.resync_pending = None;
    crate::app::attach::attach_client::tests::replace_with_open_transport(
        &mut app.remote.sessions[0],
    );
    app.advance_row_waits();
    assert_eq!(
        crate::request_runs::lookup(run, None).unwrap()["state"],
        "succeeded"
    );
}

/// Given 재동기화 중인 저장 행, When `remote.attach`가 그 행에 오고 재동기화가 다시 시도해도 같은
/// 거절(원격 workspace 없음)로 실패하면, Then run 은 그 실패로 끝난다.
#[test]
fn a_remote_attach_during_resync_gets_its_failure() {
    alone!("a_remote_attach_during_resync_gets_its_failure");
    let event_loop = event_loop();
    let mut app = resyncing_app(&event_loop);
    let run = remote_attach(&mut app)["run"].as_u64().unwrap();
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .unwrap();
    assert!(target.resync);

    app.fail_pending_mirror(
        tasty_remote::pending_connection::ConnectionTicket(1),
        &target,
        "workspace attach rejected: workspace_not_found".to_string(),
    );
    app.advance_row_waits();
    let ended = crate::request_runs::lookup(run, None).unwrap();
    assert_eq!(ended["state"], "failed", "{ended}");
    assert!(
        ended.to_string().contains("remote_workspace_missing"),
        "{ended}"
    );
}

/// Given 백오프 예약을 기다리는 재연결 중인 행, When 그 행을 쓰는 요청이 오면, Then 요청은 기다리고
/// 재연결 구간의 시작 시각·시도 수·다음 예약은 그대로다. 사용자의 명시적 연결만 새 구간을 시작한다.
#[test]
fn a_request_joins_the_reconnect_schedule_without_resetting_it() {
    alone!("a_request_joins_the_reconnect_schedule_without_resetting_it");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    let now = Instant::now();
    let mut slot = tasty_remote::outbound::ReconnectSlot::new();
    slot.started = now - Duration::from_secs(10);
    slot.attempts = 3;
    slot.next_attempt = now + Duration::from_secs(60);
    let (started, next) = (slot.started, slot.next_attempt);
    app.remote.reconnect.insert(ROW, slot);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "terminal.spawn", "params": {"workspace": ROW},
    }))
    .unwrap();

    assert_eq!(app.remote_row_use(&request), RowUse::Wait(ROW));
    let slot = &app.remote.reconnect[&ROW];
    assert_eq!(
        (slot.started, slot.attempts, slot.next_attempt),
        (started, 3, next)
    );
    assert!(
        !app.remote.active.contains(&ROW),
        "no attempt starts ahead of the schedule"
    );

    app.connect_saved_row(ROW, true);
    let slot = &app.remote.reconnect[&ROW];
    assert!(
        slot.started > started,
        "an explicit connect starts a new window"
    );
    assert_eq!(slot.attempts, 0);
}

/// Given 재시작 뒤 첫 연결이 workspace_not_found 로 끝난 저장 행, Then 같은 실행 안에서는 다른 곳에서
/// 닫힌 행이다: 팝업 Closed, 메뉴 Connect 꺼짐, 다시 옮겨 와도 연결하지 않음, 그 행을 쓰는 요청은
/// 형상 유무와 상관없이 연결하지 않고 remote_workspace_missing 으로 거절. 재시작하면 Connect 가 켜진다.
#[test]
fn a_first_connect_to_a_missing_workspace_is_closed_elsewhere_for_the_run() {
    alone!("a_first_connect_to_a_missing_workspace_is_closed_elsewhere_for_the_run");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    app.on_first_connect_failed(
        ROW,
        &crate::app::attach::auto_attach::test_rig::binding(),
        &anyhow::anyhow!("workspace attach rejected: workspace_not_found"),
        crate::app::attach::auto_attach::FailureOrigin::Message,
    );
    let view = app.row_view(ROW, app.row_state_name(ROW));
    assert!(view.closed_elsewhere);
    assert_eq!(
        popup_kind(RemoteRowState::NotConnected, view, true),
        RemoteRowPopupKind::Closed
    );
    assert!(!tasty_ui_widgets::remote_row_menu(RemoteRowState::NotConnected, true).connect);

    app.maybe_connect_visible_row(Some(ROW), None);
    assert!(
        !app.remote.active.contains(&ROW),
        "a revisit does not connect"
    );

    let missing = |decision: RowUse| matches!(decision, RowUse::Refuse(ref refusal) if refusal.reason == "remote_workspace_missing");
    assert!(missing(decide(app.row_facts(ROW))));
    let mut shaped =
        crate::app::attach::attach_client::tests::test_session(ROW, Default::default());
    shaped.state.saved_row = Some(ROW);
    shaped.state.phase = SessionState::Disconnected;
    app.remote.sessions.push(shaped);
    assert!(missing(decide(app.row_facts(ROW))));
    assert!(!app.remote.active.contains(&ROW));

    // 안내는 메모리에만 있다. 다음 실행의 같은 행은 표지가 없다.
    let restarted = app_with_saved_row(&event_loop, None);
    assert!(!restarted.row_closed_elsewhere(ROW));
    assert!(tasty_ui_widgets::remote_row_menu(RemoteRowState::NotConnected, false).connect);
}

/// 행 `ROW` 의 연결 준비를 마친 첫 연결 설치 대기. 시작한 창은 시험 rig 의 행 창이다.
fn queue_first_connect_install(app: &mut App, user: bool) {
    let engine = app
        .engines
        .all_sessions()
        .find(|engine| engine.core_state.has_workspace(ROW))
        .unwrap();
    let row_token = engine
        .remote
        .client
        .row_tokens
        .get(&ROW)
        .map(std::sync::Arc::downgrade);
    let target = crate::app::attach::attach_client::pending::PendingMirrorInstall {
        engine: engine.id,
        row: Some(ROW),
        window: Some(winit::window::WindowId::from(u64::MAX - 2)),
        view: None,
        selection: None,
        activate: true,
        binding: Some(crate::app::attach::auto_attach::test_rig::binding()),
        row_token,
        reconnect: None,
        resync: false,
        run: None,
        user,
        user_connect: false,
        explicit: false,
        manual: None,
        profile: Some("rv".to_string()),
        remote_workspace: Some(3),
        resolve_attempt: None,
        graph_surface: None,
        tutorial: None,
        endpoint_port: None,
        sent_resume: None,
    };
    app.state.mirror_attempts.register_connection(
        tasty_remote::pending_connection::ConnectionTicket(1),
        target,
    );
}

/// 형상 없는 저장 행의 첫 연결이 설치 대기 중일 때 행의 창을 park 하고 다시 연다.
fn park_and_reopen_while_installing(user: bool) {
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    app.ensure_row_token(ROW);
    if user {
        app.take_over_saved_row(ROW);
    } else {
        app.remote.active.insert(ROW);
    }
    queue_first_connect_install(&mut app, user);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 7, "method": "terminal.spawn", "params": {"workspace": ROW},
    }))
    .unwrap();
    let held = Gated::Ipc {
        cmd: crate::ipc::server::IpcCommand::new(request, tx),
        progress: Default::default(),
    };
    app.hold_for_remote_row(held, RowUse::Wait(ROW));
    let run = remote_attach(&mut app)["run"].as_u64().unwrap();
    assert_eq!(app.row_state_name(ROW), "connecting");

    let (state, _) = crate::state::tests::test_state();
    let parked = app
        .engines
        .park(winit::window::WindowId::from(u64::MAX - 2), state)
        .expect("the row's window is parked");
    app.run_install_stage();
    app.advance_row_waits();
    assert!(
        !app.remote.active.contains(&ROW),
        "the discarded attempt ends"
    );
    assert!(app.remote.pending_reactivation.contains(&ROW));
    let answered =
        serde_json::to_value(rx.try_recv().expect("the held request is answered")).unwrap();
    assert_eq!(
        answered["error"]["data"]["reason"], "window_parked",
        "{answered}"
    );
    let ended = crate::request_runs::lookup(run, None).unwrap();
    assert_eq!(ended["state"], "failed", "{ended}");

    let (reopened, _) = app.engines.unpark_first_main().expect("a parked engine");
    assert_eq!(reopened, parked);
    app.engines.attach_window(
        winit::window::WindowId::from(u64::MAX - 3),
        reopened,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
    assert_ne!(app.row_state_name(ROW), "connecting");
    // 다시 보이게 된 행을 막는 진행 중 표지가 없어, 보이게 된 프레임에 새 첫 연결로 간다.
    let facts = app.row_facts(ROW);
    assert!(!facts.active && facts.has_window && facts.phase.is_none());
    assert_eq!(decide(facts), RowUse::Wait(ROW));
}

/// Given 자동 첫 연결이 설치 대기 중인 형상 없는 저장 행, When 행의 창을 park 했다가 다시 열면,
/// Then 행은 연결 중으로 멈추지 않고 다시 보일 때 연결할 행으로 남는다. 보류 요청은 window_parked 로,
/// 합류 run 은 실패로 끝난다.
#[test]
fn a_parked_window_ends_an_auto_first_connect_waiting_to_install() {
    alone!("a_parked_window_ends_an_auto_first_connect_waiting_to_install");
    park_and_reopen_while_installing(false);
}

/// Given 원격 팝업이 넘겨받아 설치 대기 중인 첫 연결, When 행의 창을 park 했다가 다시 열면,
/// Then 자동 첫 연결과 같이 끝난다.
#[test]
fn a_parked_window_ends_a_taken_over_first_connect_waiting_to_install() {
    alone!("a_parked_window_ends_a_taken_over_first_connect_waiting_to_install");
    park_and_reopen_while_installing(true);
}

/// Given 행 토큰이 바뀐 뒤 남은 낡은 설치 대기와 새 시도가 가진 진행 중 표지, When 그 대기를 버리면,
/// Then 새 시도의 진행 중 표지는 그대로다.
#[test]
fn a_discarded_install_leaves_the_mark_of_a_newer_attempt() {
    alone!("a_discarded_install_leaves_the_mark_of_a_newer_attempt");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    app.ensure_row_token(ROW);
    queue_first_connect_install(&mut app, false);
    for engine in app.engines.all_sessions_mut() {
        if engine.core_state.has_workspace(ROW) {
            engine
                .remote
                .client
                .row_tokens
                .insert(ROW, std::sync::Arc::new(()));
        }
    }
    app.remote.active.insert(ROW);
    app.run_install_stage();
    assert!(
        app.state.mirror_attempts.connection_snapshot().is_empty(),
        "the stale install was discarded"
    );
    assert!(app.remote.active.contains(&ROW));
    assert!(!app.remote.pending_reactivation.contains(&ROW));
}

/// Given 연결을 시도 중인 저장 행에 보류한 플러그인 호출, When 행이 아직 연결되지 않았으면, Then 재개가 없다.
/// When 행이 연결된 뒤 IPC 회차가 진행하면, Then 재개 사실이 플러그인 redraw 판단에 한 번 남는다.
#[test]
fn a_resumed_plugin_call_reaches_the_plugin_redraw_decision() {
    alone!("a_resumed_plugin_call_reaches_the_plugin_redraw_decision");
    const CALLER: &str = "com.test.row-resume-caller";
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    app.remote.active.insert(ROW);
    let mut manager = crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let _caller = manager.attach_caller_stub_for_test(CALLER);
    manager.queue_plugin_call_for_test(CALLER, 1, "banner.close", serde_json::json!({}));
    let call = manager.take_pending_plugin_calls().remove(0);
    app.plugin_manager = Some(manager);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "banner.close", "params": {},
    }))
    .unwrap();
    let held = Gated::Plugin {
        call,
        request,
        progress: Default::default(),
    };
    app.hold_for_remote_row(held, RowUse::Wait(ROW));

    assert!(!app.advance_row_waits(), "행이 연결되기 전에 재개했다");

    app.remote.active.remove(&ROW);
    app.remote.sessions[0].state.phase = SessionState::Connected;
    // IPC 회차가 행 대기를 진행하고 재개 사실을 남긴다.
    app.process_ipc();
    assert!(
        std::mem::take(&mut app.plugin_calls_resumed),
        "연결된 행의 플러그인 호출을 재개하고도 redraw 판단에 넘기지 않았다"
    );
    assert!(!app.advance_row_waits(), "재개한 호출을 다시 재개했다");
}

/// Given 연결을 시도 중이거나 사용자가 끊은 저장 행에 보류한 외부 요청과 플러그인 호출, When 저널이 중단되면,
/// Then 다음 IPC 회차가 행의 상태와 관계없이 둘 다 중단 오류로 한 번 거절한다.
#[test]
fn a_halt_refuses_requests_waiting_for_a_row() {
    alone!("a_halt_refuses_requests_waiting_for_a_row");
    const CALLER: &str = "com.test.row-halt-caller";
    let event_loop = event_loop();
    for failed in [false, true] {
        let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
        app.remote.active.insert(ROW);
        let mut manager = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let stub = manager.attach_caller_stub_for_test(CALLER);
        manager.queue_plugin_call_for_test(CALLER, 7, "banner.close", serde_json::json!({}));
        let call = manager.take_pending_plugin_calls().remove(0);
        app.plugin_manager = Some(manager);
        let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "banner.close", "params": {},
        }))
        .unwrap();
        let held = Gated::Plugin {
            call,
            request: request.clone(),
            progress: Default::default(),
        };
        app.hold_for_remote_row(held, RowUse::Wait(ROW));
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let held = Gated::Ipc {
            cmd: crate::ipc::server::IpcCommand::new(request, tx),
            progress: Default::default(),
        };
        app.hold_for_remote_row(held, RowUse::Wait(ROW));
        if failed {
            app.enter_disconnected(ROW);
        }

        app.journal.halt_for_test("injected publication failure");
        app.process_ipc();
        let error = rx
            .try_recv()
            .expect("the external caller is answered")
            .error
            .expect("refusal");
        assert_eq!(error.code, -32000, "failed={failed}");
        let replies: Vec<_> = stub
            .drain_requests()
            .into_iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_IPC_RESULT)
            .map(|(_, params)| params)
            .collect();
        assert_eq!(
            replies,
            [serde_json::json!({
                "call_id": 7,
                "result": null,
                "error": error.message,
                "error_code": error.code,
            })],
            "failed={failed}"
        );
        app.process_ipc();
        assert!(stub.drain_requests().is_empty(), "answered once");
    }
}

/// Given 연결을 시도 중인 행에 합류한 run, When 저널이 중단되면, Then 행의 상태를 바꿀 처리가 더 돌지
/// 않으므로 그 회차에 run 을 실패로 끝낸다.
#[test]
fn a_halt_ends_a_joined_run() {
    alone!("a_halt_ends_a_joined_run");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    app.remote.active.insert(ROW);
    let run = remote_attach(&mut app)["run"].as_u64().unwrap();
    app.advance_row_waits();
    assert_eq!(
        crate::request_runs::lookup(run, None).unwrap()["state"],
        "running"
    );

    app.journal.halt_for_test("injected publication failure");
    app.process_ipc();
    let ended = crate::request_runs::lookup(run, None).unwrap();
    assert_eq!(ended["state"], "failed", "{ended}");
    assert!(
        ended["result"]
            .as_str()
            .is_some_and(|text| text.contains("injected publication failure")),
        "{ended}"
    );
    assert!(app.row_waits.is_empty());
}

/// Given run 없이 시작한 자동 연결 시도에 합류한 `remote.attach`, When 구조 저널이 중단되면, Then 합류한 run 은
/// 실패하고 시도도 취소된다. 시도가 남으면 원격의 점유를 얻은 채 설치되지 않는다.
#[test]
fn a_halt_cancels_the_automatic_attempt_a_request_joined() {
    alone!("a_halt_cancels_the_automatic_attempt_a_request_joined");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    app.ensure_row_token(ROW);
    let token = app.remote.begin_attempt(Some(ROW), None).expect("attempt");
    for resolving in [true, false] {
        let target = app
            .mirror_install_target(None, Some(ROW), Some(0), false)
            .expect("the row");
        assert!(target.run.is_none());
        let attempts = &mut app.state.mirror_attempts;
        if resolving {
            attempts.register_endpoint(token.clone(), target);
        } else {
            let ticket = tasty_remote::pending_connection::ConnectionTicket(9_001);
            attempts.register_connection(ticket, target);
        }
    }
    app.remote.active.insert(ROW);
    let run = remote_attach(&mut app)["run"].as_u64().expect("a run");
    app.journal.halt_for_test("injected publication failure");
    app.end_remote_waits_while_halted();
    app.advance_row_waits();
    let ended = crate::request_runs::lookup(run, None).unwrap();
    assert_eq!(ended["state"], "failed", "{ended}");
    assert!(!token.is_active(), "the endpoint lookup goes on");
    assert_eq!(app.state.mirror_attempts.row_attempts(ROW).count(), 0);
}

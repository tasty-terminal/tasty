//! `remote.disconnect` 를 실제 `App` 의 행 상태로 잰다. 새 프로세스에서 혼자 돈다(`test_rig`).

use super::*;
use crate::app::attach::auto_attach::test_rig::{ROW, app_with_saved_row, binding, event_loop};
use std::collections::HashMap;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// 에이전트 mirror 로 쓰는 local workspace id. 시험 장치의 다른 id 와 겹치지 않는다.
const AGENT_MIRROR: u32 = 9_100;

/// 시험 장치의 행 세션은 기본 원격 id 를 갖는다. 실제 저장 행처럼 binding 의 원격 id 로 맞춘다.
fn saved_row_app(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    phase: Option<SessionState>,
) -> App {
    let mut app = app_with_saved_row(event_loop, phase);
    for session in &mut app.remote.sessions {
        session.state.remote_workspace = binding().remote_workspace;
    }
    app
}

fn disconnect(app: &mut App, workspace_id: u32) -> serde_json::Value {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "remote.disconnect",
        "params": {"workspace_id": workspace_id},
    }))
    .unwrap();
    let cmd = crate::ipc::server::IpcCommand::new(request, tx);
    app.ipc_dispatch_remote_disconnect(&cmd);
    serde_json::to_value(rx.try_recv().expect("an immediate response")).unwrap()
}

fn row_token(app: &App) -> Option<std::sync::Arc<()>> {
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    app.engines
        .get(engine)
        .and_then(|session| session.remote.client.row_tokens.get(&ROW).cloned())
}

fn assert_disconnected_now(response: &serde_json::Value, previous_state: &str) {
    let result = &response["result"];
    assert_eq!(result["disconnected"], true, "{response}");
    assert_eq!(result["already_disconnected"], false, "{response}");
    assert_eq!(result["previous_state"], previous_state, "{response}");
    assert_eq!(result["workspace_id"], ROW, "{response}");
    assert_eq!(result["remote_workspace"], binding().remote_workspace);
}

fn assert_already_disconnected(response: &serde_json::Value, previous_state: &str) {
    let result = &response["result"];
    assert_eq!(result["disconnected"], false, "{response}");
    assert_eq!(result["already_disconnected"], true, "{response}");
    assert_eq!(result["previous_state"], previous_state, "{response}");
    assert_eq!(result["workspace_id"], ROW, "{response}");
    assert_eq!(result["remote_workspace"], binding().remote_workspace);
}

/// Given 연결된 저장 행, When `remote.disconnect` 를 보내면, Then 이번 호출이 끊었다고 답하고 행은
/// 사용자가 끊은 `disconnected` 다. When 같은 요청을 다시 보내면(닫기 회신을 기다리던 행),
/// Then 이미 끊겼다고 답하고 `Detach` 를 다시 보내지 않으며 행 토큰·재연결 항목·세션 단계가 그대로다.
/// 닫기 결과 안내 토스트는 `Detach` 전송과 같은 분기에서 건너뛴다(이 장치에는 토스트를 받을 창이 없다).
#[test]
fn a_second_disconnect_of_a_saved_row_answers_already_disconnected_and_changes_nothing() {
    alone!("a_second_disconnect_of_a_saved_row_answers_already_disconnected_and_changes_nothing");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));

    assert_disconnected_now(&disconnect(&mut app, ROW), "connected");
    assert_eq!(app.row_state_name(ROW), "disconnected");
    assert!(app.remote.user_disconnected.contains(&ROW));

    // 보낸 프레임을 받는 세션으로 바꿔 두 번째 호출이 원격에 무엇을 보내는지 본다.
    let (mut watched, frames) =
        crate::app::attach::attach_client::tests::test_session_with_frames(ROW, HashMap::new());
    watched.state.saved_row = Some(ROW);
    watched.state.phase = SessionState::Disconnected;
    watched.state.remote_workspace = binding().remote_workspace;
    crate::app::attach::attach_client::workspace_close::note_sent(&mut watched, 7);
    app.remote.sessions[0] = watched;
    let token = row_token(&app);
    let reconnect = app.remote.reconnect.get(&ROW).map(|entry| entry.given_up);

    assert_already_disconnected(&disconnect(&mut app, ROW), "disconnected");
    assert!(frames.try_recv().is_err(), "no second Detach");
    let after = row_token(&app);
    assert!(
        match (&token, &after) {
            (Some(before), Some(after)) => std::sync::Arc::ptr_eq(before, after),
            (None, None) => true,
            _ => false,
        },
        "the row token is not replaced"
    );
    assert_eq!(
        app.remote.reconnect.get(&ROW).map(|entry| entry.given_up),
        reconnect
    );
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert!(app.remote.user_disconnected.contains(&ROW));
}

/// Given 재연결 중인 저장 행, When 끊기를 보내면, Then 이번 호출이 끊었고 행은 `disconnected` 다.
#[test]
fn disconnecting_a_reconnecting_row_disconnects_it() {
    alone!("disconnecting_a_reconnecting_row_disconnects_it");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Reconnecting));

    assert_disconnected_now(&disconnect(&mut app, ROW), "reconnecting");
    assert_eq!(app.row_state_name(ROW), "disconnected");
}

/// Given 첫 연결 중이고 아직 시도가 큐에 없는 저장 행, When 끊기를 보내면, Then 상태를 시도 취소 전에 읽어
/// `previous_state: "connecting"` 으로 끊었다고 답하고 연결 시도 표지가 지워진다.
#[test]
fn a_connecting_row_without_queued_attempts_is_disconnected_not_already() {
    alone!("a_connecting_row_without_queued_attempts_is_disconnected_not_already");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    app.remote.active.insert(ROW);

    assert_disconnected_now(&disconnect(&mut app, ROW), "connecting");
    assert!(!app.remote.active.contains(&ROW));
    assert!(app.remote.user_disconnected.contains(&ROW));
}

/// Given 첫 연결 중이라 이번 실행에서 아직 화면이 없는 저장 행, When 사용자가 끊으면, Then 연결 팝업은
/// 아직 붙지 않은 행(Not connected)이 아니라 사용자 끊음 종류다. 화면이 없으니 형상 없는 모양(Connect)이다.
#[test]
fn a_row_disconnected_while_first_connecting_shows_the_user_kind() {
    alone!("a_row_disconnected_while_first_connecting_shows_the_user_kind");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    app.remote.active.insert(ROW);

    assert_disconnected_now(&disconnect(&mut app, ROW), "connecting");
    assert_eq!(
        popup_kind_of(&mut app, ROW),
        tasty_ui_widgets::RemoteRowPopupKind::User
    );
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    let read = app.engines.get(engine).expect("the row engine").read();
    // 팝업은 마지막 화면 위 모양(scrim·Reconnect)이 아니라 빈 workspace 모양(Connect)이다.
    let ws = read
        .workspaces()
        .into_iter()
        .find(|ws| ws.id == ROW)
        .expect("the row");
    assert_eq!(
        crate::adapters::ui::popup::kinds::remote_row::wanted(&read, ws),
        Some(false)
    );
    let copy = tasty_ui_widgets::remote_row_popup_copy(
        tasty_ui_widgets::RemoteRowPopupKind::User,
        false,
        tasty_ui_widgets::REMOTE_ROW_USER_BODY_STAY,
    );
    assert_eq!(copy.button, tasty_ui_widgets::REMOTE_ROW_CONNECT_KEY);
    // 행 표지(`sidebar::remote_row::mark_state`)가 disconnected 로 읽는 사실: 화면 없는 행의 사용자 끊음.
    assert_eq!(
        read.remote_row_state(ROW),
        tasty_ui_widgets::RemoteRowState::NotConnected
    );
    assert!(read.remote_row_view(ROW).user_disconnected);
}

/// Given 재시작 뒤 아직 붙지 않은 저장 행, When 끊기를 보내면, Then 이미 끊겼다고 답하되 끊음 표지를 걸어
/// 그 행을 쓰는 요청이 자동으로 연결하지 않고 `user_disconnected` 로 거절된다.
#[test]
fn a_not_connected_row_answers_already_disconnected_and_keeps_the_user_mark() {
    alone!("a_not_connected_row_answers_already_disconnected_and_keeps_the_user_mark");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);

    assert_already_disconnected(&disconnect(&mut app, ROW), "not_connected");
    assert!(app.remote.user_disconnected.contains(&ROW));
    let decision = decide(app.row_facts(ROW));
    assert!(
        matches!(decision, RowUse::Refuse(ref refusal) if refusal.reason == "user_disconnected"),
        "{decision:?}"
    );
}

/// Given 첫 연결에 실패한 저장 행(`failed`)과 다른 곳에서 원격 workspace 가 닫힌 행, When 끊기를 보내면,
/// Then 둘 다 이미 끊겼다고 답한다.
#[test]
fn failed_and_closed_elsewhere_rows_answer_already_disconnected() {
    alone!("failed_and_closed_elsewhere_rows_answer_already_disconnected");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    app.remote.pending_reactivation.insert(ROW);
    assert_already_disconnected(&disconnect(&mut app, ROW), "failed");

    let mut app = saved_row_app(&event_loop, Some(SessionState::Disconnected));
    app.remote.refusals.note(
        ROW,
        tasty_remote::refusal::RowNoticeKind::RemoteWorkspaceMissing,
        &binding(),
    );
    assert!(app.row_closed_elsewhere(ROW));
    assert_already_disconnected(&disconnect(&mut app, ROW), "disconnected");
}

/// Given 에이전트 mirror(저장 행이 아닌 attach 세션), When 끊기를 보내면, Then 이번 호출이 끊었고 세션이 사라진다.
/// When 같은 id 로 다시 보내면, Then `workspace_not_found` 오류다. 일반 workspace 는 `not_a_mirror` 오류다.
#[test]
fn agent_mirrors_disconnect_once_and_other_workspaces_are_refused_with_a_reason() {
    alone!("agent_mirrors_disconnect_once_and_other_workspaces_are_refused_with_a_reason");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    let mut session =
        crate::app::attach::attach_client::tests::test_session(AGENT_MIRROR, HashMap::new());
    session.state.remote_workspace = 42;
    app.remote.sessions.push(session);

    let first = disconnect(&mut app, AGENT_MIRROR);
    let result = &first["result"];
    assert_eq!(result["disconnected"], true, "{first}");
    assert_eq!(result["already_disconnected"], false, "{first}");
    assert_eq!(result["remote_workspace"], 42, "{first}");
    assert!(result.get("previous_state").is_none(), "{first}");
    assert!(app.remote.sessions.is_empty());

    let again = disconnect(&mut app, AGENT_MIRROR);
    assert_eq!(again["error"]["code"], -32602, "{again}");
    assert_eq!(again["error"]["data"]["reason"], "workspace_not_found");
    assert_eq!(again["error"]["data"]["workspace_id"], AGENT_MIRROR);

    let plain = app
        .engines
        .all_sessions()
        .flat_map(|session| {
            session
                .core_state
                .workspaces()
                .into_iter()
                .map(|ws| ws.id)
                .collect::<Vec<_>>()
        })
        .find(|id| *id != ROW)
        .expect("a plain workspace");
    let refused = disconnect(&mut app, plain);
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert_eq!(
        refused["error"]["data"]["reason"], "not_a_mirror",
        "{refused}"
    );
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("is not a mirror with an attach session")
    );
}

/// 연결된 저장 행의 연결을 끝낸다. `forced` 면 서버의 강제 끊기 통지를 받은 것처럼 표지를 먼저 세운다.
fn end_row_connection(app: &mut App, forced: bool) {
    let session = app
        .remote
        .sessions
        .iter()
        .find(|session| session.state.saved_row == Some(ROW))
        .expect("the row session");
    crate::app::attach::attach_client::tests::settle_transport_end(
        session,
        if forced {
            tasty_remote::transport_end::EndReason::Forced
        } else {
            tasty_remote::transport_end::EndReason::Lost
        },
    );
    app.apply_attach_client_output();
}

/// Given 연결된 저장 행, When 서버가 강제로 끊어 연결이 끝나면, Then 재연결 구간 없이 사용자가 끊은
/// `disconnected` 행이 되고, 그 행으로 다시 옮기거나 재연결 예약을 돌려도 연결을 시작하지 않는다.
/// 명시적 연결은 표지를 지우고 연결을 시작한다.
#[test]
fn a_force_detached_saved_row_stays_disconnected_until_an_explicit_connect() {
    alone!("a_force_detached_saved_row_stays_disconnected_until_an_explicit_connect");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));

    end_row_connection(&mut app, true);
    assert_eq!(app.row_state_name(ROW), "disconnected");
    assert!(app.remote.user_disconnected.contains(&ROW));
    assert!(
        app.remote
            .reconnect
            .get(&ROW)
            .is_some_and(|slot| slot.given_up)
    );

    app.maybe_connect_visible_row(Some(ROW), None);
    app.maybe_trigger_reconnect(Some(ROW), None);
    assert!(
        !app.remote.active.contains(&ROW),
        "no attempt after a force detach"
    );
    assert_eq!(app.row_state_name(ROW), "disconnected");

    assert!(force_detach_marked(&app), "the stop is saved for a restart");

    app.connect_saved_row(ROW, true);
    assert!(!app.remote.user_disconnected.contains(&ROW));
    assert!(!force_detach_marked(&app));
    assert_ne!(app.row_state_name(ROW), "disconnected");
}

fn mirror_alive(app: &App, workspace: u32) -> bool {
    app.engines
        .all_sessions()
        .any(|session| session.core_state.has_workspace(workspace))
}

/// 강제로 끊긴 연결의 끊김 토스트(`attach.toast.mirror_disconnected`)는 세션과 workspace 를 지우는 정리
/// (`cleanup_mirror_workspace` 의 `from_disconnect`)에서만 나온다. 이 장치의 창에는 화면(MainView)이 없어
/// 토스트를 쌓는 창 쪽 분기를 탈 수 없으므로, 행의 engine 을 park 하고 어느 끝 경로를 탔는지로 잰다.
/// Given 연결된 저장 행, When 서버가 강제로 끊는다, Then 정리 경로를 타지 않고 세션과 행의 형상이
/// 남은 채 끊긴 행이 된다(끊김 토스트 없음, 행 표지·연결 팝업이 사유를 보인다).
/// Given 같은 engine 의 저장되지 않은 mirror, When 서버가 강제로 끊는다, Then 정리 경로가 세션과 그 workspace 를
/// 지운다. 토스트를 쌓는 것 자체는 창 화면이 필요해 이 시험이 재지 않는다.
#[test]
fn a_force_detached_saved_row_skips_the_toast_cleanup_path() {
    alone!("a_force_detached_saved_row_skips_the_toast_cleanup_path");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));
    let mut mirror = crate::model::Workspace::new_with_terminal_marker(
        AGENT_MIRROR,
        "agent".to_string(),
        9_101,
        9_102,
        9_103,
    );
    mirror.mirror = true;
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(mirror);
    park_row_window(&mut app);
    let mut agent =
        crate::app::attach::attach_client::tests::test_session(AGENT_MIRROR, HashMap::new());
    agent.state.remote_workspace = 42;
    agent.state.phase = SessionState::Connected;
    crate::app::attach::attach_client::tests::settle_transport_end(
        &agent,
        tasty_remote::transport_end::EndReason::Forced,
    );
    app.remote.sessions.push(agent);
    assert!(mirror_alive(&app, ROW));
    assert!(mirror_alive(&app, AGENT_MIRROR));

    end_row_connection(&mut app, true);
    assert_eq!(app.row_state_name(ROW), "disconnected");
    assert!(
        app.remote
            .sessions
            .iter()
            .any(|session| session.state.saved_row == Some(ROW)),
        "the saved row keeps its session"
    );
    assert!(mirror_alive(&app, ROW), "the saved row keeps its shape");
    assert!(
        !app.remote
            .sessions
            .iter()
            .any(|session| session.state.local_workspace == AGENT_MIRROR),
        "an unsaved mirror still ends its session"
    );
    assert!(
        !mirror_alive(&app, AGENT_MIRROR),
        "the cleanup that carries the toast removed the unsaved mirror"
    );
}

fn force_detach_marked(app: &App) -> bool {
    app.services
        .registries
        .remote_force_detached
        .read(|marks| marks.contains(&binding()))
}

/// Given 강제로 끊겨 저장된 표지가 남은 행, When 클라이언트를 다시 시작해 실행 중 표지를 잃고 그 행이 보여도,
/// Then 자동으로 붙지 않는다. 명시적 연결은 저장된 표지를 지우고, 그 뒤 연결만 끊기면 평소처럼 재연결한다.
/// 재시작은 실행 중 표지가 없는 새 App 과 저장된 목록으로 재현한다(프로세스 재시작은 아니다).
#[test]
fn a_force_detached_row_stays_stopped_after_a_restart_until_an_explicit_connect() {
    alone!("a_force_detached_row_stays_stopped_after_a_restart_until_an_explicit_connect");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    app.services
        .registries
        .remote_force_detached
        .update(|marks| marks.insert(binding()));
    assert!(!app.remote.user_disconnected.contains(&ROW));

    // 기동이 저장 표지를 읽은 직후 거는 보류.
    app.hold_marked_targets();
    app.maybe_connect_visible_row(Some(ROW), None);
    assert!(app.row_blocked(ROW));
    assert!(
        !app.remote.active.contains(&ROW),
        "a restored force-detached row does not connect by itself"
    );

    app.connect_saved_row(ROW, true);
    assert!(!force_detach_marked(&app));
    assert!(
        !app.row_blocked(ROW),
        "the explicit connect released the row"
    );
}

/// Given 연결된 저장 행, When 통지 없이 연결만 끊기면(EOF·heartbeat), Then 지금처럼 재연결 중이 된다.
#[test]
fn a_saved_row_that_only_lost_its_connection_reconnects() {
    alone!("a_saved_row_that_only_lost_its_connection_reconnects");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));

    end_row_connection(&mut app, false);
    assert_eq!(app.row_state_name(ROW), "reconnecting");
    assert!(!app.remote.user_disconnected.contains(&ROW));
}

/// 재시작을 흉내 내려고 App 을 만들기 전에 저장된 표지 파일을 쓴다.
fn write_saved_mark() {
    let path = crate::core::remote_force_detached::ForceDetachedRows::config_path()
        .expect("an isolated tasty home");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "[[row]]\nprofile = \"rv\"\nremote_workspace = 3\n").unwrap();
}

/// Given 강제 끊김 표지가 파일에 저장된 채 다시 시작한 App, When 첫 회차에 표지를 옮기기 전
/// (`poll_auto_attach` 보다 먼저 도는 `process_ipc`)에 그 행을 쓰는 요청이 오면, Then 연결을 시작하지 않고
/// 원격 Tasty 가 끊었다는 server_detached 로 거절하며 저장된 표지도 남는다.
#[test]
fn a_saved_mark_refuses_a_row_request_before_the_first_poll_after_a_restart() {
    alone!("a_saved_mark_refuses_a_row_request_before_the_first_poll_after_a_restart");
    write_saved_mark();
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    assert!(force_detach_marked(&app), "the mark is read from the file");
    assert!(!app.remote.user_disconnected.contains(&ROW));

    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "terminal.spawn", "params": {"workspace": ROW},
    }))
    .unwrap();
    let decision = app.remote_row_use(&request);
    assert!(
        matches!(decision, RowUse::Refuse(ref refusal) if refusal.reason == "server_detached"),
        "{decision:?}"
    );
    assert!(!app.remote.active.contains(&ROW), "no connection starts");
    assert!(force_detach_marked(&app));
}

/// Given 강제 끊김 표지가 파일에 저장된 채 다시 시작한 App, When 첫 회차에 같은 프로필·원격 workspace 로
/// `remote.attach` 가 오면, Then 그 행에 합류하지 않고 server_detached 로 거절하며 표지도 남는다.
#[test]
fn a_saved_mark_refuses_a_remote_attach_to_the_same_target_after_a_restart() {
    alone!("a_saved_mark_refuses_a_remote_attach_to_the_same_target_after_a_restart");
    write_saved_mark();
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "remote.attach",
        "params": {"profile": "rv", "remote_workspace": 3},
    }))
    .unwrap();
    let cmd = crate::ipc::server::IpcCommand::new(request, tx);
    let row = app
        .saved_row_for_binding(&binding())
        .expect("remote.attach matches the saved row");
    app.attach_to_saved_row(&cmd, &crate::ipc::caller::CallerContext::local(), row, 3);
    let response = serde_json::to_value(rx.try_recv().expect("an immediate response")).unwrap();
    assert_eq!(
        response["error"]["data"]["reason"], "server_detached",
        "{response}"
    );
    assert!(!app.remote.active.contains(&ROW), "no connection starts");
    assert!(force_detach_marked(&app));
}

/// S11 재시작: Given 강제 끊김 표지가 파일에 저장된 채 다시 시작한 App 에 같은 대상의 행 A·B 가 복원됐다,
/// When 첫 poll 전에 A 를 명시 연결하면(저장 표지가 지워진다), Then A 는 풀리고 B 는 기동이 건 보류로 계속
/// 막힌다. 기동 보류 초기화가 없으면 저장 표지와 함께 B 의 차단도 사라진다.
#[test]
fn a_restored_row_stays_held_after_another_row_connects_before_the_first_poll() {
    alone!("a_restored_row_stays_held_after_another_row_connects_before_the_first_poll");
    write_saved_mark();
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    const ROW_B: u32 = 9_200;
    let mut row_b = crate::model::Workspace::new_with_terminal_marker(
        ROW_B,
        "remote b".to_string(),
        9_201,
        9_202,
        9_203,
    );
    row_b.mirror = true;
    row_b.remote_row = Some(binding());
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(row_b);
    assert!(app.row_blocked(ROW_B));

    app.connect_saved_row(ROW, true);

    assert!(
        !force_detach_marked(&app),
        "the explicit connect erased the mark"
    );
    assert!(!app.row_blocked(ROW), "A is released");
    assert!(
        app.row_blocked(ROW_B),
        "B stays held for the rest of the run"
    );
    app.maybe_connect_visible_row(Some(ROW_B), None);
    assert!(
        !app.remote.active.contains(&ROW_B),
        "B does not connect by itself"
    );
}

/// 행의 창을 park 한다. 시험 장치의 창에는 화면(MainView)이 없어 창 쪽 정리는 workspace 를 찾지 못한다.
/// parked engine 은 같은 정리 함수가 화면 없이 workspace 를 지운다.
fn park_row_window(app: &mut App) {
    let (state, _) = crate::state::tests::test_state();
    app.engines
        .park(winit::window::WindowId::from(u64::MAX - 2), state)
        .expect("the row's window is parked");
}

/// 강제로 끊겨 표지가 저장된 행을 이쪽에서 닫으면 행과 함께 저장된 표지도 지운다.
fn close_locally_and_check_the_mark(phase: Option<SessionState>) {
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, phase);
    if phase.is_some() {
        end_row_connection(&mut app, true);
    } else {
        app.mark_force_detached_row(ROW);
    }
    assert!(force_detach_marked(&app));
    park_row_window(&mut app);

    app.apply_saved_row_action(ROW, crate::intent::SavedRowAction::CloseLocally);
    assert!(app.saved_row_binding(ROW).is_none(), "the row is gone");
    assert!(
        !force_detach_marked(&app),
        "the saved mark goes with the row"
    );
}

/// Given 강제로 끊겨 세션이 남은 저장 행, When 이쪽에서 닫는다(정리 경로), Then 저장된 표지도 지운다.
#[test]
fn closing_a_force_detached_row_with_a_session_forgets_its_saved_mark() {
    alone!("closing_a_force_detached_row_with_a_session_forgets_its_saved_mark");
    close_locally_and_check_the_mark(Some(SessionState::Connected));
}

/// Given 세션 없이 표지만 저장된 행, When 이쪽에서 닫는다(`remove_unattached_row`), Then 저장된 표지도 지운다.
#[test]
fn closing_an_unattached_force_detached_row_forgets_its_saved_mark() {
    alone!("closing_an_unattached_force_detached_row_forgets_its_saved_mark");
    close_locally_and_check_the_mark(None);
}

/// Given 같은 연결 대상의 저장 행 둘 — 행 A 는 일반 단절로 재연결 구간, 행 B 는 강제로 끊겨 표지가 저장됨,
/// When 자동 재연결이 돈다, Then A 도 서버 점유를 다시 잡지 않고 시도 없이 끊긴 행으로 멈춘다.
#[test]
fn a_reconnecting_row_stops_when_its_target_is_force_detached_through_another_row() {
    alone!("a_reconnecting_row_stops_when_its_target_is_force_detached_through_another_row");
    const ROW_B: u32 = 9_200;
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Reconnecting));
    let mut row_b = crate::model::Workspace::new_with_terminal_marker(
        ROW_B,
        "remote b".to_string(),
        9_201,
        9_202,
        9_203,
    );
    row_b.mirror = true;
    row_b.remote_row = Some(binding());
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(row_b);
    app.mark_force_detached_row(ROW_B);
    assert!(force_detach_marked(&app));
    assert_eq!(app.row_state_name(ROW), "reconnecting");
    // 재연결 구간의 행은 백오프 슬롯을 갖는다. 멈춘 행의 슬롯은 다음 시도를 예약하지 않아야 한다.
    app.remote
        .reconnect
        .insert(ROW, tasty_remote::outbound::ReconnectSlot::new());

    app.maybe_trigger_reconnect(Some(ROW), None);
    assert_eq!(
        app.remote.reconnect.get(&ROW).map(|slot| slot.given_up),
        Some(true),
        "the backoff slot ends as given up"
    );
    assert!(
        !app.remote.active.contains(&ROW),
        "no reconnect attempt for a force-detached target"
    );
    assert_eq!(app.row_state_name(ROW), "disconnected");
    assert!(
        force_detach_marked(&app),
        "the mark stays until an explicit connect"
    );
}

/// 행 `row` 를 실은 engine 에 행 상태를 싣고, 연결 팝업이 읽는 그대로 그 행의 팝업 종류를 고른다.
/// 이유 안내는 창 상태에 있어 여기서는 없다고 본다.
fn popup_kind_of(app: &mut App, row: u32) -> tasty_ui_widgets::RemoteRowPopupKind {
    app.publish_row_states();
    let engine = app.saved_remote_row_engine(row).expect("the row engine");
    let session = app.engines.get(engine).expect("the row engine");
    let read = session.read();
    crate::adapters::ui::popup::kinds::remote_row::popup_kind(
        read.remote_row_state(row),
        read.remote_row_view(row),
        false,
    )
}

/// Given 연결된 저장 행을 쓰는 요청이 보류돼 있다, When 원격 Tasty 가 그 행을 강제로 끊으면, Then 보류한
/// 요청은 `-32000` 과 `data.reason = "server_detached"` 로 끝나고 메시지는 원격이 끊었음과 다시 붙는
/// 방법(`remote.connect`)을 말한다.
#[test]
fn a_held_request_ends_with_server_detached_when_the_row_is_force_detached() {
    alone!("a_held_request_ends_with_server_detached_when_the_row_is_force_detached");
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request: JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 9, "method": "terminal.spawn", "params": {"workspace": ROW},
    }))
    .unwrap();
    let held = Gated::Ipc {
        cmd: crate::ipc::server::IpcCommand::new(request, tx),
        progress: Default::default(),
    };
    app.hold_for_remote_row(held, RowUse::Wait(ROW));

    end_row_connection(&mut app, true);
    app.advance_row_waits();
    let answered =
        serde_json::to_value(rx.try_recv().expect("the held request is answered")).unwrap();
    assert_eq!(answered["error"]["code"], -32000, "{answered}");
    assert_eq!(
        answered["error"]["data"]["reason"], "server_detached",
        "{answered}"
    );
    let message = answered["error"]["message"].as_str().unwrap();
    assert!(message.contains("remote Tasty"), "{message}");
    assert!(
        message.contains(&format!("tasty remote connect --workspace {ROW}")),
        "{message}"
    );
}

/// 행 `row` 를 쓰는 요청의 판정이 거절이면 그 사유.
fn refusal_reason(app: &App, row: u32) -> Option<String> {
    match decide(app.row_facts(row)) {
        RowUse::Refuse(refusal) => Some(refusal.reason),
        _ => None,
    }
}

/// 같은 연결 대상의 두 번째 저장 행을 행 engine 에 더한다. 세션은 없다.
fn push_sibling_row(app: &mut App, id: u32) {
    let mut row = crate::model::Workspace::new_with_terminal_marker(
        id,
        "remote b".to_string(),
        id + 1,
        id + 2,
        id + 3,
    );
    row.mirror = true;
    row.remote_row = Some(binding());
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(row);
}

/// Given 연결된 저장 행 A 와 같은 원격 workspace 의 행 B, When 원격 Tasty 가 A 를 강제로 끊으면,
/// Then A 의 팝업은 원격 끊음, B 는 보류이고 둘 다 막힌다. When A 가 원격 끊음인 동안 A 를 명시적으로
/// 연결하면, Then 연결 직전에 있던 A 의 원격 끊음 표지가 지워지고 A 는 풀리며 B 는 보류로 남는다.
#[test]
fn a_force_detached_row_says_the_remote_disconnected_it_and_its_sibling_is_held() {
    alone!("a_force_detached_row_says_the_remote_disconnected_it_and_its_sibling_is_held");
    use tasty_ui_widgets::RemoteRowPopupKind as K;
    const ROW_B: u32 = 9_200;
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));
    push_sibling_row(&mut app, ROW_B);

    end_row_connection(&mut app, true);
    assert_eq!(app.row_state_name(ROW), "disconnected");
    assert_eq!(popup_kind_of(&mut app, ROW), K::Server);
    assert_eq!(popup_kind_of(&mut app, ROW_B), K::Held);
    assert!(app.row_blocked(ROW) && app.row_blocked(ROW_B));
    // 끊긴 행과 보류된 행 모두 원격 Tasty 가 끊었다는 사유로 거절한다.
    assert_eq!(
        refusal_reason(&app, ROW).as_deref(),
        Some("server_detached")
    );
    assert_eq!(
        refusal_reason(&app, ROW_B).as_deref(),
        Some("server_detached")
    );

    assert!(
        app.remote.force_detached.contains(&ROW),
        "the remote disconnect mark is there before the connect"
    );
    app.connect_saved_row(ROW, true);
    assert!(
        !app.remote.force_detached.contains(&ROW),
        "the explicit connect clears the remote disconnect mark"
    );
    assert!(!app.row_blocked(ROW));
    assert_eq!(popup_kind_of(&mut app, ROW_B), K::Held);
}

/// Given 원격 Tasty 가 강제로 끊어 원격 끊음으로 보이는 행, When 사용자가 그 행을 직접 끊으면, Then 팝업은
/// 사용자 끊음이 되고 행은 계속 막힌다.
#[test]
fn the_user_s_own_disconnect_turns_a_remote_disconnect_into_the_user_copy() {
    alone!("the_user_s_own_disconnect_turns_a_remote_disconnect_into_the_user_copy");
    use tasty_ui_widgets::RemoteRowPopupKind as K;
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));

    end_row_connection(&mut app, true);
    assert_eq!(popup_kind_of(&mut app, ROW), K::Server);

    assert_eq!(
        refusal_reason(&app, ROW).as_deref(),
        Some("server_detached")
    );
    assert_already_disconnected(&disconnect(&mut app, ROW), "disconnected");
    assert_eq!(popup_kind_of(&mut app, ROW), K::User);
    assert_eq!(
        refusal_reason(&app, ROW).as_deref(),
        Some("user_disconnected"),
        "the last cause wins"
    );
    assert!(
        app.row_blocked(ROW),
        "the user's own disconnect still holds it"
    );
}

/// Given 마지막 화면이 남은 채 사용자가 먼저 끊은 행 B, When 같은 원격 workspace 의 행 A 가 강제로
/// 끊기면, Then B 는 여전히 사용자 끊음이고 A 만 원격 끊음이다.
#[test]
fn a_row_the_user_disconnected_keeps_the_user_copy_when_a_sibling_is_force_detached() {
    alone!("a_row_the_user_disconnected_keeps_the_user_copy_when_a_sibling_is_force_detached");
    use crate::app::attach::auto_attach::force_detach_result_tests::{
        ROW_B, push_other_row_session_unflagged,
    };
    use tasty_ui_widgets::RemoteRowPopupKind as K;
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, Some(SessionState::Connected));
    push_other_row_session_unflagged(&mut app, SessionState::Disconnected);
    assert_eq!(
        disconnect(&mut app, ROW_B)["result"]["already_disconnected"],
        true
    );
    assert!(app.remote.user_disconnected.contains(&ROW_B));

    end_row_connection(&mut app, true);
    assert_eq!(popup_kind_of(&mut app, ROW), K::Server);
    assert_eq!(popup_kind_of(&mut app, ROW_B), K::User);
    assert_eq!(
        refusal_reason(&app, ROW_B).as_deref(),
        Some("user_disconnected")
    );
}

/// Given 강제 끊김 표지가 저장된 채 다시 시작한 App(실행 중 표지 없음), When 행이 보이면, Then 갈래
/// 표지가 없어 그 행은 보류(Not connected + held_body)로 보이고 막힘은 지금과 같다.
#[test]
fn after_a_restart_a_force_detached_row_shows_the_held_copy() {
    alone!("after_a_restart_a_force_detached_row_shows_the_held_copy");
    use tasty_ui_widgets::RemoteRowPopupKind as K;
    let event_loop = event_loop();
    let mut app = saved_row_app(&event_loop, None);
    app.services
        .registries
        .remote_force_detached
        .update(|marks| marks.insert(binding()));
    app.hold_marked_targets();
    app.maybe_connect_visible_row(Some(ROW), None);
    assert!(app.row_blocked(ROW));
    assert!(!app.remote.active.contains(&ROW));
    assert_eq!(popup_kind_of(&mut app, ROW), K::Held);
}

/// 원격 workspace 가 다른 행인 정상 단절 행. 세션은 끊긴 단계다.
const PLAIN_ROW: u32 = 9_300;

/// 다른 곳에서 닫힌 행 `ROW`(형상 유무는 `with_shape`)와 정상 단절 행 `PLAIN_ROW` 를 둔다. `ROW` 의
/// 세션이 있으면 그 연결로 나간 프레임을 돌려준다.
fn closed_and_plain_rows(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    with_shape: bool,
) -> (
    App,
    Option<std::sync::mpsc::Receiver<tasty_remote::connection::QueuedFrame>>,
) {
    let mut app = saved_row_app(event_loop, None);
    let mut plain = crate::model::Workspace::new_with_terminal_marker(
        PLAIN_ROW,
        "remote plain".to_string(),
        PLAIN_ROW + 1,
        PLAIN_ROW + 2,
        PLAIN_ROW + 3,
    );
    plain.mirror = true;
    plain.remote_row = Some(crate::model::RemoteBinding {
        profile: binding().profile,
        remote_workspace: 4,
    });
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(plain);
    let mut session =
        crate::app::attach::attach_client::tests::test_session(PLAIN_ROW, HashMap::new());
    session.state.saved_row = Some(PLAIN_ROW);
    session.state.remote_workspace = 4;
    session.state.phase = SessionState::Disconnected;
    app.remote.sessions.push(session);
    let frames = with_shape.then(|| {
        let (mut session, frames) =
            crate::app::attach::attach_client::tests::test_session_with_frames(ROW, HashMap::new());
        session.state.saved_row = Some(ROW);
        session.state.remote_workspace = binding().remote_workspace;
        session.state.phase = SessionState::Disconnected;
        app.remote.sessions.push(session);
        frames
    });
    app.remote.refusals.note(
        ROW,
        tasty_remote::refusal::RowNoticeKind::RemoteWorkspaceMissing,
        &binding(),
    );
    (app, frames)
}

/// 저장 행을 지우는 journal 요청을 들인 행 ID. 재시작 뒤 복원하지 않을 행이다.
fn removed_saved_rows(app: &App) -> Vec<u64> {
    app.journal
        .pending_requests()
        .into_iter()
        .filter(|(method, params)| method == "intent.remote-row" && params["remove"] == true)
        .filter_map(|(_, params)| params["id"].as_u64())
        .collect()
}

/// 다른 곳에서 닫힌 행의 연결 팝업을 누른 것처럼 팝업이 고른 동작을 그 행 ID 로 보낸다.
fn press_popup_button(app: &mut App, row: u32) -> crate::intent::SavedRowAction {
    let action = crate::adapters::ui::popup::kinds::remote_row::remote_row_popup_action(
        popup_kind_of(app, row),
    );
    assert!(app.take_saved_row_intent(&crate::intent::Intent::SavedRow {
        workspace_id: row,
        action,
    }));
    action
}

/// Given 다른 곳에서 닫힌 행(형상 있음·없음)과 정상 단절 행, When 닫힌 행의 연결 팝업 버튼을 누르면,
/// Then 그 행만 이 Tasty 에서 없어지고 저장 항목도 지운다. 새 연결과 원격 닫기는 보내지 않는다.
/// 정상 단절 행은 남고, 그 팝업의 같은 버튼은 연결이다.
fn closing_a_closed_row_from_its_popup(with_shape: bool) {
    use crate::intent::SavedRowAction as A;
    use tasty_ui_widgets::RemoteRowPopupKind as K;
    let event_loop = event_loop();
    let (mut app, frames) = closed_and_plain_rows(&event_loop, with_shape);
    assert_eq!(popup_kind_of(&mut app, ROW), K::Closed);
    let plain_kind = popup_kind_of(&mut app, PLAIN_ROW);
    assert_ne!(plain_kind, K::Closed);
    assert_eq!(
        crate::adapters::ui::popup::kinds::remote_row::remote_row_popup_action(plain_kind),
        A::Connect,
        "the same button of a plainly disconnected row connects"
    );
    park_row_window(&mut app);

    assert_eq!(press_popup_button(&mut app, ROW), A::CloseLocally);
    assert!(
        app.saved_row_binding(ROW).is_none(),
        "the pressed row is gone"
    );
    assert!(
        app.saved_row_binding(PLAIN_ROW).is_some(),
        "the other row stays"
    );
    assert!(
        app.remote
            .sessions
            .iter()
            .all(|session| session.state.local_workspace != ROW)
    );
    assert_eq!(
        app.remote.sessions.len(),
        1,
        "the plain row keeps its session"
    );
    assert_eq!(removed_saved_rows(&app), [u64::from(ROW)]);
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    assert!(!app.remote.active.contains(&ROW));
    assert!(!app.remote.active.contains(&PLAIN_ROW));
    if let Some(frames) = frames {
        let structural = frames
            .try_iter()
            .filter_map(|queued| {
                serde_json::from_slice::<tasty_ipc::stream::StreamControl>(&queued.frame.payload)
                    .ok()
            })
            .filter(|control| {
                matches!(
                    control,
                    tasty_ipc::stream::StreamControl::StructuralOp { .. }
                )
            })
            .count();
        assert_eq!(structural, 0, "no server close is sent");
    }
}

#[test]
fn a_closed_row_with_its_shape_closes_locally_from_its_popup() {
    alone!("a_closed_row_with_its_shape_closes_locally_from_its_popup");
    closing_a_closed_row_from_its_popup(true);
}

#[test]
fn a_closed_row_without_a_shape_closes_locally_from_its_popup() {
    alone!("a_closed_row_without_a_shape_closes_locally_from_its_popup");
    closing_a_closed_row_from_its_popup(false);
}

//! handshake 의 자기 자신 거절이 요청이 받은 시도 번호와 실제 경로로 남는지 실제 `App` 으로 잰다. 새 프로세스에서 혼자 돈다.

use super::attach_peer::serve_self_in_home;
use super::force_detach_result_tests::reconnecting_app;
use super::test_rig::{ROW, binding, event_loop};
use std::time::{Duration, Instant};
use tasty_remote::outbound::AutoAttachOutcome;
use tasty_remote::refusal::AttachRefusal;
use tasty_remote::transport::AttachEndpoint;
use tasty_utils::test_wait::holds_by;

/// Given 해석 시도의 결과로 연결 큐가 자기 시도 번호를 따로 발급한 연결, When 상대가 handshake 에서 이
/// 인스턴스 자신으로 판정되면, Then `remote.refusals` 의 기록은 큐의 번호가 아니라 해석 시도의 번호이고,
/// 포트·경로는 큐에 넣은 끝점의 것(직접 포트, SSH 아님)이다.
/// 시험 장치에는 View 가 없어 첫 연결 대상은 낡은 것이 되므로 재연결 대상으로 잰다.
#[test]
fn a_self_refusal_keeps_the_attempt_the_request_was_answered_with() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_self_refusal_keeps_the_attempt_the_request_was_answered_with",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    let resolve = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .expect("an attempt");
    let answered = resolve.id();
    let mut target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .expect("a reconnect target");
    target.remote_workspace = Some(binding().remote_workspace);
    assert!(app.mirror_install_target_is_current(&target));
    app.state
        .mirror_attempts
        .register_endpoint(resolve.clone(), target);
    app.remote.active.insert(ROW);
    let home = crate::test_support::TastyHomeGuard::new();
    let (address, _peer) = serve_self_in_home(&home);
    app.remote
        .tx
        .send(AutoAttachOutcome {
            attempt: resolve,
            row: Some(ROW),
            remote_ws: binding().remote_workspace,
            result: Ok(AttachEndpoint::direct(address.port, Some(&address.record))),
            is_reconnect: true,
        })
        .unwrap();
    app.drain_auto_attach_results();
    let connections = app.state.mirror_attempts.connection_snapshot();
    assert_eq!(connections.len(), 1, "the endpoint queued one connection");
    let queued = app
        .remote
        .connection_attempt(connections[0].0)
        .expect("the queued connection has an attempt");
    assert_ne!(queued, answered, "the queue issues its own attempt number");
    let until = Instant::now() + Duration::from_secs(10);
    assert!(
        holds_by(until, || {
            app.remote.collect_connections();
            app.run_install_stage();
            app.remote.refusals.recent().next().is_some()
        }),
        "the self refusal was never recorded"
    );
    let recorded: Vec<_> = app.remote.refusals.recent().cloned().collect();
    assert_eq!(
        recorded,
        vec![AttachRefusal {
            attempt: answered,
            row_workspace: Some(ROW),
            remote_workspace: binding().remote_workspace,
            port: address.port,
            via_ssh: false,
            reconnect: true,
        }]
    );
}

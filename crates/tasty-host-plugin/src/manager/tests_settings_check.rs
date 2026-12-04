//! 저장 전 설정 검사: 응답 해석, batch 하나의 30초 절대 기한, 기한 뒤·다른 프로세스의 응답,
//! 연결 시각 판정, 띄우지 못한 대상, 기동 대기.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_plugin_protocol::settings_check::SettingsCheckSource;
use tasty_settings::PluginSettingValue;
use tasty_terminal::waker_factory::NoopWakerFactory;

use super::{
    FailureKind, PendingRequest, PendingRequestKind, PluginManager, SETTINGS_CHECK_TIMEOUT,
    SettingsCheckOutcome, SettingsCheckReport, SettingsCheckTarget, SettingsCheckTicket,
};
use crate::process::{PluginProcess, RequestTap};
use crate::protocol::PluginResponse;
use crate::test_support::HomeEnvGuard;
use tasty_plugin_manifest::PluginPackage;

const A: &str = "com.example.alpha";
const B: &str = "com.example.beta";
const PLAIN: &str = "com.example.plain";

/// `check`가 있으면 그 namespace 로 검사를 선언한다. 검증을 거치지 않으므로 남의 namespace 도 적을 수 있다.
fn package(id: &str, prefix: &str, check: Option<&str>) -> PluginPackage {
    let decl = check.map_or(String::new(), |ns| {
        format!("[contributes.settings_check]\nnamespace = \"{ns}\"\n")
    });
    let manifest = toml::from_str(&format!(
        r#"manifest_version = 1
id = "{id}"
name = "Check"
version = "0.1.0"
api_version = "1"
[entry]
type = "process"
command = "must-not-start"
[[contributes.ipc_namespace]]
prefix = "{prefix}"
{decl}"#
    ))
    .expect("fixture manifest");
    PluginPackage {
        dir: std::path::PathBuf::from(format!("/nonexistent/{prefix}")),
        manifest,
    }
}

fn manager() -> PluginManager {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.set_packages_for_tests(vec![
        package(A, "alpha", Some("alpha")),
        package(B, "beta", Some("beta")),
        package(PLAIN, "plain", None),
    ]);
    mgr
}

fn attach(mgr: &mut PluginManager, id: &str) -> RequestTap {
    let (process, tap) = PluginProcess::stub_with_request_rx(id);
    mgr.processes.insert(id.to_string(), process);
    tap
}

fn binding(mgr: &PluginManager, id: &str) -> Weak<()> {
    mgr.processes[id].reply_binding()
}

fn text(v: &str) -> PluginSettingValue {
    PluginSettingValue::Text(v.to_string())
}

fn candidate(id: &str) -> SettingsCheckTarget {
    SettingsCheckTarget {
        plugin_id: id.to_string(),
        values: [("mode".to_string(), text("fast"))].into(),
        current: [
            ("mode".to_string(), text("slow")),
            ("path".to_string(), text("/bin")),
        ]
        .into(),
        source: SettingsCheckSource::Candidate,
    }
}

/// stub 이 받은 검사 요청 하나. (host req id, ipc.invoke params)
fn sent(tap: &RequestTap) -> (u64, Value) {
    let req = tap.try_recv().expect("a settings check was sent");
    assert_eq!(req.method, "ipc.invoke");
    (req.id, req.params)
}

fn answer(mgr: &mut PluginManager, id: &str, req: u64, result: Value, now: Instant) {
    let from = binding(mgr, id);
    reply(mgr, id, &from, req, Some(result), None, now);
}

fn reply(
    mgr: &mut PluginManager,
    id: &str,
    from: &Weak<()>,
    req: u64,
    result: Option<Value>,
    error: Option<&str>,
    now: Instant,
) {
    mgr.handle_plugin_response_from(
        id,
        from,
        PluginResponse {
            id: req,
            result,
            error: error.map(str::to_string),
            error_code: None,
        },
        now,
    );
}

fn report(ticket: &SettingsCheckTicket) -> SettingsCheckReport {
    ticket.try_recv().expect("the batch has its result")
}

fn outcomes(ticket: &SettingsCheckTicket) -> Vec<(String, SettingsCheckOutcome)> {
    report(ticket)
        .results
        .into_iter()
        .map(|r| (r.plugin_id, r.outcome))
        .collect()
}

fn only_outcome(ticket: &SettingsCheckTicket) -> SettingsCheckOutcome {
    let mut all = outcomes(ticket);
    assert_eq!(all.len(), 1);
    all.remove(0).1
}

fn is_not_started(o: &SettingsCheckOutcome) -> bool {
    matches!(o, SettingsCheckOutcome::NotStarted { .. })
}

fn is_failed(o: &SettingsCheckOutcome) -> bool {
    matches!(o, SettingsCheckOutcome::Failed { .. })
}

#[test]
fn request_carries_the_values_and_answers_decide_pass_and_reject() {
    let mut mgr = manager();
    let tap_a = attach(&mut mgr, A);
    let tap_b = attach(&mut mgr, B);
    let t0 = Instant::now();
    let ticket = mgr.begin_settings_check(vec![candidate(A), candidate(B)], "ko", t0);

    let (req_a, params) = sent(&tap_a);
    assert_eq!(params["method"], "alpha.settings_check");
    assert_eq!(params["caller_plugin_id"], Value::Null);
    assert_eq!(
        params["params"],
        json!({
            "values": {"mode": "fast"},
            "current": {"mode": "slow", "path": "/bin"},
            "changed": ["mode", "path"],
            "source": "candidate",
            "locale": "ko",
        })
    );
    let (req_b, _) = sent(&tap_b);

    answer(&mut mgr, A, req_a, json!({"ok": true}), t0);
    assert!(ticket.try_recv().is_none(), "B has not answered yet");
    answer(
        &mut mgr,
        B,
        req_b,
        json!({"ok": false, "reason": "beta needs a path"}),
        t0,
    );
    let report = report(&ticket);
    assert_eq!(report.batch, ticket.batch());
    assert_eq!(report.results[0].plugin_id, A);
    assert_eq!(report.results[0].values, candidate(A).values);
    assert_eq!(report.results[0].current, candidate(A).current);
    assert!(report.results[0].outcome.is_passed());
    assert_eq!(
        report.results[1].outcome,
        SettingsCheckOutcome::Rejected {
            reason: "beta needs a path".into(),
            items: vec![],
        }
    );
    assert!(mgr.settings_check_deadline().is_none());
}

#[test]
fn an_answer_that_is_not_a_verdict_fails_the_check() {
    let mut mgr = manager();
    let tap = attach(&mut mgr, A);
    let t0 = Instant::now();
    let malformed = [
        json!({}),
        json!({"ok": "true"}),
        json!({"ok": false}),
        json!("yes"),
    ];
    for result in malformed {
        let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
        let (req, _) = sent(&tap);
        answer(&mut mgr, A, req, result.clone(), t0);
        assert!(is_failed(&only_outcome(&ticket)), "{result}");
    }
    // 메서드가 없다는 JSON-RPC 오류와 result 없는 응답도 통과가 아니다.
    for error in [Some("method 'alpha.settings_check' not found"), None] {
        let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
        let (req, _) = sent(&tap);
        let from = binding(&mgr, A);
        reply(&mut mgr, A, &from, req, None, error, t0);
        assert!(is_failed(&only_outcome(&ticket)));
    }
}

#[test]
fn stored_values_are_read_with_the_same_verdicts() {
    let mut mgr = manager();
    let tap = attach(&mut mgr, A);
    let t0 = Instant::now();
    let stored = SettingsCheckTarget {
        current: candidate(A).values,
        source: SettingsCheckSource::Stored,
        ..candidate(A)
    };
    let ticket = mgr.begin_settings_check(vec![stored.clone()], "en", t0);
    let (req, params) = sent(&tap);
    assert_eq!(params["params"]["source"], "stored");
    assert_eq!(params["params"]["changed"], json!([]));
    answer(
        &mut mgr,
        A,
        req,
        json!({"ok": false, "reason": "the saved mode is unknown"}),
        t0,
    );
    assert_eq!(
        only_outcome(&ticket),
        SettingsCheckOutcome::Rejected {
            reason: "the saved mode is unknown".into(),
            items: vec![],
        }
    );
    let ticket = mgr.begin_settings_check(vec![stored], "en", t0);
    let (req, _) = sent(&tap);
    answer(&mut mgr, A, req, json!({"ok": true}), t0);
    assert!(only_outcome(&ticket).is_passed());
}

#[test]
fn a_silent_plugin_times_out_at_the_deadline_and_not_before() {
    let mut mgr = manager();
    let tap = attach(&mut mgr, A);
    let t0 = Instant::now();
    let deadline = t0 + SETTINGS_CHECK_TIMEOUT;
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    let (req, _) = sent(&tap);
    // 입력이 없어도 호스트가 기한에 깨어난다.
    assert!(mgr.next_deadline().is_some_and(|d| d <= deadline));

    mgr.pump(deadline - Duration::from_millis(1));
    assert!(ticket.try_recv().is_none());
    assert!(mgr.pending_requests.contains_key(&req));

    mgr.pump(deadline);
    assert_eq!(only_outcome(&ticket), SettingsCheckOutcome::TimedOut);
    assert!(!mgr.pending_requests.contains_key(&req));
    // 30초 취소는 정상 결과라 재시작 사유로 세지 않는다.
    assert!(mgr.namespace_expiries.is_empty());
    assert!(mgr.settings_check_deadline().is_none());
}

#[test]
fn an_answer_handled_at_or_after_the_deadline_does_not_pass() {
    let mut mgr = manager();
    let tap = attach(&mut mgr, A);
    let t0 = Instant::now();
    let deadline = t0 + SETTINGS_CHECK_TIMEOUT;
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    let (req, _) = sent(&tap);
    answer(&mut mgr, A, req, json!({"ok": true}), deadline);
    assert_eq!(only_outcome(&ticket), SettingsCheckOutcome::TimedOut);
    // 결과가 나간 뒤 같은 요청의 응답이 다시 와도 아무것도 바뀌지 않는다.
    answer(&mut mgr, A, req, json!({"ok": true}), t0);
    assert!(ticket.try_recv().is_none());
}

#[test]
fn one_silent_plugin_ends_the_whole_batch_at_one_deadline() {
    let mut mgr = manager();
    let tap_a = attach(&mut mgr, A);
    let _tap_b = attach(&mut mgr, B);
    let t0 = Instant::now();
    let ticket = mgr.begin_settings_check(vec![candidate(A), candidate(B)], "en", t0);
    let (req_a, _) = sent(&tap_a);
    answer(
        &mut mgr,
        A,
        req_a,
        json!({"ok": true}),
        t0 + Duration::from_secs(20),
    );
    mgr.expire_settings_checks(t0 + SETTINGS_CHECK_TIMEOUT - Duration::from_millis(1));
    assert!(ticket.try_recv().is_none());
    mgr.expire_settings_checks(t0 + SETTINGS_CHECK_TIMEOUT);
    let all = outcomes(&ticket);
    assert!(all[0].1.is_passed());
    assert_eq!(all[1].1, SettingsCheckOutcome::TimedOut);
}

#[test]
fn a_plugin_that_never_connects_is_not_started_and_its_wait_is_not_extended() {
    let mut mgr = manager();
    let _tap = attach(&mut mgr, A);
    mgr.processes
        .get_mut(A)
        .expect("stub")
        .mark_connecting_for_test();
    let t0 = Instant::now();
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    mgr.pump(t0 + SETTINGS_CHECK_TIMEOUT);
    assert!(is_not_started(&only_outcome(&ticket)));
}

#[test]
fn the_real_connection_time_decides_between_not_started_and_timed_out() {
    let t0 = Instant::now();
    let deadline = t0 + SETTINGS_CHECK_TIMEOUT;
    // 기한 뒤에 연결했다: 기한 뒤 pump 가 그 연결을 먼저 거둬도 연결되지 않은 것이다.
    let mut mgr = manager();
    let _tap = attach(&mut mgr, A);
    let process = mgr.processes.get_mut(A).expect("stub");
    process.mark_connecting_for_test();
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    mgr.processes[A].settle_connected_for_test(deadline + Duration::from_secs(1));
    mgr.pump(deadline + Duration::from_secs(1));
    assert!(mgr.processes[A].connected_at().is_some());
    assert!(is_not_started(&only_outcome(&ticket)));

    // 기한 전에 연결했지만 매니저가 아직 거두지 않았다: 연결된 것으로 보고 TimedOut.
    let mut mgr = manager();
    let _tap = attach(&mut mgr, A);
    mgr.processes
        .get_mut(A)
        .expect("stub")
        .mark_connecting_for_test();
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    mgr.processes[A].settle_connected_for_test(t0 + Duration::from_secs(1));
    mgr.expire_settings_checks(deadline);
    assert!(mgr.processes[A].connected_at().is_none());
    assert_eq!(only_outcome(&ticket), SettingsCheckOutcome::TimedOut);
}

#[test]
fn an_answer_read_from_another_process_is_ignored_and_the_wait_stays() {
    let mut mgr = manager();
    let tap = attach(&mut mgr, A);
    let t0 = Instant::now();
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    let (req, _) = sent(&tap);
    let original = binding(&mgr, A);
    let other = PluginProcess::stub_for_test(A);
    let other_binding = other.reply_binding();
    reply(
        &mut mgr,
        A,
        &other_binding,
        req,
        Some(json!({"ok": true})),
        None,
        t0,
    );
    assert!(ticket.try_recv().is_none());
    assert!(mgr.pending_requests.contains_key(&req));
    reply(
        &mut mgr,
        A,
        &original,
        req,
        Some(json!({"ok": true})),
        None,
        t0,
    );
    assert!(only_outcome(&ticket).is_passed());
}

#[test]
fn only_a_plugin_that_declares_the_check_is_asked() {
    let mut mgr = manager();
    assert_eq!(
        mgr.settings_check_method(A).as_deref(),
        Some("alpha.settings_check")
    );
    assert_eq!(mgr.settings_check_method(PLAIN), None);
    assert_eq!(mgr.settings_check_method("com.example.missing"), None);
    let tap = attach(&mut mgr, PLAIN);
    let ticket = mgr.begin_settings_check(vec![candidate(PLAIN)], "en", Instant::now());
    assert!(is_failed(&only_outcome(&ticket)));
    assert!(tap.try_recv().is_err());
    let ticket =
        mgr.begin_settings_check(vec![candidate("com.example.missing")], "en", Instant::now());
    assert!(is_not_started(&only_outcome(&ticket)));
}

#[test]
fn a_check_method_owned_by_another_plugin_is_not_sent() {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.set_packages_for_tests(vec![
        package(A, "alpha", Some("beta")),
        package(B, "beta", Some("beta")),
    ]);
    let tap_a = attach(&mut mgr, A);
    let tap_b = attach(&mut mgr, B);
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", Instant::now());
    assert!(is_failed(&only_outcome(&ticket)));
    assert!(tap_a.try_recv().is_err());
    assert!(tap_b.try_recv().is_err());
}

#[test]
fn targets_that_cannot_start_end_at_once_and_leave_the_others_to_their_answers() {
    let _home = HomeEnvGuard::tasty_home();
    let mut mgr = manager();
    mgr.disable(A).expect("disable");
    mgr.auto_disabled.insert(PLAIN.to_string());
    mgr.set_packages_for_tests(vec![
        package(A, "alpha", Some("alpha")),
        package(B, "beta", Some("beta")),
        package(PLAIN, "plain", Some("plain")),
    ]);
    let tap_b = attach(&mut mgr, B);
    let t0 = Instant::now();
    let ticket =
        mgr.begin_settings_check(vec![candidate(A), candidate(B), candidate(PLAIN)], "en", t0);
    // 끈 A 는 검사 때문에 띄우려 했지만 실행 파일이 없어 켜지지 않았다. 자동 비활성은 띄우지 않는다.
    assert!(!mgr.processes.contains_key(A));
    assert!(!mgr.processes.contains_key(PLAIN));
    assert!(
        mgr.config.is_disabled(A),
        "the user's off switch is unchanged"
    );
    let (req, _) = sent(&tap_b);
    answer(&mut mgr, B, req, json!({"ok": true}), t0);
    let all = outcomes(&ticket);
    assert!(is_not_started(&all[0].1));
    assert!(all[1].1.is_passed());
    assert!(is_not_started(&all[2].1));
    assert!(mgr.settings_checks.temporary.is_empty());
}

#[test]
fn each_batch_gets_its_own_result_and_a_dropped_ticket_leaves_nothing_behind() {
    let mut mgr = manager();
    let tap = attach(&mut mgr, A);
    let t0 = Instant::now();
    let first = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    let second = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    let (req1, _) = sent(&tap);
    let (req2, _) = sent(&tap);
    answer(
        &mut mgr,
        A,
        req2,
        json!({"ok": false, "reason": "second"}),
        t0,
    );
    answer(&mut mgr, A, req1, json!({"ok": true}), t0);
    assert!(only_outcome(&first).is_passed());
    assert!(matches!(
        only_outcome(&second),
        SettingsCheckOutcome::Rejected { .. }
    ));

    let dropped = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    let (req, _) = sent(&tap);
    drop(dropped);
    answer(&mut mgr, A, req, json!({"ok": true}), t0);
    assert!(mgr.settings_check_deadline().is_none());
    assert!(!mgr.pending_requests.contains_key(&req));
}

#[test]
fn a_plugin_removed_before_answering_fails_or_was_never_started() {
    let mut mgr = manager();
    let _tap = attach(&mut mgr, A);
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", Instant::now());
    mgr.processes.remove(A);
    mgr.forget_plugin_runtime(A, "plugin disabled");
    assert!(is_failed(&only_outcome(&ticket)));

    let _tap = attach(&mut mgr, A);
    mgr.processes
        .get_mut(A)
        .expect("stub")
        .mark_connecting_for_test();
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", Instant::now());
    mgr.processes.remove(A);
    mgr.forget_plugin_runtime(A, "plugin did not connect");
    assert!(is_not_started(&only_outcome(&ticket)));
}

#[test]
fn expiring_without_a_pump_ends_only_the_settings_checks() {
    let mut mgr = manager();
    let _tap = attach(&mut mgr, A);
    let t0 = Instant::now();
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    mgr.pending_requests
        .insert(9_999, PendingRequest::now(A, PendingRequestKind::Other));
    assert_eq!(
        mgr.settings_check_deadline(),
        Some(t0 + SETTINGS_CHECK_TIMEOUT)
    );
    mgr.expire_settings_checks(t0 + SETTINGS_CHECK_TIMEOUT);
    assert_eq!(only_outcome(&ticket), SettingsCheckOutcome::TimedOut);
    assert!(mgr.pending_requests.contains_key(&9_999));
}

#[test]
fn a_held_answer_uses_the_binding_it_was_read_from_and_the_resuming_pump_time() {
    let t0 = Instant::now();
    let deadline = t0 + SETTINGS_CHECK_TIMEOUT;
    for (resume_at, passes) in [(t0 + Duration::from_secs(1), true), (deadline, false)] {
        let mut mgr = manager();
        let tap = attach(&mut mgr, A);
        let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
        let (req, _) = sent(&tap);
        let from = binding(&mgr, A);
        mgr.hold_response_for_test(A, from, ok_response(req));
        // 기한 판정은 아래 pump 보다 먼저 보류 응답을 처리하는 시각으로 한다.
        mgr.pump(resume_at);
        let outcome = only_outcome(&ticket);
        assert_eq!(outcome.is_passed(), passes, "{outcome:?}");
        if !passes {
            assert_eq!(outcome, SettingsCheckOutcome::TimedOut);
        }
    }
    // 보관한 binding 이 지금 프로세스와 다르면 채택하지 않는다.
    let mut mgr = manager();
    let tap = attach(&mut mgr, A);
    let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
    let (req, _) = sent(&tap);
    let stale = PluginProcess::stub_for_test(A).reply_binding();
    mgr.hold_response_for_test(A, stale, ok_response(req));
    mgr.pump(t0 + Duration::from_secs(1));
    assert!(ticket.try_recv().is_none());
    assert!(mgr.pending_requests.contains_key(&req));
}

fn ok_response(req: u64) -> PluginResponse {
    PluginResponse {
        id: req,
        result: Some(json!({"ok": true})),
        error: None,
        error_code: None,
    }
}

/// 이전 프로세스 회수를 기다리는 기동 세대 G 에 묶인 검사.
fn awaiting(mgr: &mut PluginManager) -> (u64, SettingsCheckTicket) {
    let generation = mgr.start_tracker.begin(A);
    let ticket =
        mgr.begin_awaiting_settings_check_for_test(candidate(A), generation, Instant::now());
    (generation, ticket)
}

#[test]
fn a_check_waiting_for_a_retired_start_is_sent_once_that_start_spawns() {
    let mut mgr = manager();
    let (generation, ticket) = awaiting(&mut mgr);
    mgr.pump(Instant::now());
    assert!(ticket.try_recv().is_none(), "still waiting for the start");

    mgr.start_tracker.spawned(A, generation);
    let tap = attach(&mut mgr, A);
    mgr.pump(Instant::now());
    let (req, _) = sent(&tap);
    answer(&mut mgr, A, req, json!({"ok": true}), Instant::now());
    assert!(only_outcome(&ticket).is_passed());
}

#[test]
fn a_waited_start_that_already_connected_is_still_its_process() {
    let mut mgr = manager();
    let (generation, ticket) = awaiting(&mut mgr);
    mgr.start_tracker.spawned(A, generation);
    mgr.start_tracker.connected(A);
    let tap = attach(&mut mgr, A);
    mgr.pump(Instant::now());
    let (req, _) = sent(&tap);
    answer(&mut mgr, A, req, json!({"ok": true}), Instant::now());
    assert!(only_outcome(&ticket).is_passed());

    // 연결까지 기록됐는데 프로세스가 없으면 보내기 전에 사라진 것이다.
    let mut mgr = manager();
    let (generation, ticket) = awaiting(&mut mgr);
    mgr.start_tracker.spawned(A, generation);
    mgr.start_tracker.connected(A);
    mgr.pump(Instant::now());
    assert!(is_failed(&only_outcome(&ticket)));
}

#[test]
fn a_waited_start_that_fails_or_is_replaced_ends_as_not_started() {
    let mut mgr = manager();
    let (_, ticket) = awaiting(&mut mgr);
    mgr.start_tracker.failed(
        A,
        FailureKind::SpawnFailed,
        "boom".into(),
        None,
        Instant::now(),
    );
    mgr.pump(Instant::now());
    assert!(is_not_started(&only_outcome(&ticket)));

    // 기다리던 세대가 끝나고 새 기동이 시작됐다: 새 세대의 프로세스에는 보내지 않는다.
    let mut mgr = manager();
    let (generation, ticket) = awaiting(&mut mgr);
    mgr.start_tracker.cancelled(A);
    let newer = mgr.start_tracker.begin(A);
    assert_ne!(newer, generation);
    mgr.start_tracker.spawned(A, newer);
    let tap = attach(&mut mgr, A);
    mgr.pump(Instant::now());
    assert!(is_not_started(&only_outcome(&ticket)));
    let methods: Vec<String> = std::iter::from_fn(|| tap.try_recv().ok())
        .map(|r| r.method)
        .collect();
    assert!(!methods.iter().any(|m| m == "ipc.invoke"), "{methods:?}");
}

#[cfg(unix)]
mod real_process {
    //! 실제 프로세스를 띄운다. 끝내 연결하지 않는 bash 스크립트를 쓴다.
    use super::*;
    use tasty_utils::test_wait::holds_by_every;

    const MANIFEST: &str = r#"manifest_version = 1
id = "com.example.alpha"
name = "Check"
version = "0.1.0"
api_version = "1"
[entry]
type = "process"
command = "entry.sh"
[[contributes.ipc_namespace]]
prefix = "alpha"
[contributes.settings_check]
namespace = "alpha"
"#;

    #[test]
    fn a_stopped_plugin_is_started_for_its_check_and_never_connecting_is_not_started() {
        let home = HomeEnvGuard::tasty_home();
        let dir = home.path().join("alpha");
        std::fs::create_dir_all(&dir).expect("plugin dir");
        tasty_test_support::write_executable(&dir.join("entry.sh"), "#!/bin/bash\nexec sleep 30\n")
            .expect("entry");
        let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
        mgr.set_packages_for_tests(vec![PluginPackage {
            dir,
            manifest: toml::from_str(MANIFEST).expect("manifest"),
        }]);
        mgr.ensure_listener();
        mgr.listener
            .as_mut()
            .expect("listener binds")
            .set_handshake_timeout(Duration::from_millis(200));

        let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", Instant::now());
        assert!(
            mgr.processes.contains_key(A),
            "the check started the plugin"
        );
        assert!(
            ticket.try_recv().is_none(),
            "the check was sent, not refused"
        );

        let give_up = Instant::now() + Duration::from_secs(10);
        let mut result = None;
        assert!(
            holds_by_every(give_up, Duration::from_millis(20), |_| {
                mgr.pump(Instant::now());
                result = result.take().or_else(|| ticket.try_recv());
                result.is_some()
            }),
            "the failed connection ended the check"
        );
        let report = result.expect("report");
        assert!(is_not_started(&report.results[0].outcome));

        shut_down(&mut mgr);
    }

    fn shut_down(mgr: &mut PluginManager) {
        mgr.begin_shutdown_all();
        let give_up = Instant::now() + Duration::from_secs(10);
        while !mgr.poll_shutdown_all() {
            assert!(Instant::now() < give_up, "shutdown finished");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 사용자가 끈 플러그인은 검사 동안만 떠 있고, 검사가 끝나면 다시 내려가며 끄기 설정은 그대로다.
    #[test]
    fn a_disabled_plugin_runs_only_while_its_check_is_open() {
        let home = HomeEnvGuard::tasty_home();
        let dir = home.path().join("alpha");
        std::fs::create_dir_all(&dir).expect("plugin dir");
        tasty_test_support::write_executable(&dir.join("entry.sh"), "#!/bin/bash\nexec sleep 30\n")
            .expect("entry");
        let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
        mgr.set_packages_for_tests(vec![PluginPackage {
            dir,
            manifest: toml::from_str(MANIFEST).expect("manifest"),
        }]);
        mgr.disable(A).expect("disable");
        let config_path = home.path().join("plugins.toml");
        let saved = std::fs::read(&config_path).expect("config written");

        let t0 = Instant::now();
        let ticket = mgr.begin_settings_check(vec![candidate(A)], "en", t0);
        assert!(mgr.processes.contains_key(A), "started for the check");
        assert!(mgr.config.is_disabled(A));
        // 연결 전에 보낸 검사에 그 프로세스가 답한 것처럼 넣는다.
        let req = *mgr
            .pending_requests
            .keys()
            .next()
            .expect("the check is waiting");
        answer(&mut mgr, A, req, json!({"ok": true}), t0);
        assert!(only_outcome(&ticket).is_passed());

        assert!(!mgr.processes.contains_key(A), "stopped after the check");
        assert!(mgr.config.is_disabled(A));
        assert_eq!(std::fs::read(&config_path).expect("config"), saved);
        assert!(mgr.settings_checks.temporary.is_empty());
        shut_down(&mut mgr);
    }
}

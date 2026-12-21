//! 이상 탐지·cap 알림 문구 시험. 언어마다 번역표를 언어 파일에서 직접 만든다(전역 번역표는 한 프로세스에서
//! 언어를 바꿀 수 없다). 본문의 `key=value` 필드는 언어와 관계없이 같은 글자여야 한다.

use std::collections::HashMap;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::json;
use tasty_telemetry::{Anomaly, AnomalyKind, CapAction, CapWindow, CostCap};

use super::anomaly::{AnomalyNoticeTemplates, anomaly_notice_text, fire_anomaly_notification};
use super::cap::{cap_approval_text, cap_notify_text};
use crate::app::command::DomainIntent;
use crate::intent::Intent;

const LANGUAGES: [&str; 2] = ["en", "ko"];

fn catalog(code: &str) -> HashMap<String, String> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join_local(format!("lang/{code}.toml"));
    let doc: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut table = HashMap::new();
    tasty_i18n::flatten_catalog_toml("", &doc, &mut table);
    table
}

fn value<'a>(table: &'a HashMap<String, String>, key: &str) -> &'a str {
    table
        .get(key)
        .unwrap_or_else(|| panic!("{key} 가 언어 파일에 없다"))
}

fn anomaly(kind: AnomalyKind, subject: &str, detail: serde_json::Value) -> Anomaly {
    Anomaly {
        id: "anom_probe".into(),
        kind,
        agent: "probe-agent".into(),
        subject: subject.into(),
        detected_at: 0,
        detail,
    }
}

fn burst() -> Anomaly {
    anomaly(
        AnomalyKind::CallBurst,
        "surface.read",
        json!({ "count": 1918, "window_ms": 60_000 }),
    )
}

fn slow_loop() -> Anomaly {
    anomaly(
        AnomalyKind::SlowLoop,
        "agent.wait",
        json!({ "count": 12, "window_ms": 1_000 }),
    )
}

fn rss_surge() -> Anomaly {
    anomaly(
        AnomalyKind::RssSurge,
        "rss_bytes",
        json!({ "latest_rss_bytes": 734_003_200u64, "min_samples": 5 }),
    )
}

fn cap() -> CostCap {
    CostCap {
        id: "cap_probe".into(),
        agent: "probe-agent".into(),
        metric: "input_tokens".into(),
        threshold: 100.0,
        window: CapWindow::Hour,
        action: CapAction::RequireApproval,
        created_at: 0,
        triggered: None,
    }
}

fn templates(table: &HashMap<String, String>) -> AnomalyNoticeTemplates<'_> {
    AnomalyNoticeTemplates {
        title: value(table, "telemetry_notice.anomaly_title"),
        window: value(table, "telemetry_notice.anomaly_window"),
        rss_samples: value(table, "telemetry_notice.anomaly_rss_samples"),
    }
}

/// Given 언어 파일의 번역표, When 세 종류의 이상 탐지 알림 문구를 만들면, Then 제목은 그 언어의 제목 값을
/// 종류 토큰과 subject로 채운 것이고, 본문은 기계 필드 틀 안에 그 언어의 괄호 설명이 들어간 것이다.
#[test]
fn anomaly_notices_follow_the_language_file() {
    for code in LANGUAGES {
        let table = catalog(code);
        let templates = templates(&table);
        let fill = |key: &str, args: &[&str]| tasty_i18n::fill_args(value(&table, key), args);

        let (title, body) = anomaly_notice_text(&burst(), &templates);
        assert_eq!(
            title,
            fill(
                "telemetry_notice.anomaly_title",
                &["call_burst", "surface.read"]
            ),
            "{code}"
        );
        assert_eq!(
            body,
            format!(
                "agent=probe-agent subject=surface.read count=1918 ({}, anomaly=anom_probe)",
                fill("telemetry_notice.anomaly_window", &["60"])
            ),
            "{code}"
        );

        let (title, body) = anomaly_notice_text(&slow_loop(), &templates);
        assert_eq!(
            title,
            fill(
                "telemetry_notice.anomaly_title",
                &["slow_loop", "agent.wait"]
            ),
            "{code}"
        );
        assert_eq!(
            body,
            format!(
                "agent=probe-agent subject=agent.wait count=12 ({}, anomaly=anom_probe)",
                fill("telemetry_notice.anomaly_window", &["1"])
            ),
            "{code}"
        );

        let (title, body) = anomaly_notice_text(&rss_surge(), &templates);
        assert_eq!(
            title,
            fill(
                "telemetry_notice.anomaly_title",
                &["rss_surge", "rss_bytes"]
            ),
            "{code}"
        );
        assert_eq!(
            body,
            format!(
                "agent=probe-agent subject=rss_bytes latest_rss_bytes=734003200 ({}, anomaly=anom_probe)",
                fill("telemetry_notice.anomaly_rss_samples", &["5"])
            ),
            "{code}"
        );
    }
}

/// Given 언어 파일의 번역표, When cap notify 알림과 cap 승인 요청 문구를 만들면, Then 제목은 그 언어 값을
/// metric으로 채운 것이고, notify 본문은 기계 필드뿐이며, 승인 본문은 같은 기계 필드 뒤에 `. `과 해제 안내가
/// 한 줄로 붙는다.
#[test]
fn cap_notices_follow_the_language_file() {
    const FIELDS: &str = "agent=probe-agent metric=input_tokens value=120.5 ≥ threshold=100 (window=Hour, cap=cap_probe)";
    for code in LANGUAGES {
        let table = catalog(code);
        let fill = |key: &str, args: &[&str]| tasty_i18n::fill_args(value(&table, key), args);

        let (title, body) =
            cap_notify_text(&cap(), 120.5, value(&table, "telemetry_notice.cap_title"));
        assert_eq!(
            title,
            fill("telemetry_notice.cap_title", &["input_tokens"]),
            "{code}"
        );
        assert_eq!(body, FIELDS, "{code}");

        let (title, body) = cap_approval_text(
            &cap(),
            120.5,
            value(&table, "telemetry_notice.cap_approval_title"),
            value(&table, "telemetry_notice.cap_approval_hint"),
        );
        assert_eq!(
            title,
            fill("telemetry_notice.cap_approval_title", &["input_tokens"]),
            "{code}"
        );
        assert_eq!(
            body,
            format!(
                "{FIELDS}. {}",
                fill("telemetry_notice.cap_approval_hint", &["cap_probe"])
            ),
            "{code}"
        );
        assert!(!body.contains('\n'), "{code}: 승인 본문은 한 줄이다");
    }
}

/// 영어 표에서 완성되는 모양을 글자로 고정한다. 번역 값과 기계 필드 틀이 함께 바뀌어도 이 시험이 알린다.
#[test]
fn english_notices_read_as_whole_sentences() {
    let table = catalog("en");
    let (title, body) = anomaly_notice_text(&burst(), &templates(&table));
    assert_eq!(title, "Anomaly detection: call_burst (surface.read)");
    assert_eq!(
        body,
        "agent=probe-agent subject=surface.read count=1918 (60s window, anomaly=anom_probe)"
    );
    let (title, body) = cap_approval_text(
        &cap(),
        120.5,
        value(&table, "telemetry_notice.cap_approval_title"),
        value(&table, "telemetry_notice.cap_approval_hint"),
    );
    assert_eq!(
        title,
        "Cost cap reached for 'input_tokens' — approval required"
    );
    assert_eq!(
        body,
        "agent=probe-agent metric=input_tokens value=120.5 ≥ threshold=100 (window=Hour, cap=cap_probe). \
         After approving, run `tasty telemetry cap reset --id cap_probe` to clear the cap's triggered state."
    );
}

/// Given 기본 설정(CallBurst 알림 켜짐), When 제품 경로가 이상 탐지 알림을 내면, Then intent의 제목·본문은 같은
/// 프로세스의 전역 번역표로 만든 문구와 같고 출처는 `telemetry.anomaly`다.
#[test]
fn the_anomaly_notification_intent_carries_the_translated_text() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let anomaly = burst();
    {
        let mut scope = crate::ipc::request_scope::GateScope::capture(&state, &engine);
        fire_anomaly_notification(&mut scope, &mut engine, &anomaly);
        scope.finish().apply(&mut state, engine.core);
    }
    let expected = anomaly_notice_text(
        &anomaly,
        &AnomalyNoticeTemplates {
            title: crate::i18n::t("telemetry_notice.anomaly_title"),
            window: crate::i18n::t("telemetry_notice.anomaly_window"),
            rss_samples: crate::i18n::t("telemetry_notice.anomaly_rss_samples"),
        },
    );
    let notices: Vec<_> = state
        .pending_intents
        .into_iter()
        .filter_map(|intent| match intent.body {
            Intent::Domain(DomainIntent::PushNotification {
                title,
                body,
                source,
                belonging,
                ..
            }) => Some((title, body, source, belonging)),
            _ => None,
        })
        .collect();
    // 활성 workspace에 놓일 뿐이라 원격 점유 client에 소리를 넘기지 않는다.
    assert_eq!(
        notices,
        [(
            expected.0,
            expected.1,
            "telemetry.anomaly".to_string(),
            crate::app::command::NotificationBelonging::Placed
        )]
    );
}

#[test]
fn telemetry_warnings_survive_an_empty_engine() {
    use crate::app::command::NotificationBelonging;
    let (mut state, mut session) = crate::state::tests::test_state_from_model(Default::default());
    let mut engine = session.borrow_mut();
    assert!(engine.workspaces().is_empty());
    let mut gate = crate::ipc::request_scope::GateScope::capture(&state, &engine);
    fire_anomaly_notification(&mut gate, &mut engine, &burst());
    super::cap::fire_notify(&mut gate, &cap(), 120.5);
    gate.finish().apply(&mut state, engine.core);
    let sources: Vec<_> = state
        .pending_intents
        .iter()
        .filter_map(|i| match &i.body {
            Intent::Domain(DomainIntent::PushNotification {
                source,
                belonging: NotificationBelonging::Placed,
                ..
            }) => Some(source.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(sources, ["telemetry.anomaly", "telemetry.cap"]);
}

/// 저장과 화면 병합에 기대지 않고 실제 gate가 만드는 알림 요청을 센다.
#[test]
fn each_continuous_polling_episode_queues_one_notification() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let (mut state, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let detector = tasty_telemetry::AnomalyDetector::new();
    for (start, calls, expected) in [(0, 4500, 1), (300_000, 1000, 2)] {
        let mut gate = crate::ipc::request_scope::GateScope::capture(&state, &engine);
        for i in 0..calls {
            for anomaly in detector.record_call(
                "qa",
                "poll",
                &json!({"surface_id":i%31, "cursor":i}),
                start + i * 40,
                start + i,
            ) {
                assert_eq!(anomaly.kind, AnomalyKind::CallBurst);
                fire_anomaly_notification(&mut gate, &mut engine, &anomaly);
            }
        }
        gate.finish().apply(&mut state, engine.core);
        assert_eq!(state.pending_intents.iter().filter(|item| matches!(&item.body, Intent::Domain(DomainIntent::PushNotification {source, ..}) if source=="telemetry.anomaly")).count(),expected);
    }
}

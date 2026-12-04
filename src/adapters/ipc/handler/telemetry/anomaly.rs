//! 이상 탐지 기록·조회·알림. 보존은 store::log_retention의 공통 정책을 따른다(docs/design/systems/storage.md).

use crate::adapters::ipc::handler::params::{self, p_try};
use serde_json::{Value, json};
use tasty_memory::{ListOpts, MemoryValue, Scope};
use tasty_telemetry::{ANOMALY_KEY_PREFIX, Anomaly, AnomalyKind};

use crate::app::services::AppServices;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

pub(super) use crate::app::telemetry::persist_anomaly;

pub(in crate::adapters::ipc::handler) fn fire_anomaly_notification(
    window: &mut dyn crate::ipc::window_port::IpcWindow,
    out: &mut crate::ipc::window_port::IntentOutbox,
    engine: &mut crate::runtime::engine_access::EngineMut<'_>,
    anomaly: &Anomaly,
) {
    if !crate::app::anomaly_settings::should_notify(
        &engine.runtime.settings.anomaly_detection,
        anomaly.kind,
    ) {
        return;
    }
    let Some(ws) = engine.workspace_at(window.active_workspace_index(engine)) else {
        return;
    };
    let ws_id = ws.id;
    let templates = AnomalyNoticeTemplates {
        title: crate::i18n::t("telemetry_notice.anomaly_title"),
        window: crate::i18n::t("telemetry_notice.anomaly_window"),
        rss_samples: crate::i18n::t("telemetry_notice.anomaly_rss_samples"),
    };
    let (title, body) = anomaly_notice_text(anomaly, &templates);
    let _ = engine; // 옛 직접 add 경로 제거 — cascade 가 라우팅 + add + host event 일괄.
    out.push(
        crate::app::command::DomainIntent::PushNotification {
            level: crate::notification::NotificationLevel::Warning,
            ws_id,
            surface_id: 0,
            title,
            body,
            source: "telemetry.anomaly".to_string(),
            merge: crate::app::command::NotificationMerge::Coalesce,
            terminal_event: false,
            // 활성 workspace는 표시 위치일 뿐이다.
            belonging: crate::app::command::NotificationBelonging::Placed,
        }
        .from_system(),
    );
}

/// 이상 탐지 알림 문구의 번역 틀. 제품 경로는 `telemetry_notice.*` 키로 읽고, 시험은 언어 파일에서 읽은 값을 넣는다.
pub(in crate::adapters::ipc::handler) struct AnomalyNoticeTemplates<'a> {
    pub title: &'a str,
    pub window: &'a str,
    pub rss_samples: &'a str,
}

/// 이상 탐지 알림의 제목과 본문을 만든다. 본문의 `key=value` 필드와 괄호는 언어와 관계없이 이 틀에 두고,
/// 괄호 안 설명만 번역 틀로 채운다(docs/dev-guide/i18n.md "하드코딩 허용 예외").
/// CallBurst/SlowLoop는 시간·건수, RssSurge는 샘플 수·RSS로 설명한다.
pub(in crate::adapters::ipc::handler) fn anomaly_notice_text(
    anomaly: &Anomaly,
    templates: &AnomalyNoticeTemplates<'_>,
) -> (String, String) {
    let detail_u64 = |key: &str| {
        anomaly
            .detail
            .get(key)
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
    };
    let title = tasty_i18n::fill_args(
        templates.title,
        &[anomaly.kind.as_token(), anomaly.subject.as_str()],
    );
    let body = match anomaly.kind {
        AnomalyKind::CallBurst | AnomalyKind::SlowLoop => {
            let window_secs = (detail_u64("window_ms") / 1000).to_string();
            format!(
                "agent={} subject={} count={} ({}, anomaly={})",
                anomaly.agent,
                anomaly.subject,
                detail_u64("count"),
                tasty_i18n::fill_args(templates.window, &[&window_secs]),
                anomaly.id,
            )
        }
        AnomalyKind::RssSurge => {
            let samples = detail_u64("min_samples").to_string();
            format!(
                "agent={} subject={} latest_rss_bytes={} ({}, anomaly={})",
                anomaly.agent,
                anomaly.subject,
                detail_u64("latest_rss_bytes"),
                tasty_i18n::fill_args(templates.rss_samples, &[&samples]),
                anomaly.id,
            )
        }
    };
    (title, body)
}

/// `telemetry.anomaly.list` — 영속된 anomaly 레코드 조회. 필터: `agent`, `kind`,
/// `since`, `until` (unix ms). 응답은 `detected_at` 오름차순.
pub fn handle_anomaly_list(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let agent_filter = params
        .get("agent")
        .and_then(|v| v.as_str())
        .map(String::from);
    let kind_filter = params
        .get("kind")
        .and_then(|v| v.as_str())
        .map(String::from);
    let since = p_try!(params::opt_int::<u64>(params, "since", &id));
    let until = p_try!(params::opt_int::<u64>(params, "until", &id));

    let list_opts = ListOpts {
        prefix: Some(ANOMALY_KEY_PREFIX.to_string()),
        limit: None,
        since: since.map(|v| v as i64),
        until: until.map(|v| v as i64),
        offset: None,
    };
    core.reply_store(
        id,
        crate::adapters::ipc::handler::deferred::params_bytes(params),
        move |s| s.list(&Scope::Global, &list_opts),
        move |_, id, entries| match entries {
            Ok(entries) => anomaly_response(id, entries, agent_filter, kind_filter, since, until),
            Err(e) => JsonRpcResponse::error(id, -32603, format!("memory list failed: {e}")),
        },
    )
}

fn anomaly_response(
    id: Value,
    entries: Vec<tasty_memory::MemoryEntry>,
    agent_filter: Option<String>,
    kind_filter: Option<String>,
    since: Option<u64>,
    until: Option<u64>,
) -> JsonRpcResponse {
    let mut out: Vec<Anomaly> = Vec::with_capacity(entries.len());
    for entry in entries {
        let MemoryValue::Json(v) = entry.value else {
            continue;
        };
        let Ok(a) = serde_json::from_value::<Anomaly>(v) else {
            continue;
        };
        if let Some(ref agent) = agent_filter
            && &a.agent != agent
        {
            continue;
        }
        if let Some(ref k) = kind_filter
            && a.kind.as_token() != k
        {
            continue;
        }
        if let Some(s) = since
            && a.detected_at < s
        {
            continue;
        }
        if let Some(u) = until
            && a.detected_at >= u
        {
            continue;
        }
        out.push(a);
    }
    out.sort_by_key(|a| a.detected_at);
    let arr: Vec<Value> = out
        .iter()
        .map(|a| serde_json::to_value(a).unwrap_or(Value::Null))
        .collect();
    JsonRpcResponse::success(id, json!({ "entries": arr, "count": arr.len() }))
}

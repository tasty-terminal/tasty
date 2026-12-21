//! `telemetry.session_summary` — 세션 단위 집계 요약 + markdown 렌더.

use crate::adapters::ipc::handler::pipeline::params::{self, p_try};
use std::collections::BTreeMap;

use serde_json::{Value, json};
use tasty_memory::{ListOpts, MemoryValue, Scope};

use super::query::{QueryFilter, collect_events};
use tasty_telemetry::{ANOMALY_KEY_PREFIX, Anomaly};

use crate::app::services::AppServices;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

pub fn handle_session_summary(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match crate::adapters::ipc::handler::pipeline::params::optional_u32(
        params,
        "workspace_id",
        &id,
    ) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let since = p_try!(params::opt_int::<u64>(params, "since", &id));
    let until = p_try!(params::opt_int::<u64>(params, "until", &id));
    let format = params
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("markdown")
        .to_string();
    if format != "markdown" && format != "json" {
        return JsonRpcResponse::invalid_params(
            id,
            format!("invalid 'format' '{format}' (markdown|json)"),
        );
    }
    let top_n_size = p_try!(params::opt_int::<usize>(params, "top_n", &id)).unwrap_or(10);

    core.reply_store(
        id,
        crate::adapters::ipc::handler::pipeline::deferred::params_bytes(params),
        move |s| build_session_summary(s, workspace_id, since, until, top_n_size),
        move |_, id, summary| {
            let summary = match summary {
                Ok(s) => s,
                Err(e) => return JsonRpcResponse::error(id, -32603, e),
            };
            if format == "json" {
                return JsonRpcResponse::success(
                    id,
                    json!({ "format": "json", "summary": summary }),
                );
            }
            let md = render_summary_markdown(&summary);
            JsonRpcResponse::success(id, json!({ "format": "markdown", "summary": md }))
        },
    )
}

#[derive(serde::Serialize)]
pub(super) struct SessionSummary {
    workspace_id: Option<u32>,
    since: Option<u64>,
    until: Option<u64>,
    /// metric 별 sum (`ipc_calls` 는 제외 — `ipc_calls.total` 로 분리).
    tokens: serde_json::Map<String, Value>,
    ipc_calls_total: u64,
    ipc_calls_top: Vec<(String, u64)>, // (method, count)
    approvals: ApprovalCounts,
    anomalies: Vec<Anomaly>,
}

#[derive(Default, serde::Serialize)]
pub(super) struct ApprovalCounts {
    total: u64,
    pending: u64,
    responded: u64,
    timed_out: u64,
    cancelled: u64,
    /// 선택된 choice key 별 count (responded 만).
    by_choice: serde_json::Map<String, Value>,
}

pub(super) fn build_session_summary(
    store: &mut dyn tasty_memory::MemoryStorage,
    workspace_id: Option<u32>,
    since: Option<u64>,
    until: Option<u64>,
    top_n_size: usize,
) -> std::result::Result<SessionSummary, String> {
    let filter = QueryFilter {
        metric: None,
        agent: None,
        workspace_id,
        since,
        until,
    };
    let events = collect_events(store, &filter)?;

    let mut metric_sum: BTreeMap<String, f64> = BTreeMap::new();
    let mut ipc_method_count: BTreeMap<String, u64> = BTreeMap::new();
    let mut ipc_total: u64 = 0;
    for ev in &events {
        if ev.metric == "ipc_calls" {
            ipc_total += 1;
            let method = ev
                .tags
                .get("method")
                .cloned()
                .unwrap_or_else(|| "<unknown>".to_string());
            *ipc_method_count.entry(method).or_insert(0) += 1;
        } else {
            *metric_sum.entry(ev.metric.clone()).or_insert(0.0) += ev.value;
        }
    }
    let mut tokens: serde_json::Map<String, Value> = serde_json::Map::new();
    for (k, v) in metric_sum {
        let n = serde_json::Number::from_f64(v).unwrap_or_else(|| 0.into());
        tokens.insert(k, Value::Number(n));
    }
    let mut top: Vec<(String, u64)> = ipc_method_count.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top.truncate(top_n_size);

    let approvals = collect_approvals(store, workspace_id, since, until)?;

    let anomalies = collect_anomalies(store, since, until)?;

    Ok(SessionSummary {
        workspace_id,
        since,
        until,
        tokens,
        ipc_calls_total: ipc_total,
        ipc_calls_top: top,
        approvals,
        anomalies,
    })
}

pub(super) fn collect_approvals(
    store: &mut dyn tasty_memory::MemoryStorage,
    workspace_filter: Option<u32>,
    since: Option<u64>,
    until: Option<u64>,
) -> std::result::Result<ApprovalCounts, String> {
    use tasty_approval::{ApprovalRecord, ApprovalState};
    let scopes = store
        .scopes()
        .map_err(|e| format!("memory scopes failed: {e}"))?;
    let mut counts = ApprovalCounts::default();
    let mut by_choice: BTreeMap<String, u64> = BTreeMap::new();
    for scope_str in scopes {
        let Ok(scope) = Scope::parse(&scope_str) else {
            continue;
        };
        if let Some(wid) = workspace_filter
            && !matches!(scope, Scope::Workspace(s) if s == wid)
        {
            continue;
        }
        let list_opts = ListOpts {
            prefix: Some(crate::app::approval::approval_records::APPROVAL_KEY_PREFIX.to_string()),
            limit: None,
            since: since.map(|v| v as i64),
            until: until.map(|v| v as i64),
            offset: None,
        };
        let Ok(entries) = store.list(&scope, &list_opts) else {
            continue;
        };
        for entry in entries {
            if entry.key == crate::app::approval::approval_records::SUMMARY_KEY {
                continue;
            }
            let MemoryValue::Json(v) = entry.value else {
                continue;
            };
            let Ok(rec) = serde_json::from_value::<ApprovalRecord>(v) else {
                continue;
            };
            counts.total += 1;
            match &rec.state {
                ApprovalState::Pending => counts.pending += 1,
                ApprovalState::Responded { choice, .. } => {
                    counts.responded += 1;
                    *by_choice.entry(choice.clone()).or_insert(0) += 1;
                }
                ApprovalState::TimedOut { .. } => counts.timed_out += 1,
                ApprovalState::Cancelled { .. } => counts.cancelled += 1,
            }
        }
    }
    for (k, v) in by_choice {
        counts.by_choice.insert(k, Value::from(v));
    }
    Ok(counts)
}

pub(super) fn collect_anomalies(
    store: &mut dyn tasty_memory::MemoryStorage,
    since: Option<u64>,
    until: Option<u64>,
) -> std::result::Result<Vec<Anomaly>, String> {
    let list_opts = ListOpts {
        prefix: Some(ANOMALY_KEY_PREFIX.to_string()),
        limit: None,
        since: since.map(|v| v as i64),
        until: until.map(|v| v as i64),
        offset: None,
    };
    let entries = store
        .list(&Scope::Global, &list_opts)
        .map_err(|e| format!("memory list failed: {e}"))?;
    let mut out: Vec<Anomaly> = Vec::new();
    for entry in entries {
        let MemoryValue::Json(v) = entry.value else {
            continue;
        };
        let Ok(a) = serde_json::from_value::<Anomaly>(v) else {
            continue;
        };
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
    Ok(out)
}

pub(super) fn render_summary_markdown(s: &SessionSummary) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    // 메모리 String 포맷팅은 실패하지 않으므로 마지막에 한 번만 확인한다.
    let build = |out: &mut String| -> std::fmt::Result {
        writeln!(out, "# 세션 요약")?;
        writeln!(out)?;
        writeln!(
            out,
            "- workspace_id: {}",
            s.workspace_id
                .map(|w| w.to_string())
                .unwrap_or_else(|| "(all)".into())
        )?;
        writeln!(
            out,
            "- 기간: {} ~ {}",
            s.since
                .map(|v| v.to_string())
                .unwrap_or_else(|| "(시작 없음)".into()),
            s.until
                .map(|v| v.to_string())
                .unwrap_or_else(|| "(끝 없음)".into()),
        )?;
        writeln!(out)?;

        writeln!(out, "## 메트릭 합계")?;
        if s.tokens.is_empty() {
            writeln!(out, "_없음_")?;
        } else {
            writeln!(out, "| metric | sum |")?;
            writeln!(out, "|---|---|")?;
            for (k, v) in s.tokens.iter() {
                writeln!(out, "| `{k}` | {v} |")?;
            }
        }
        writeln!(out)?;

        writeln!(out, "## IPC 호출")?;
        writeln!(out, "- 총 {} 회", s.ipc_calls_total)?;
        if !s.ipc_calls_top.is_empty() {
            writeln!(out)?;
            writeln!(out, "| method | count |")?;
            writeln!(out, "|---|---|")?;
            for (m, c) in &s.ipc_calls_top {
                writeln!(out, "| `{m}` | {c} |")?;
            }
        }
        writeln!(out)?;

        writeln!(out, "## 승인")?;
        writeln!(
            out,
            "- total {}, responded {} (pending {}, timed_out {}, cancelled {})",
            s.approvals.total,
            s.approvals.responded,
            s.approvals.pending,
            s.approvals.timed_out,
            s.approvals.cancelled,
        )?;
        if !s.approvals.by_choice.is_empty() {
            writeln!(out)?;
            writeln!(out, "| choice | count |")?;
            writeln!(out, "|---|---|")?;
            for (k, v) in s.approvals.by_choice.iter() {
                writeln!(out, "| `{k}` | {v} |")?;
            }
        }
        writeln!(out)?;

        writeln!(out, "## 이상 신호 (anomalies)")?;
        if s.anomalies.is_empty() {
            writeln!(out, "_없음_")?;
        } else {
            writeln!(out, "| detected_at | kind | agent | subject | count |")?;
            writeln!(out, "|---|---|---|---|---|")?;
            for a in &s.anomalies {
                let cnt = a.detail.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                writeln!(
                    out,
                    "| {} | `{}` | `{}` | `{}` | {} |",
                    a.detected_at,
                    a.kind.as_token(),
                    a.agent,
                    a.subject,
                    cnt,
                )?;
            }
        }
        Ok(())
    };
    build(&mut out).expect("String 으로의 fmt::Write 는 infallible");
    out
}

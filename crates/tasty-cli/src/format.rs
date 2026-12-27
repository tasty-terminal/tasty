pub(crate) mod child_table;
mod graph_dot;
mod graph_table;
mod parent_table;
pub mod task_text;

use anyhow::Result;

use super::{AgentCommands, Commands, ListCommands, TerminalCommands};
use crate::commands::{ToolCommands, network::NetworkCommands};
use crate::out::{errln, out, outln};

pub fn format_output(command: &Commands, result: &serde_json::Value) -> Result<()> {
    match command {
        Commands::List { command } => format_list_output(command, result),
        Commands::Agent { command } => format_agent_output(command, result),
        Commands::Terminal {
            command: TerminalCommands::Children { format, .. },
        } if format == child_table::TABLE_FORMAT && child_table::write_table(result)? => Ok(()),
        Commands::Terminal {
            command: TerminalCommands::Tree { format, .. },
        } if format == child_table::TABLE_FORMAT && child_table::write_table(result)? => Ok(()),
        Commands::Tool {
            command:
                ToolCommands::Network {
                    command: NetworkCommands::Pending { command: None },
                },
        } => {
            let shown = crate::handed_over::pending(result);
            outln!("{}", serde_json::to_string_pretty(&shown).unwrap())
        }
        _ => {
            outln!("{}", serde_json::to_string_pretty(result).unwrap())
        }
    }
}

/// 작업 목록·상세(`--json` 이 없을 때)·runner 상태는 텍스트로, workflow 실행은 표나 DOT 본문으로 표시하고
/// 나머지는 JSON 으로 출력한다.
fn format_agent_output(command: &AgentCommands, result: &serde_json::Value) -> Result<()> {
    match command {
        AgentCommands::TaskList { state, json } => {
            let shown = task_text::with_states(result, state);
            if *json {
                outln!("{}", serde_json::to_string_pretty(&shown).unwrap())
            } else {
                outln!("{}", task_text::list(&shown).join("\n"))
            }
        }
        AgentCommands::TaskQuestions { json: false, .. } => {
            outln!("{}", task_text::questions(result).join("\n"))
        }
        AgentCommands::TaskGet { json: false, .. } => {
            outln!("{}", task_text::detail(result).join("\n"))
        }
        AgentCommands::TaskRun { .. } => format_task_run(result),
        // 성공하면 아무것도 쓰지 않는다. 이 명령을 부르는 후처리·reduce 셸에서는 표준 출력이
        // 작업의 결과다. 오류는 다른 명령처럼 표준 오류로 나간다.
        AgentCommands::Report { .. } => Ok(()),
        AgentCommands::WorkflowGet { format, .. } if format != "json" => {
            let body = match format.as_str() {
                "dot" => graph_dot::body(result),
                _ => graph_table::body(result),
            };
            // 본문만 표준 출력에 쓴다. dot 은 Graphviz 에 그대로 넘길 수 있어야 한다.
            out!("{body}")?;
            if let Some(runner) = result.get("runner").filter(|v| v.is_object()) {
                errln!("{}", format_runner_summary(runner));
            }
            Ok(())
        }
        _ => outln!("{}", serde_json::to_string_pretty(result).unwrap()),
    }
}

/// runner 요약 한 줄 — `{running, crashed, state, ready_count, running_count, store_error,
/// list_failures}` 형태다(`task_run` 응답과
/// `workflow_get` 의 `runner`).
///
/// 카운트는 **`null` 일 수 있다** — store 를 못 읽었다는 뜻이라 `?` 로 렌더하고
/// `store_error` 를 붙인다. 0 으로 렌더하면 "task 가 없다" 와 구분이 안 된다.
fn format_runner_summary(runner: &serde_json::Value) -> String {
    let running = runner
        .get("running")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let crashed = runner
        .get("crashed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let ready = runner.get("ready_count").and_then(|v| v.as_u64());
    let inflight = runner.get("running_count").and_then(|v| v.as_u64());
    let store_error = runner.get("store_error").and_then(|v| v.as_str());
    let list_failures = runner
        .get("list_failures")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let status = match runner.get("state").and_then(|v| v.as_str()) {
        Some(state) => state,
        None if crashed => "crashed",
        None if running => "running",
        None => "stopped",
    };
    let stopping = status == "stopping";
    let fmt_count = |c: Option<u64>| c.map_or_else(|| "?".to_string(), |v| v.to_string());
    let mut line = format!(
        "runner: {status} (ready={} running={})",
        fmt_count(ready),
        fmt_count(inflight)
    );
    if let Some(err) = store_error {
        line.push_str(&format!(" — task store unreadable: {err}"));
    } else if stopping {
        line.push_str(
            " — stop requested; the runner sends no more ready tasks but may still finish work \
             in progress; check `agent task-run --action status` until it reads stopped",
        );
    } else if !running && (ready.unwrap_or(0) > 0 || inflight.unwrap_or(0) > 0) {
        line.push_str(" — pending work but no runner; `agent task-run --action start` to resume");
    }
    if list_failures > 0 {
        line.push_str(&format!(
            " — runner failed to read the task store {list_failures}x in a row; no task is \
             advancing"
        ));
    }
    line
}

fn format_task_run(result: &serde_json::Value) -> Result<()> {
    outln!("{}", format_runner_summary(result))
}

fn format_list_output(command: &ListCommands, result: &serde_json::Value) -> Result<()> {
    match command {
        ListCommands::Tree { all: false } => format_tree(result),
        ListCommands::Tree { all: true } => {
            if let Some(rows) = result.as_array() {
                for row in rows {
                    let (key, id) = match row["kind"].as_str() {
                        Some("main") => ("slot", &row["layout_slot"]),
                        Some("plugin") => ("plugin", &row["plugin_id"]),
                        _ => ("display", &row["display_id"]),
                    };
                    outln!(
                        "{} {} · {} · window {} · attached_to {}",
                        key,
                        id,
                        row["state"].as_str().unwrap_or("?"),
                        row["window_id"],
                        row["attached_to"]
                    )?;
                    format_tree(&row["workspaces"])?;
                }
            }
            Ok(())
        }
        ListCommands::Workspaces => format_workspace_list(result),
        ListCommands::Panes => format_pane_list(result),
        ListCommands::Notifications => format_notification_list(result),
        ListCommands::Timers => format_timer_list(result),
        _ => outln!("{}", serde_json::to_string_pretty(result).unwrap()),
    }
}

/// Render workspaces, panes, tabs, and surfaces as a tree.
fn format_tree(result: &serde_json::Value) -> Result<()> {
    if let Some(workspaces) = result.as_array() {
        for ws in workspaces {
            if let Some(state) = ws["state"].as_str() {
                outln!(
                    "[{} {} window={} slot={} display={}]",
                    ws["window_kind"].as_str().unwrap_or("-"),
                    state,
                    ws["window_id"],
                    ws["layout_slot"],
                    ws["display_id"]
                )?;
                if state == "saved" {
                    if let Some(name) = ws["name"].as_str() {
                        outln!("  {}", name)?;
                    }
                    continue;
                }
            }
            let ws_id = ws.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let name = ws.get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let active = ws.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
            let marker = if active { " *" } else { "" };
            let workflow = if ws.get("workflow").and_then(|v| v.as_bool()) == Some(true) {
                " [workflow]"
            } else {
                ""
            };
            outln!("Workspace: {} (id:{}){}{}", name, ws_id, marker, workflow)?;

            if let Some(panes) = ws.get("panes").and_then(|v| v.as_array()) {
                for pane in panes {
                    format_pane(pane)?;
                }
            }
        }
    }
    Ok(())
}

/// Render a single pane line and its tabs.
fn format_pane(pane: &serde_json::Value) -> Result<()> {
    let pid = pane.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
    let focused = pane
        .get("focused")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let pfx = if focused { ">" } else { " " };
    outln!("  {} Pane {} (id:{})", pfx, pid, pid)?;

    if let Some(tabs) = pane.get("tabs").and_then(|v| v.as_array()) {
        for tab in tabs {
            format_tab(tab)?;
        }
    }
    Ok(())
}

/// Render a single tab line and, for split tabs, its nested layout tree.
fn format_tab(tab: &serde_json::Value) -> Result<()> {
    let tid = tab.get("id").and_then(|v| v.as_u64());
    let tname = tab.get("name").and_then(|v| v.as_str()).unwrap_or("?");
    let tactive = tab.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
    let tpfx = if tactive { "*" } else { " " };

    let surface = tab.get("surface");
    let stype = surface.and_then(|s| s.get("type")).and_then(|v| v.as_str());
    let sid = surface.and_then(|s| s.get("id")).and_then(|v| v.as_u64());
    let surfaces_arr = surface
        .and_then(|s| s.get("surfaces"))
        .and_then(|v| v.as_array());

    if stype == Some("SplitLayout")
        && let Some(layout) = surface.and_then(|s| s.get("layout"))
        && !layout.is_null()
    {
        let focused = surface
            .and_then(|s| s.get("focused_surface"))
            .and_then(|v| v.as_u64());
        match tid {
            Some(t) => outln!("      {} {} (tab:{})", tpfx, tname, t)?,
            None => outln!("      {} {}", tpfx, tname)?,
        }
        let mut lines = Vec::new();
        render_layout(layout, "        ", true, focused, &mut lines);
        for l in lines {
            outln!("{}", l)?;
        }
        return Ok(());
    }

    let ids = format_tab_ids(tid, sid, surfaces_arr, stype);

    if ids.is_empty() {
        outln!("      {} {}", tpfx, tname)?;
    } else {
        outln!("      {} {} [{}]", tpfx, tname, ids)?;
    }
    Ok(())
}

/// Build the bracketed `[tab:.., surface:.., <type>]` id list for a tab.
fn format_tab_ids(
    tid: Option<u64>,
    sid: Option<u64>,
    surfaces_arr: Option<&Vec<serde_json::Value>>,
    stype: Option<&str>,
) -> String {
    let mut ids = String::new();
    if let Some(t) = tid {
        ids.push_str(&format!("tab:{}", t));
    }
    if let Some(s) = sid {
        if !ids.is_empty() {
            ids.push_str(", ");
        }
        ids.push_str(&format!("surface:{}", s));
    } else if let Some(arr) = surfaces_arr {
        for s in arr {
            if let Some(sv) = s.as_u64() {
                if !ids.is_empty() {
                    ids.push_str(", ");
                }
                ids.push_str(&format!("surface:{}", sv));
            }
        }
    }
    if let Some(t) = stype
        && t != "Terminal"
    {
        if !ids.is_empty() {
            ids.push_str(", ");
        }
        ids.push_str(t);
    }
    ids
}

/// Render a `to_tree_json_full` split tree as an indented ASCII tree.
///
/// `prefix` is the running indent for this node's line; `is_last` controls the
/// branch glyph (`└─` vs `├─`). `focused` marks the focused surface leaf.
///
/// Split node label carries direction · ratio · child positions:
/// `vertical (L|R)` = first child left, second right; `horizontal (T|B)` =
/// first top, second bottom (Vertical splits width, Horizontal splits height).
fn render_layout(
    node: &serde_json::Value,
    prefix: &str,
    is_last: bool,
    focused: Option<u64>,
    out: &mut Vec<String>,
) {
    let branch = if is_last { "└─ " } else { "├─ " };
    let child_prefix = format!("{}{}", prefix, if is_last { "   " } else { "│  " });

    match node.get("type").and_then(|v| v.as_str()) {
        Some("Split") => {
            let dir = node
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let ratio = node.get("ratio").and_then(|v| v.as_f64()).unwrap_or(0.5);
            let pct = (ratio * 100.0).round() as i64;
            let sides = if dir == "vertical" { "L|R" } else { "T|B" };
            out.push(format!(
                "{}{}{} ({}) {}:{}",
                prefix,
                branch,
                dir,
                sides,
                pct,
                100 - pct
            ));
            if let Some(first) = node.get("first") {
                render_layout(first, &child_prefix, false, focused, out);
            }
            if let Some(second) = node.get("second") {
                render_layout(second, &child_prefix, true, focused, out);
            }
        }
        _ => {
            let kind = node.get("kind").and_then(|v| v.as_str()).unwrap_or("?");
            let id = node.get("id").and_then(|v| v.as_u64());
            let focus_mark = if id.is_some() && id == focused {
                " *focus"
            } else {
                ""
            };
            match id {
                Some(i) => out.push(format!(
                    "{}{}surface:{} ({}){}",
                    prefix, branch, i, kind, focus_mark
                )),
                None => out.push(format!("{}{}({}){}", prefix, branch, kind, focus_mark)),
            }
        }
    }
}

/// workspace ID와 mirror·workflow 여부를 표시한다.
/// (id:N), [mirror], [workflow] 같은 구조 토큰은 출력 파서가 사용하므로 번역하지 않는다.
fn format_workspace_row(ws: &serde_json::Value) -> String {
    let id = ws.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
    let name = ws.get("name").and_then(|v| v.as_str()).unwrap_or("?");
    let active = ws.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
    let pane_count = ws.get("pane_count").and_then(|v| v.as_u64()).unwrap_or(0);
    let mirror = ws.get("mirror").and_then(|v| v.as_bool()).unwrap_or(false);
    let active_marker = if active { " *" } else { "" };
    let workflow = ws
        .get("workflow")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mirror_marker = if mirror { " [mirror]" } else { "" };
    let workflow_marker = if workflow { " [workflow]" } else { "" };
    format!("{name} (id:{id}){active_marker}{mirror_marker}{workflow_marker} ({pane_count} panes)")
}

fn format_workspace_list(result: &serde_json::Value) -> Result<()> {
    if let Some(workspaces) = result.as_array() {
        for ws in workspaces {
            outln!("{}", format_workspace_row(ws))?;
        }
    }
    Ok(())
}

fn format_pane_list(result: &serde_json::Value) -> Result<()> {
    if let Some(panes) = result.as_array() {
        for pane in panes {
            let pid = pane.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let focused = pane
                .get("focused")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let tab_count = pane.get("tab_count").and_then(|v| v.as_u64()).unwrap_or(0);
            let ws_id = pane
                .get("workspace_id")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let ws_name = pane
                .get("workspace_name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let marker = if focused { " *" } else { "" };
            outln!(
                "Pane {}{} ({} tabs) [ws:{} {}]",
                pid,
                marker,
                tab_count,
                ws_id,
                ws_name
            )?;
        }
    }
    Ok(())
}

/// timer.list의 타이머와 다음 hard deadline을 표시한다.
/// Lax의 hard deadline은 next_due + slack이다.
fn format_timer_list(result: &serde_json::Value) -> Result<()> {
    const HEADER: [&str; 5] = ["key", "interval", "next_due", "precision", "last_fired"];
    let empty = Vec::new();
    let timers = result
        .get("timers")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let rows: Vec<TimerRowText> = timers.iter().map(timer_row_text).collect();

    let mut widths = HEADER.map(str::len);
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row.cells.iter()) {
            *w = (*w).max(cell.chars().count());
        }
    }

    let header_cells = HEADER.map(str::to_string);
    outln!("{}", timer_row_line(&header_cells, &widths, ""))?;
    for row in &rows {
        outln!("{}", timer_row_line(&row.cells, &widths, row.marker))?;
    }
    outln!("{}", timer_hard_deadline_line(result))
}

/// 한 타이머의 표시용 셀 + 소속 허브 표시.
struct TimerRowText {
    cells: [String; 5],
    marker: &'static str,
}

fn timer_row_text(t: &serde_json::Value) -> TimerRowText {
    let key = t
        .get("key")
        .and_then(|v| v.as_str())
        .unwrap_or("?")
        .to_string();
    // 반복이 아니면(`once_after`/`once_at`) 주기가 없다 — 빈칸 대신 성격을 적는다.
    let interval = t
        .get("interval_ms")
        .and_then(|v| v.as_u64())
        .map_or_else(|| "once".to_string(), fmt_duration_ms);
    let next_due = fmt_offset_ms(t.get("next_due_ms").and_then(|v| v.as_i64()).unwrap_or(0));
    let precision = match t.get("precision").and_then(|v| v.as_str()).unwrap_or("?") {
        "lax" => {
            let slack = t.get("slack_ms").and_then(|v| v.as_u64()).unwrap_or(0);
            format!("lax(slack {})", fmt_duration_ms(slack))
        }
        other => other.to_string(),
    };
    let last_fired = t
        .get("last_fired_ms_ago")
        .and_then(|v| v.as_i64())
        .map_or_else(|| "-".to_string(), fmt_ago_ms);
    // 본체 허브가 대다수라 그쪽은 표시하지 않고, 별도 허브만 꼬리표를 단다.
    let marker = match t.get("hub").and_then(|v| v.as_str()) {
        Some("plugin") => "[plugin hub]",
        _ => "",
    };
    TimerRowText {
        cells: [key, interval, next_due, precision, last_fired],
        marker,
    }
}

fn timer_row_line(cells: &[String; 5], widths: &[usize; 5], marker: &str) -> String {
    let mut out = String::new();
    for (i, (cell, w)) in cells.iter().zip(widths.iter()).enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        out.push_str(cell);
        for _ in cell.chars().count()..*w {
            out.push(' ');
        }
    }
    if !marker.is_empty() {
        out.push_str("  ");
        out.push_str(marker);
    }
    out.trim_end().to_string()
}

fn timer_hard_deadline_line(result: &serde_json::Value) -> String {
    let hard = result.get("hard_deadline").filter(|v| !v.is_null());
    match hard {
        Some(h) => {
            let key = h.get("key").and_then(|v| v.as_str()).unwrap_or("?");
            let in_ms = h.get("in_ms").and_then(|v| v.as_i64()).unwrap_or(0);
            format!("\u{2500} hard deadline: {} ({key})", fmt_offset_ms(in_ms))
        }
        None => {
            "\u{2500} hard deadline: none (nothing is scheduled to wake this instance)".to_string()
        }
    }
}

fn fmt_duration_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms.is_multiple_of(1000) {
        format!("{}s", ms / 1000)
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

/// 지금 기준 상대 시각. 음수(=이미 지난 데드라인)를 0 으로 접지 않는다 — 밀려 있는
/// 타이머는 스핀/기아 진단의 1차 단서다.
fn fmt_offset_ms(ms: i64) -> String {
    let sign = if ms < 0 { '-' } else { '+' };
    format!("{sign}{}", fmt_duration_ms(ms.unsigned_abs()))
}

fn fmt_ago_ms(ms: i64) -> String {
    if ms < 0 {
        format!("in {}", fmt_duration_ms(ms.unsigned_abs()))
    } else {
        format!("{} ago", fmt_duration_ms(ms.unsigned_abs()))
    }
}

fn format_notification_list(result: &serde_json::Value) -> Result<()> {
    if let Some(notifs) = result.as_array() {
        if notifs.is_empty() {
            outln!("No notifications")?;
            return Ok(());
        }
        for n in notifs {
            let title = n.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let body = n.get("body").and_then(|v| v.as_str()).unwrap_or("");
            let read = n.get("read").and_then(|v| v.as_bool()).unwrap_or(false);
            let marker = if read { " " } else { "*" };
            let id = n.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let level = n.get("level").and_then(|v| v.as_str()).unwrap_or("info");
            if body.is_empty() {
                outln!("{} #{} [{}] {}", marker, id, level, title)?;
            } else {
                outln!("{} #{} [{}] {}: {}", marker, id, level, title, body)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        format_runner_summary, format_workspace_row, render_layout, timer_hard_deadline_line,
        timer_row_line, timer_row_text,
    };
    use serde_json::json;

    #[test]
    fn timer_summary_names_what_is_waking_the_instance() {
        let line = timer_hard_deadline_line(&json!({
            "hard_deadline": {"key": "WorkflowGraph(41)", "hub": "app", "in_ms": 200},
        }));
        assert_eq!(line, "\u{2500} hard deadline: +200ms (WorkflowGraph(41))");
    }

    #[test]
    fn timer_summary_says_so_when_nothing_is_scheduled() {
        let line = timer_hard_deadline_line(&json!({"hard_deadline": null}));
        assert!(line.contains("none"), "got: {line}");
    }

    #[test]
    fn an_overdue_timer_keeps_its_negative_offset_in_the_summary() {
        let line = timer_hard_deadline_line(&json!({
            "hard_deadline": {"key": "LayoutFlush", "hub": "app", "in_ms": -1500},
        }));
        assert_eq!(line, "\u{2500} hard deadline: -1.5s (LayoutFlush)");
    }

    #[test]
    fn a_lax_row_shows_its_slack_and_a_plugin_row_is_tagged() {
        let row = timer_row_text(&json!({
            "key": "PluginRss", "hub": "plugin", "interval_ms": 30000,
            "next_due_ms": 12000, "precision": "lax", "slack_ms": 15000,
            "last_fired_ms_ago": 18000,
        }));
        assert_eq!(
            row.cells,
            [
                "PluginRss".to_string(),
                "30s".to_string(),
                "+12s".to_string(),
                "lax(slack 15s)".to_string(),
                "18s ago".to_string(),
            ]
        );
        assert_eq!(row.marker, "[plugin hub]");
    }

    #[test]
    fn a_one_shot_timer_that_never_fired_renders_placeholders() {
        let row = timer_row_text(&json!({
            "key": "NativeMenu", "hub": "app", "interval_ms": null,
            "next_due_ms": 8, "precision": "strict", "slack_ms": null,
            "last_fired_ms_ago": null,
        }));
        assert_eq!(row.cells[1], "once");
        assert_eq!(row.cells[4], "-");
        assert_eq!(row.marker, "");
    }

    #[test]
    fn columns_are_padded_to_the_widest_cell() {
        let cells = [
            "Busy".to_string(),
            "1s".to_string(),
            "+400ms".to_string(),
            "strict".to_string(),
            "600ms ago".to_string(),
        ];
        let line = timer_row_line(&cells, &[12, 8, 8, 14, 10], "");
        assert_eq!(
            line,
            "Busy          1s        +400ms    strict          600ms ago"
        );
    }

    #[test]
    fn runner_summary_stopped_with_no_pending_work_has_no_hint() {
        let s = format_runner_summary(&json!({
            "running": false, "crashed": false, "ready_count": 0, "running_count": 0,
        }));
        assert_eq!(s, "runner: stopped (ready=0 running=0)");
    }

    /// 결정 1 — "정지 상태 발견 가능성": runner 가 꺼져 있는데 대기 중인 task 가
    /// 있으면 재개 방법까지 안내한다.
    #[test]
    fn runner_summary_stopped_with_pending_work_hints_resume() {
        let s = format_runner_summary(&json!({
            "running": false, "crashed": false, "ready_count": 2, "running_count": 1,
        }));
        assert_eq!(
            s,
            "runner: stopped (ready=2 running=1) — pending work but no runner; \
             `agent task-run --action start` to resume"
        );
    }

    /// stop 은 바로 응답한다. 러너가 끝나기 전까지는 재개 안내 대신 확인 방법을 낸다.
    #[test]
    fn runner_summary_stopping_points_to_status_instead_of_resume() {
        let s = format_runner_summary(&json!({
            "running": false, "crashed": false, "state": "stopping",
            "ready_count": 2, "running_count": 0,
        }));
        assert_eq!(
            s,
            "runner: stopping (ready=2 running=0) — stop requested; the runner sends no more \
             ready tasks but may still finish work in progress; check \
             `agent task-run --action status` until it reads stopped"
        );
    }

    #[test]
    fn runner_summary_crashed_takes_precedence_over_running() {
        let s = format_runner_summary(&json!({
            "running": true, "crashed": true, "ready_count": 0, "running_count": 0,
        }));
        assert_eq!(s, "runner: crashed (ready=0 running=0)");
    }

    #[test]
    fn runner_summary_running_with_pending_work_has_no_hint() {
        let s = format_runner_summary(&json!({
            "running": true, "crashed": false, "ready_count": 3, "running_count": 1,
        }));
        assert_eq!(s, "runner: running (ready=3 running=1)");
    }

    /// store 를 못 읽으면 카운트를 0 으로 렌더하지 않는다 — 0 은 "task 가 없다" 와
    /// 값이 같아서, 조회가 실패했다는 사실이 화면에서 사라진다.
    #[test]
    fn runner_summary_unreadable_store_shows_unknown_counts_and_reason() {
        let s = format_runner_summary(&json!({
            "running": true, "crashed": false,
            "ready_count": null, "running_count": null,
            "store_error": "db is locked", "list_failures": 0,
        }));
        assert_eq!(
            s,
            "runner: running (ready=? running=?) — task store unreadable: db is locked"
        );
    }

    /// 러너가 살아는 있는데 계속 못 읽는 상태 — `running: true` 만 보면 정상으로
    /// 보이므로 연속 실패 횟수를 같은 줄에 붙인다.
    #[test]
    fn runner_summary_reports_consecutive_list_failures() {
        let s = format_runner_summary(&json!({
            "running": true, "crashed": false, "ready_count": 2, "running_count": 1,
            "store_error": null, "list_failures": 9,
        }));
        assert_eq!(
            s,
            "runner: running (ready=2 running=1) — runner failed to read the task store 9x in \
             a row; no task is advancing"
        );
    }

    /// `terminal.spawn` 의 workspace-not-found 오류가 이 명령을 가리킨다 — 행에서
    /// `--workspace` 에 넣을 값을 바로 얻을 수 있어야 한다.
    #[test]
    fn workspace_row_includes_id() {
        let row = format_workspace_row(&json!({
            "id": 3, "name": "project-a", "active": false, "pane_count": 2, "mirror": false,
        }));
        assert_eq!(row, "project-a (id:3) (2 panes)");
    }

    /// mirror 워크스페이스는 구조 변경이 원격으로 forward 되어 로컬과 동작이 다르다 —
    /// 에이전트가 조작 전에 판별할 수 있어야 한다.
    #[test]
    fn workspace_row_marks_mirror() {
        let row = format_workspace_row(&json!({
            "id": 7, "name": "remote-ws", "active": false, "pane_count": 1, "mirror": true,
        }));
        assert_eq!(row, "remote-ws (id:7) [mirror] (1 panes)");
    }

    /// 이 호스트의 workflow workspace 는 `[workflow]` 로 표시한다. 그 칸이 없는 줄에는 표시가 없다.
    #[test]
    fn workspace_row_marks_the_workflow_workspace() {
        let row = format_workspace_row(&serde_json::json!({
            "id": 9, "name": "workflow", "active": false, "pane_count": 1, "workflow": true,
        }));
        assert_eq!(row, "workflow (id:9) [workflow] (1 panes)");
    }

    /// active 표시는 id 뒤, mirror 앞. 둘은 서로 다른 축이라 함께 붙을 수 있다.
    #[test]
    fn workspace_row_shows_active_and_mirror_together() {
        let row = format_workspace_row(&json!({
            "id": 2, "name": "ws", "active": true, "pane_count": 4, "mirror": true,
        }));
        assert_eq!(row, "ws (id:2) * [mirror] (4 panes)");
    }

    /// 구버전 호스트 응답처럼 `mirror` 가 없으면 없는 것으로 본다(마커 없음) —
    /// 필드 추가가 구버전 CLI/호스트 조합을 깨지 않는다.
    #[test]
    fn workspace_row_without_mirror_field_defaults_to_local() {
        let row = format_workspace_row(&json!({
            "id": 1, "name": "Workspace 1", "active": true, "pane_count": 2,
        }));
        assert_eq!(row, "Workspace 1 (id:1) * (2 panes)");
    }

    #[test]
    fn render_layout_nested_split_tree() {
        // vertical(L|R) 60:40 → [left leaf 396, right = horizontal(T|B) 50:50 of 417/418]
        let layout = json!({
            "type": "Split",
            "direction": "vertical",
            "ratio": 0.6,
            "first": { "type": "Leaf", "id": 396, "kind": "terminal" },
            "second": {
                "type": "Split",
                "direction": "horizontal",
                "ratio": 0.5,
                "first": { "type": "Leaf", "id": 417, "kind": "terminal" },
                "second": { "type": "Leaf", "id": 418, "kind": "markdown" },
            },
        });
        let mut out = Vec::new();
        render_layout(&layout, "        ", true, Some(417), &mut out);
        let expected = vec![
            "        └─ vertical (L|R) 60:40",
            "           ├─ surface:396 (terminal)",
            "           └─ horizontal (T|B) 50:50",
            "              ├─ surface:417 (terminal) *focus",
            "              └─ surface:418 (markdown)",
        ];
        assert_eq!(out, expected);
    }
}

//! `task-graph`·`workflow-get` 의 기본 출력. 호스트의 JSON `nodes`·`edges` 로 부모 ID 표를 만들고,
//! 순환과 runner 상태는 `--format dot` 처럼 stderr 에 쓴다. 저장된 workflow 실행(응답에 `run` 이
//! 있다)이면 job 표를 먼저 쓰고, task 표에 그 task 의 job 을 싣는다.

use std::collections::HashMap;

use anyhow::Result;
use serde_json::Value;

use super::parent_table::{self, IdOrder, TableRow};
use crate::out::{errln, out};

pub(crate) use super::parent_table::TABLE_FORMAT;

/// 호스트에 보낼 형식. 호스트에는 `json` 으로 요청해 호스트 버전과 무관하게 같은 표를 낸다.
pub(crate) fn ipc_format(format: &str) -> &str {
    if format == TABLE_FORMAT {
        "json"
    } else {
        format
    }
}

/// JSON 그래프 응답이면 표를 만든다. `nodes` 가 없는 응답이면 None.
fn table_body(result: &Value) -> Option<String> {
    let nodes = result.get("nodes")?.as_array()?;
    let mut parents: HashMap<&str, Vec<String>> = HashMap::new();
    let edges = result.get("edges").and_then(Value::as_array);
    for edge in edges.into_iter().flatten() {
        let from = edge.get("from").and_then(Value::as_str);
        let to = edge.get("to").and_then(Value::as_str);
        if let (Some(from), Some(to)) = (from, to) {
            parents.entry(to).or_default().push(from.to_string());
        }
    }
    let text = |node: &Value, key: &str| node.get(key).and_then(Value::as_str).map(str::to_string);
    let jobs = result.pointer("/run/jobs").and_then(Value::as_array);
    // task id → 그 task 의 job id. 실행 응답에만 있다.
    let job_of: HashMap<&str, &str> = jobs
        .into_iter()
        .flatten()
        .filter_map(|job| Some((job.get("id")?.as_str()?, job.get("task_ids")?.as_array()?)))
        .flat_map(|(job, tasks)| tasks.iter().filter_map(move |t| Some((t.as_str()?, job))))
        .collect();
    let rows = nodes
        .iter()
        .map(|node| {
            let id = text(node, "id").unwrap_or_default();
            let mut cells = vec![text(node, "name"), Some(state_label(node))];
            if jobs.is_some() {
                cells.push(job_of.get(id.as_str()).map(|job| job.to_string()));
            }
            TableRow {
                parents: parents.remove(id.as_str()).unwrap_or_default(),
                cells,
                id,
            }
        })
        .collect();
    let Some(jobs) = jobs else {
        return Some(parent_table::render(
            &["name", "state"],
            rows,
            IdOrder::Text,
        ));
    };
    let mut body = job_table(jobs);
    body.push('\n');
    body.push_str(&parent_table::render(
        &["name", "state", "job"],
        rows,
        IdOrder::Text,
    ));
    Some(body)
}

/// 실행의 job 표. id 는 job id, parents 는 `needs` 다. `note` 는 시작하지 않은 job 을 막은 선행 job,
/// 열린 job 이 기다리는 task, 다음 판정을 기다리는지를 적는다.
fn job_table(jobs: &[Value]) -> String {
    let text = |job: &Value, key: &str| job.get(key).and_then(Value::as_str).map(str::to_string);
    let names = |job: &Value, key: &str| -> Vec<String> {
        job.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    let rows = jobs
        .iter()
        .map(|job| TableRow {
            id: text(job, "id").unwrap_or_default(),
            parents: names(job, "needs"),
            cells: vec![
                text(job, "start_when"),
                text(job, "state"),
                Some(job_note(job)).filter(|note| !note.is_empty()),
            ],
        })
        .collect();
    parent_table::render(&["start_when", "state", "note"], rows, IdOrder::Text)
}

fn job_note(job: &Value) -> String {
    let pairs = |key: &str, name: &str| -> Vec<String> {
        job.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let who = entry.get(name)?.as_str()?;
                let state = entry.get("state")?.as_str()?;
                Some(format!("{who}({state})"))
            })
            .collect()
    };
    let mut notes = Vec::new();
    let blocking = pairs("not_started", "job");
    if !blocking.is_empty() {
        notes.push(format!("blocked by {}", blocking.join(",")));
    }
    let waiting = pairs("waiting_on", "task");
    if !waiting.is_empty() {
        notes.push(format!("waiting on {}", waiting.join(",")));
    }
    if job.get("judgment_pending").and_then(Value::as_bool) == Some(true) {
        notes.push("judgment pending".to_string());
    }
    if let Some(note) = resource_note(job) {
        notes.push(note);
    }
    notes.join("; ")
}

/// job 이 돌려주는 리소스. 종결 전에는 제출 때의 예상을, 종결 뒤에는 실제로 돌려준 것을 쓴다.
/// 예상과 다르게 돌려준 항목에는 `info` 가 있다는 표시를 붙인다.
fn resource_note(job: &Value) -> Option<String> {
    if let Some(returned) = job.pointer("/result/resources").and_then(Value::as_object) {
        let items: Vec<String> = returned
            .iter()
            .map(|(name, entry)| {
                let what = match entry.get("surface_id").and_then(Value::as_u64) {
                    Some(surface) if entry.get("error").is_none() => format!("surface {surface}"),
                    _ => "error".to_string(),
                };
                let info = if entry.get("info").is_some() {
                    " (see info)"
                } else {
                    ""
                };
                format!("{name}={what}{info}")
            })
            .collect();
        return Some(if items.is_empty() {
            "returned no resources".to_string()
        } else {
            format!("returned {}", items.join(", "))
        });
    }
    let declared = job.get("resources").and_then(Value::as_object)?;
    let items: Vec<String> = declared
        .iter()
        .map(|(name, plan)| {
            let expected = plan.get("expected").and_then(Value::as_str).unwrap_or("?");
            format!("{name}({expected})")
        })
        .collect();
    (!items.is_empty()).then(|| format!("returns {}", items.join(", ")))
}

/// 갈래에서 고르지 않아 건너뛴 task 는 실패 전파로 건너뛴 task 와 구분한다. DOT 라벨과 같은 문구다.
fn state_label(node: &Value) -> String {
    let skip_reason = node.pointer("/skip/reason").and_then(Value::as_str);
    let not_selected = skip_reason == Some("branch_not_selected");
    if not_selected {
        return "not selected".to_string();
    }
    node.get("state")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// JSON 그래프 응답이면 나눠 쓰고 true, 아니면 아무것도 쓰지 않고 false.
pub(super) fn write_table_response(result: &Value) -> Result<bool> {
    let Some(body) = table_body(result) else {
        return Ok(false);
    };
    out!("{body}")?;
    for note in super::graph_dot::graph_notes(result) {
        errln!("{note}");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn edges_become_parents_and_each_source_is_written_once() {
        let body = table_body(&json!({
            "format": "json",
            "nodes": [
                {"id": "t-c", "name": "merge", "state": "waiting", "skip": null},
                {"id": "t-a", "name": "one", "state": "succeeded", "skip": null},
                {"id": "t-b", "name": "two", "state": "ready", "skip": null}
            ],
            "edges": [
                {"from": "t-b", "to": "t-c", "kind": "depends_on"},
                {"from": "t-a", "to": "t-c", "kind": "depends_on"},
                {"from": "t-a", "to": "t-c", "kind": "binding"}
            ],
            "cycle": null
        }))
        .expect("graph response");
        assert_eq!(
            body,
            "| id | parents | name | state |\n\
             |---|---|---|---|\n\
             | t-a | - | one | succeeded |\n\
             | t-c | t-a,t-b | merge | waiting |\n\
             | t-b | - | two | ready |\n"
        );
    }

    #[test]
    fn a_run_response_writes_the_job_table_first_and_the_job_of_each_task() {
        let body = table_body(&json!({
            "format": "json",
            "nodes": [
                {"id": "review", "name": "review", "state": "failed", "skip": null},
                {"id": "check", "name": "check", "state": "running", "skip": null},
                {"id": "decide", "name": "decide", "state": "skipped", "skip": null}
            ],
            "edges": [],
            "run": {"jobs": [
                {"id": "issue_a", "needs": [], "start_when": "all_succeeded", "state": "failed",
                 "not_started": null, "task_ids": ["review"], "waiting_on": [],
                 "judgment_pending": true},
                {"id": "issue_b", "needs": [], "start_when": "all_succeeded", "state": "active",
                 "not_started": null, "task_ids": ["check"],
                 "waiting_on": [{"task": "check", "state": "running"}],
                 "judgment_pending": false},
                {"id": "merge", "needs": ["issue_b", "issue_a"], "start_when": "all_succeeded",
                 "state": "not_started",
                 "not_started": [{"job": "issue_a", "state": "failed"}],
                 "task_ids": ["decide"], "waiting_on": [], "judgment_pending": false}
            ]}
        }))
        .expect("graph response");
        assert_eq!(
            body,
            "| id | parents | start_when | state | note |\n\
             |---|---|---|---|---|\n\
             | issue_a | - | all_succeeded | failed | judgment pending |\n\
             | merge | issue_a,issue_b | all_succeeded | not_started | blocked by issue_a(failed) |\n\
             | issue_b | - | all_succeeded | active | waiting on check(running) |\n\
             \n\
             | id | parents | name | state | job |\n\
             |---|---|---|---|---|\n\
             | check | - | check | running | issue_b |\n\
             | decide | - | decide | skipped | merge |\n\
             | review | - | review | failed | issue_a |\n"
        );
    }

    #[test]
    fn a_task_on_an_unselected_branch_reads_not_selected() {
        let body = table_body(&json!({
            "nodes": [
                {"id": "a", "name": "n", "state": "skipped", "skip": {"reason": "branch_not_selected"}},
                {"id": "b", "name": "n", "state": "skipped", "skip": {"reason": "upstream_unavailable", "source": "x", "source_state": "failed"}}
            ],
            "edges": []
        }))
        .expect("graph response");
        assert!(body.contains("| a | - | n | not selected |\n"), "{body}");
        assert!(body.contains("| b | - | n | skipped |\n"), "{body}");
    }

    #[test]
    fn a_parent_outside_the_workflow_stays_in_the_cell() {
        let body = table_body(&json!({
            "nodes": [{"id": "a", "name": "n", "state": "ready"}],
            "edges": [{"from": "other-group", "to": "a", "kind": "depends_on"}]
        }))
        .expect("graph response");
        assert!(body.contains("| a | other-group | n | ready |\n"), "{body}");
    }

    #[test]
    fn an_empty_graph_is_the_two_header_lines() {
        assert_eq!(
            table_body(&json!({"nodes": [], "edges": []})).as_deref(),
            Some("| id | parents | name | state |\n|---|---|---|---|\n")
        );
    }

    #[test]
    fn a_response_without_nodes_is_left_to_the_json_printer() {
        assert!(table_body(&json!({"format": "dot", "dot": "digraph G {}"})).is_none());
    }

    #[test]
    fn only_the_table_format_is_rewritten_for_the_host() {
        assert_eq!(ipc_format("table"), "json");
        assert_eq!(ipc_format("json"), "json");
        assert_eq!(ipc_format("dot"), "dot");
    }

    #[test]
    fn the_job_note_shows_expected_resources_before_the_end_and_returned_ones_after() {
        let plan =
            json!({"worker": {"opened_by": "work", "closed_by": [], "expected": "on_paths"}});
        let open = json!({"resources": plan, "result": null});
        assert_eq!(job_note(&open), "returns worker(on_paths)");
        let done = json!({"resources": plan, "result": {"resources": {
            "worker": {"kind": "session", "surface_id": 42, "expected": false, "info": "x"},
            "spare": {"kind": "session", "expected": true, "error": {"message": "m"}, "info": "y"}}}});
        assert_eq!(
            job_note(&done),
            "returned spare=error (see info), worker=surface 42 (see info)"
        );
        let none = json!({"resources": plan, "result": {"resources": {}}});
        assert_eq!(job_note(&none), "returned no resources");
    }
}

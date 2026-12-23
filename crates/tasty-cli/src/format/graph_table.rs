//! `workflow-get` 의 기본 출력. 응답의 실행 보기로 job 표와 task 표를 만든다. task 는 실행 안의 자리이고
//! id 는 자리 id 다.

use std::collections::HashMap;

use serde_json::Value;

use super::parent_table::{self, IdOrder, TableRow};
use super::task_text;

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn items<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// 실행의 (job id, 자리). 정의에 적힌 순서다.
pub(super) fn slots(workflow: &Value) -> impl Iterator<Item = (&str, &Value)> {
    items(workflow, "jobs").flat_map(|job| {
        let id = job.get("id").and_then(Value::as_str).unwrap_or_default();
        items(job, "slots").map(move |slot| (id, slot))
    })
}

pub(super) fn body(result: &Value) -> String {
    let workflow = &result["workflow"];
    let mut parents: HashMap<&str, Vec<String>> = HashMap::new();
    // 앞 job 의 결과를 읽는 간선은 job 표의 parents 가 보인다.
    for edge in items(workflow, "edges") {
        let from = edge.pointer("/from/slot").and_then(Value::as_str);
        let to = edge.get("to").and_then(Value::as_str);
        if let (Some(from), Some(to)) = (from, to) {
            parents.entry(to).or_default().push(from.to_string());
        }
    }
    let rows = slots(workflow)
        .map(|(job, slot)| {
            let id = text(slot, "id").unwrap_or_default();
            TableRow {
                parents: parents.remove(id.as_str()).unwrap_or_default(),
                cells: vec![
                    Some(state_label(result, slot)),
                    Some(job.to_string()),
                    text(slot, "task_run"),
                    Some(slot_note(result, slot)),
                ],
                id,
            }
        })
        .collect();
    let mut body = ran_on_line(workflow).unwrap_or_default();
    body.push_str(&job_table(workflow));
    body.push('\n');
    body.push_str(&parent_table::render(
        &["state", "job", "task_run", "note"],
        rows,
        IdOrder::Text,
    ));
    body
}

/// 다른 머신에서 돌고 기록만 옮겨 온 실행이면 그 머신과 기록을 넣은 시각.
fn ran_on_line(workflow: &Value) -> Option<String> {
    let on = workflow.get("ran_on")?;
    let device = text(on, "device_id")?;
    let at = on.get("recorded_at").and_then(Value::as_u64)?;
    Some(format!("ran on: device {device} (recorded_at {at})\n\n"))
}

/// 실행의 job 표. id 는 job id, parents 는 `needs` 다. `note` 는 시작하지 않은 job 을 막은 앞 job 이다.
fn job_table(workflow: &Value) -> String {
    let rows = items(workflow, "jobs")
        .map(|job| {
            let blocking = job.pointer("/not_started/blocking");
            let blocking: Vec<String> = blocking
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|b| Some(format!("{}({})", text(b, "job")?, text(b, "state")?)))
                .collect();
            TableRow {
                id: text(job, "id").unwrap_or_default(),
                parents: items(job, "needs")
                    .filter_map(|need| need.as_str().map(str::to_string))
                    .collect(),
                cells: vec![
                    text(job, "start_when"),
                    text(job, "state"),
                    (!blocking.is_empty()).then(|| format!("blocked by {}", blocking.join(","))),
                ],
            }
        })
        .collect();
    parent_table::render(&["start_when", "state", "note"], rows, IdOrder::Text)
}

/// 자리가 요청한 task 실행의 보기.
fn task_run_of<'a>(result: &'a Value, slot: &Value) -> Option<&'a Value> {
    let run = slot.get("task_run")?.as_str()?;
    result.get("task_runs")?.get(run)
}

/// 자리의 상태. 요청한 task 실행이 있으면 그 실행의 지금 상태를, 갈래에서 고르지 않아 건너뛴 자리는
/// `not selected` 를 보인다.
pub(super) fn state_label(result: &Value, slot: &Value) -> String {
    let state = text(slot, "state").unwrap_or_default();
    match state.as_str() {
        "skipped"
            if slot.pointer("/skip/reason").and_then(Value::as_str)
                == Some("branch_not_selected") =>
        {
            "not selected".into()
        }
        "requested" => task_run_of(result, slot)
            .and_then(|run| run.pointer("/state/kind"))
            .and_then(Value::as_str)
            .map_or(state, str::to_string),
        _ => state,
    }
}

/// 상태만으로 알 수 없는 것: 저절로는 열리지 않는 자리, 건너뛰게 한 앞 자리, 대신한 자리가 성공한 실패,
/// 실패한 까닭, 부른 job 과 그 실행, 실행을 맡긴 머신.
fn slot_note(result: &Value, slot: &Value) -> String {
    let workflow = &result["workflow"];
    let is = |key: &str| slot.get(key).and_then(Value::as_bool) == Some(true);
    let mut notes = Vec::new();
    if let Some(job) = slot.pointer("/work/job").and_then(Value::as_str) {
        let id = slot.get("id");
        let runs: Vec<&str> = items(workflow, "children")
            .filter(|child| child.get("slot_id") == id)
            .filter_map(|child| child.get("run_id")?.as_str())
            .collect();
        notes.push(if runs.is_empty() {
            format!("calls {job}")
        } else {
            format!("calls {job}: {}", runs.join(","))
        });
    }
    if is("blocked") {
        notes.push("blocked".to_string());
    }
    if is("recovered") {
        notes.push("recovered".to_string());
    }
    if let Some(source) = slot.get("skip").and_then(|skip| text(skip, "source")) {
        let state = text(&slot["skip"], "source_state").unwrap_or_default();
        notes.push(format!("needs {source}({state})"));
    }
    if let Some(error) = slot.get("error").and_then(|error| text(error, "message")) {
        notes.push(error);
    }
    notes.extend(task_run_of(result, slot).and_then(task_text::machine_line));
    notes.join("; ")
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::*;

    /// 두 job 의 실행. `check` 는 도는 중이고 `decide` 의 job 은 열리지 않았다.
    pub(in crate::format) fn response() -> Value {
        json!({
            "workflow": {"run_id": "r1", "state": "open", "created_at": 1,
                "jobs": [
                    {"id": "issue", "needs": [], "start_when": "all_succeeded", "state": "active",
                     "slots": [
                        {"id": "review", "work": {"kind": "task", "task_id": "t", "version": "v"},
                         "on_failure": "fallback", "state": "failed", "task_run": "tr-1",
                         "error": {"stage": "execution", "message": "exited with 3"},
                         "recovered": true},
                        {"id": "check", "work": {"kind": "task", "task_id": "t", "version": "v"},
                         "on_failure": "abort", "state": "requested", "task_run": "tr-2"},
                        {"id": "late", "work": {"kind": "call", "job": "main"},
                         "on_failure": "abort", "state": "requested"},
                        {"id": "other", "work": {"kind": "task", "task_id": "t", "version": "v"},
                         "on_failure": "abort", "state": "skipped",
                         "skip": {"reason": "branch_not_selected"}}]},
                    {"id": "merge", "needs": ["issue"], "start_when": "all_succeeded",
                     "state": "not_started",
                     "not_started": {"blocking": [{"job": "issue", "state": "failed"}]},
                     "slots": [
                        {"id": "decide", "work": {"kind": "task", "task_id": "t", "version": "v"},
                         "on_failure": "abort", "state": "skipped",
                         "skip": {"reason": "job_not_started"}}]}],
                "edges": [
                    {"from": {"slot": "review"}, "to": "check", "kind": "depends_on"},
                    {"from": {"slot": "review"}, "to": "check", "kind": "binding"},
                    {"from": {"slot": "check"}, "to": "late", "kind": "fallback"},
                    {"from": {"slot": "check"}, "to": "other", "kind": "transition",
                     "selection": "not_selected"},
                    {"from": {"job": "issue"}, "to": "decide", "kind": "from_job"}],
                "children": [{"slot_id": "late", "round": 1, "run_id": "r2"}]},
            "task_runs": {"tr-1": {"state": {"kind": "failed", "error": "e"}},
                          "tr-2": {"state": {"kind": "running"}}},
            "runner": {"running": true}
        })
    }

    #[test]
    fn the_jobs_come_first_and_each_task_names_its_job_and_task_run() {
        assert_eq!(
            body(&response()),
            "| id | parents | start_when | state | note |\n\
             |---|---|---|---|---|\n\
             | issue | - | all_succeeded | active | - |\n\
             | merge | issue | all_succeeded | not_started | blocked by issue(failed) |\n\
             \n\
             | id | parents | state | job | task_run | note |\n\
             |---|---|---|---|---|---|\n\
             | decide | - | skipped | merge | - | - |\n\
             | review | - | failed | issue | tr-1 | recovered; exited with 3 |\n\
             | check | review | running | issue | tr-2 | - |\n\
             | late | check | requested | issue | - | calls main: r2 |\n\
             | other | check | not selected | issue | - | - |\n"
        );
    }

    #[test]
    fn a_task_given_to_another_machine_names_it() {
        let result = json!({"task_runs": {
            "tr-1": {"placed_on": {"machine": "leaf-a", "device_id": "d1"}}, "tr-2": {}}});
        let note = |run: &str| slot_note(&result, &json!({"id": "a", "task_run": run}));
        assert_eq!(note("tr-1"), "machine: leaf-a (device d1)");
        assert_eq!(note("tr-2"), "");
    }

    #[test]
    fn a_task_that_cannot_open_says_what_holds_it() {
        let workflow = json!({});
        let slot = json!({"id": "a", "state": "pending", "blocked": true});
        assert_eq!(slot_note(&workflow, &slot), "blocked");
        let slot = json!({"id": "a", "state": "skipped", "skip":
            {"reason": "upstream_unavailable", "source": "x", "source_state": "failed"}});
        assert_eq!(slot_note(&workflow, &slot), "needs x(failed)");
        assert_eq!(state_label(&json!({}), &slot), "skipped");
    }
}

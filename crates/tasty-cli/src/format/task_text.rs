//! `task-list`·`task-questions`·`task-get` 의 텍스트 출력. 응답의 task 실행 보기를 사람이 읽는 줄로 바꾼다.

use serde_json::Value;
use tasty_agent::task::input_wait::InputWait;
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::task::timing::Activity;

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// `state` 는 `{"kind": "...", ...}` 다.
fn state(card: &Value) -> &str {
    card.pointer("/state/kind")
        .and_then(Value::as_str)
        .unwrap_or("?")
}

/// 상태와 다른 세부 단계. 끝난 실행의 단계는 상태와 같다.
fn phase(card: &Value) -> Option<&str> {
    card.pointer("/activity/phase")
        .and_then(Value::as_str)
        .filter(|phase| *phase != state(card))
}

/// 고른 상태의 실행만 남긴 목록 응답. 고르지 않았으면 그대로다.
pub(super) fn with_states(result: &Value, states: &[String]) -> Value {
    let mut out = result.clone();
    if !states.is_empty()
        && let Some(tasks) = out.get_mut("tasks").and_then(Value::as_array_mut)
    {
        tasks.retain(|card| states.iter().any(|wanted| wanted == state(card)));
        out["total"] = Value::from(out["tasks"].as_array().map_or(0, Vec::len));
    }
    out
}

pub(super) fn list(result: &Value) -> Vec<String> {
    let tasks = result.get("tasks").and_then(Value::as_array);
    let rows: Vec<String> = tasks.into_iter().flatten().map(row).collect();
    if rows.is_empty() {
        return vec!["No tasks".into()];
    }
    rows
}

fn row(card: &Value) -> String {
    let id = text(card, "run_id").unwrap_or("?");
    let name = text(card, "name").unwrap_or("?");
    let state = state(card);
    match phase(card) {
        Some(phase) => format!("{state:<10} {id}  {name}  ({phase})"),
        None => format!("{state:<10} {id}  {name}"),
    }
}

fn now_ms() -> u64 {
    let now = tasty_utils::time::since_epoch(tasty_utils::time::now_system());
    now.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `task-questions` 응답. 질문마다 어느 task 가 얼마나 기다렸는지 한 줄, 그 아래에 질문·선택지·답할 명령이다.
pub(super) fn questions(result: &Value) -> Vec<String> {
    questions_at(result, now_ms())
}

fn questions_at(result: &Value, now_ms: u64) -> Vec<String> {
    let questions = result.get("questions").and_then(Value::as_array);
    let lines: Vec<String> = (questions.into_iter().flatten())
        .flat_map(|question| question_lines(question, now_ms))
        .collect();
    if lines.is_empty() {
        return vec!["No open questions".into()];
    }
    lines
}

fn handoff_line(handoff: &Value) -> Option<String> {
    let reason = text(handoff, "reason")?;
    let role = text(handoff, "role")?;
    let note = text(handoff, "note")
        .map(|s| format!(" ({s})"))
        .unwrap_or_default();
    Some(format!("handoff from {role}: {reason}{note}"))
}

fn question_lines(question: &Value, now_ms: u64) -> Vec<String> {
    let asked = &question["awaiting_input"];
    let since = asked["since"].as_u64().unwrap_or(now_ms);
    let place = match (text(question, "workflow_run_id"), text(question, "job")) {
        (Some(run), Some(job)) => format!("  [{run}/{job}]"),
        (Some(run), None) => format!("  [{run}]"),
        (None, _) => String::new(),
    };
    let owner = match text(&question["owner"], "role") {
        Some(role) => format!("agent {role}"),
        None => "user".to_string(),
    };
    let mut lines = vec![format!(
        "{}  {}{place}  {owner}  waiting {}",
        text(question, "run_id").unwrap_or("?"),
        text(question, "name").unwrap_or("?"),
        waited(now_ms.saturating_sub(since))
    )];
    lines.extend(handoff_line(&asked["handoff"]).map(|line| format!("  {line}")));
    let prompt = text(asked, "prompt").unwrap_or_default();
    lines.extend(prompt.lines().map(|line| format!("  {line}")));
    for choice in asked["choices"].as_array().into_iter().flatten() {
        let key = text(choice, "key").unwrap_or("?");
        lines.push(match text(choice, "label") {
            Some(label) => format!("  - {key} — {label}"),
            None => format!("  - {key}"),
        });
    }
    if let Some(deadline) = asked["deadline_ms"].as_u64() {
        lines.push(if deadline <= now_ms {
            "  deadline passed".to_string()
        } else {
            format!("  deadline in {}", waited(deadline - now_ms))
        });
    }
    lines.push(match text(asked, "answer_command") {
        Some(command) => format!("  answer with: {command}"),
        // 세션이 자기 화면에서 묻는 질문은 그 세션에 직접 답한다.
        None => match question["surface_id"].as_u64() {
            Some(surface) => format!("  answer in the session (surface {surface})"),
            None => "  answer in the session".to_string(),
        },
    });
    lines
}

/// 가장 큰 두 단위로 쓴 기간.
fn waited(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, hours, minutes) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{secs}s"),
        (0, 0, _) => format!("{minutes}m {}s", secs % 60),
        (0, _, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

/// `task-get` 응답 하나를 여러 줄로 쓴다.
pub fn detail(result: &Value) -> Vec<String> {
    detail_at(result, now_ms())
}

fn detail_at(result: &Value, now_ms: u64) -> Vec<String> {
    let card = &result["task"];
    let mut lines = vec![
        format!("id: {}", text(card, "run_id").unwrap_or("?")),
        format!("name: {}", text(card, "name").unwrap_or("?")),
        format!(
            "task: {}@{}",
            text(card, "task_id").unwrap_or("?"),
            text(card, "task_version").unwrap_or("?")
        ),
    ];
    if let Some(slot) = result.get("workflow").filter(|v| !v.is_null()) {
        lines.push(format!(
            "workflow: {} task {}",
            text(slot, "run_id").unwrap_or("?"),
            text(slot, "slot").unwrap_or("?")
        ));
    }
    // 실패는 error, 결과 불명은 reason 에 사유가 있다.
    let why = ["error", "reason"]
        .iter()
        .find_map(|key| text(&card["state"], key));
    lines.push(match why {
        Some(why) => format!("state: {} ({why})", state(card)),
        None => format!("state: {}", state(card)),
    });
    lines.extend(phase(card).map(|phase| phase_line(card, phase)));
    if let Some(activity) = read::<Activity>(card, "activity") {
        let timing = activity.timing(now_ms);
        lines.push(format!("waiting_ms: {}", timing.waiting_ms));
        lines.push(format!("executing_ms: {}", timing.executing_ms));
        lines.push(format!("unmeasured_ms: {}", timing.unmeasured_ms));
    }
    lines.extend(text(card, "attempt_id").map(|id| format!("attempt: {id}")));
    let revision = result.get("revision").and_then(Value::as_u64);
    lines.extend(revision.map(|revision| format!("revision: {revision}")));
    let command = |of: &Value| {
        let kind = text(of, "command_kind").unwrap_or("?");
        format!("{kind}: {}", text(of, "command_text").unwrap_or(""))
    };
    if together(card).next().is_none() {
        lines.push(format!("command: {}", command(card)));
    }
    lines.extend(together(card).map(|(id, one)| format!("command: {id}: {}", command(one))));
    lines.extend(machine_line(card));
    lines.extend(budget_line(card));
    lines.extend(session_line(card));
    lines.extend(input_lines(card, now_ms));
    lines.extend(text(card, "wait_closed").map(|why| format!("input wait closed: {why}")));
    let exit_code = card.get("exit_code").and_then(Value::as_i64);
    lines.extend(exit_code.map(|code| format!("exit_code: {code}")));
    lines.extend(together(card).filter_map(|(id, one)| {
        let code = one.get("exit_code").and_then(Value::as_i64)?;
        Some(format!("exit_code: {id}: {code}"))
    }));
    for key in ["output", "session"] {
        let value = result.get(key).filter(|v| !v.is_null());
        lines.extend(value.map(|value| format!("{key}: {value}")));
    }
    for (key, label) in [
        ("output_tail", "standard output"),
        ("error_tail", "standard error"),
    ] {
        // 잘린 것은 출력에만 있다. 끝부분까지 비웠어도 그 표시는 보인다.
        let cut = |of: &Value| {
            let of = Some(of).filter(|_| key == "output_tail")?;
            let dropped = of.get("output_dropped")?.as_u64()?;
            Some(format!("(truncated, {dropped} bytes dropped)"))
        };
        let (tail, mark) = (text(card, key), cut(card));
        if tail.is_some() || mark.is_some() {
            let mark = mark.map_or(String::new(), |mark| format!(" {mark}"));
            lines.push(format!("{label}{mark}:"));
            let shown = tail.unwrap_or_default().lines();
            lines.extend(shown.map(|line| format!("  {line}")));
        }
        let mut each = Vec::new();
        for (id, one) in together(card) {
            each.extend(cut(one).map(|mark| format!("  {id}: {mark}")));
            let shown = text(one, key).unwrap_or_default().lines();
            each.extend(shown.map(|line| format!("  {id}: {line}")));
        }
        if !each.is_empty() {
            lines.push(format!("{label}:"));
            lines.extend(each);
        }
    }
    lines
}

/// 한 머신에 함께 맡긴 실행이면 그 안의 task 마다의 보기.
fn together(card: &Value) -> impl Iterator<Item = (&String, &Value)> {
    let tasks = card.get("together").and_then(Value::as_object);
    tasks.into_iter().flatten()
}

fn read<T: serde::de::DeserializeOwned>(card: &Value, key: &str) -> Option<T> {
    let value = card.get(key).filter(|v| !v.is_null())?;
    serde_json::from_value(value.clone()).ok()
}

fn phase_line(card: &Value, phase: &str) -> String {
    // 재시도한 task 가 이전 회차의 프로세스 종료를 확인할 때까지 시작하지 않고 기다린다.
    if phase == "waiting_previous_attempt" {
        return format!(
            "phase: {phase} (starts after the previous attempt's processes are confirmed ended)"
        );
    }
    match read::<PostprocessPhase>(card, "postprocess") {
        Some(PostprocessPhase::Pending { run, .. } | PostprocessPhase::Started { run, .. }) => {
            format!("phase: {phase} (run {run})")
        }
        _ => format!("phase: {phase}"),
    }
}

/// 실행을 맡긴 머신. 다른 허브의 머신과 이름이 같을 수 있어 기기 ID 를 함께 보인다.
pub(super) fn machine_line(card: &Value) -> Option<String> {
    let placed = card.get("placed_on")?;
    let machine = text(placed, "machine")?;
    let device = text(placed, "device_id")?;
    Some(format!("machine: {machine} (device {device})"))
}

/// 예산 게이트가 미룬 까닭.
fn budget_line(card: &Value) -> Option<String> {
    let whys = card.pointer("/budget_wait/whys")?.as_array()?;
    let whys: Vec<&str> = whys.iter().filter_map(Value::as_str).collect();
    Some(format!("waiting for the budget: {}", whys.join(", ")))
}

/// agent task 의 지금 회차가 쓰는 세션.
fn session_line(card: &Value) -> Option<String> {
    let provider = text(card, "provider")?;
    let mut line = format!("agent session: {provider}");
    if let Some(surface) = card.get("surface_id").and_then(Value::as_u64) {
        line.push_str(&format!(" surface {surface}"));
    }
    if let Some(since) = card.get("awaiting_input_since").and_then(Value::as_u64) {
        line.push_str(&format!(", awaiting input since {since}"));
    }
    Some(line)
}

/// 열려 있는 입력 대기의 내용과 답할 명령.
fn input_lines(card: &Value, now_ms: u64) -> Vec<String> {
    let Some(wait) = read::<InputWait>(card, "input_wait") else {
        return Vec::new();
    };
    let mut lines = vec![format!(
        "awaiting input ({}): {}",
        wait.source.as_str(),
        wait.prompt
    )];
    if let Some(choices) = wait.choices {
        let shown: Vec<String> = choices
            .iter()
            .map(|choice| match &choice.label {
                Some(label) => format!("{} ({label})", choice.key),
                None => choice.key.clone(),
            })
            .collect();
        lines.push(format!("choices: {}", shown.join(", ")));
    }
    lines.extend(wait.deadline_ms.map(|deadline| {
        if deadline <= now_ms {
            format!("deadline: {deadline} (passed; the next write or runner tick fails the task)")
        } else {
            format!("deadline: {deadline}")
        }
    }));
    lines.extend(handoff_line(&card["input_wait"]["handoff"]));
    lines.extend(text(card, "answer_command").map(|command| format!("answer with: {command}")));
    lines
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn card(state: Value, phase: &str) -> Value {
        json!({"run_id": "tr-1", "task_id": "judge", "task_version": "v1", "name": "Judge",
            "state": state, "command_kind": "run", "command_text": "true",
            "activity": {"phase": phase, "start": 10, "end": null, "running": 30,
                         "executed": 5, "unknown_from": null}})
    }

    #[test]
    fn open_questions_show_what_is_asked_and_how_to_answer() {
        let run = json!({"run_id": "tr-1", "name": "review", "workflow_run_id": "wr-1",
            "job": "ship", "owner":{"kind":"agent","role":"qa"}, "awaiting_input": {"source": "node", "prompt": "Ship it?\nThe diff is small.",
                "since": 1_000, "choices": [{"key": "pass", "label": "Ship"}, {"key": "revise"}],
                "answer_command": "tasty agent task-answer --id tr-1"}});
        let free = json!({"run_id": "tr-2", "name": "build", "awaiting_input": {"source": "declared",
            "handoff":{"role":"qa","reason":"handed_over","note":"ask owner"}, "prompt": "Which one?", "since": 1_000, "deadline_ms": 191_000,
            "answer_command": "tasty agent task-answer --id tr-2"}});
        let provider = json!({"run_id": "tr-3", "name": "fix", "surface_id": 7,
            "awaiting_input": {"source": "provider", "since": 100_000}});
        let shown = super::questions_at(&json!({"questions": [run, free, provider]}), 131_000);
        assert_eq!(
            shown,
            [
                "tr-1  review  [wr-1/ship]  agent qa  waiting 2m 10s",
                "  Ship it?",
                "  The diff is small.",
                "  - pass — Ship",
                "  - revise",
                "  answer with: tasty agent task-answer --id tr-1",
                "tr-2  build  user  waiting 2m 10s",
                "  handoff from qa: handed_over (ask owner)",
                "  Which one?",
                "  deadline in 1m 0s",
                "  answer with: tasty agent task-answer --id tr-2",
                "tr-3  fix  user  waiting 31s",
                "  answer in the session (surface 7)",
            ]
        );
        let none = super::questions_at(&json!({"total": 0, "questions": []}), 1);
        assert_eq!(none, ["No open questions"]);
    }

    #[test]
    fn a_wait_is_written_in_its_two_largest_units() {
        for (secs, shown) in [
            (0, "0s"),
            (3_599, "59m 59s"),
            (3_600, "1h 0m"),
            (90_000, "1d 1h"),
        ] {
            assert_eq!(super::waited(secs * 1000), shown);
        }
    }

    #[test]
    fn a_row_shows_the_phase_only_when_it_says_more_than_the_state() {
        let running = card(json!({"kind": "running"}), "awaiting_input");
        assert_eq!(row(&running), "running    tr-1  Judge  (awaiting_input)");
        let done = card(json!({"kind": "succeeded"}), "succeeded");
        assert_eq!(row(&done), "succeeded  tr-1  Judge");
        assert_eq!(list(&json!({"total": 0, "tasks": []})), ["No tasks"]);
    }

    #[test]
    fn the_list_keeps_only_the_chosen_states() {
        let ready = card(json!({"kind": "ready"}), "ready");
        let failed = card(json!({"kind": "failed", "error": "e"}), "failed");
        let all = json!({"total": 2, "tasks": [ready, failed]});
        assert_eq!(with_states(&all, &[]), all);
        let kept = with_states(&all, &["failed".into(), "unknown".into()]);
        assert_eq!(kept, json!({"total": 1, "tasks": [failed]}));
    }

    #[test]
    fn detail_names_the_run_its_place_and_its_result() {
        let mut done = card(
            json!({"kind": "failed", "error": "exited with 3"}),
            "failed",
        );
        done["attempt_id"] = json!("tr-1.2");
        done["exit_code"] = json!(3);
        done["error_tail"] = json!("one\ntwo");
        done["activity"]["end"] = json!(50);
        let shown = detail_at(
            &json!({"task": done, "workflow": {"run_id": "r1", "slot": "judge"},
                "revision": 4, "output": {"ok": true}, "session": null}),
            1000,
        );
        assert_eq!(
            shown,
            [
                "id: tr-1",
                "name: Judge",
                "task: judge@v1",
                "workflow: r1 task judge",
                "state: failed (exited with 3)",
                "waiting_ms: 15",
                "executing_ms: 25",
                "unmeasured_ms: 0",
                "attempt: tr-1.2",
                "revision: 4",
                "command: run: true",
                "exit_code: 3",
                "output: {\"ok\":true}",
                "standard error:",
                "  one",
                "  two",
            ]
        );
    }

    #[test]
    fn detail_names_the_machine_the_run_was_given_to() {
        let mut run = card(json!({"kind": "running"}), "executing");
        assert_eq!(machine_line(&run), None);
        run["placed_on"] = json!({"machine": "leaf-a", "device_id": "d1"});
        let lines = detail_at(&json!({"task": run}), 0);
        assert!(
            lines.contains(&"machine: leaf-a (device d1)".to_string()),
            "{lines:?}"
        );
    }

    /// 함께 맡긴 실행은 맡기는 명령 대신 task 마다의 명령과 끝난 모양을 보인다.
    /// 잘린 출력은 얼마나 잘렸는지 보이고, 모두 비웠어도 줄이 남는다.
    #[test]
    fn detail_says_how_much_of_the_output_was_dropped() {
        for (tail, dropped, shown) in [
            (Some("end\n"), None, vec!["standard output:", "  end"]),
            (
                Some("end\n"),
                Some(9),
                vec!["standard output (truncated, 9 bytes dropped):", "  end"],
            ),
            (
                None,
                Some(9),
                vec!["standard output (truncated, 9 bytes dropped):"],
            ),
            (None, None, vec![]),
        ] {
            let mut run = card(json!({"kind": "failed", "error": "e"}), "failed");
            run["output_tail"] = json!(tail);
            run["output_dropped"] = json!(dropped);
            let lines = detail_at(&json!({"task": run}), 0);
            let command = lines.iter().position(|line| line.starts_with("command:"));
            assert_eq!(lines[command.unwrap() + 1..], shown);
        }
    }

    #[test]
    fn detail_shows_each_task_of_a_run_that_was_placed_together() {
        let mut run = card(json!({"kind": "succeeded"}), "finished");
        run["command_kind"] = json!("custom");
        run["command_text"] = json!("ipc: machines.run");
        run["together"] = json!({
            "a": {"command_kind": "run", "command_text": "make", "exit_code": 0},
            "b": {"command_kind": "run", "command_text": "make test", "exit_code": 3,
                "error_tail": "Run exited with code 3", "output_tail": "one\ntwo\n",
                "output_dropped": 5},
            "c": {"command_kind": "run", "command_text": "make doc", "exit_code": 1,
                "output_dropped": 80}});
        let lines = detail_at(&json!({"task": run}), 0);
        let from = lines.iter().position(|line| line.starts_with("command:"));
        assert_eq!(
            lines[from.unwrap()..],
            [
                "command: a: run: make",
                "command: b: run: make test",
                "command: c: run: make doc",
                "exit_code: a: 0",
                "exit_code: b: 3",
                "exit_code: c: 1",
                "standard output:",
                "  b: (truncated, 5 bytes dropped)",
                "  b: one",
                "  b: two",
                "  c: (truncated, 80 bytes dropped)",
                "standard error:",
                "  b: Run exited with code 3",
            ]
        );
    }

    #[test]
    fn detail_shows_what_an_input_wait_asks_and_the_command_that_answers_it() {
        let mut waiting = card(json!({"kind": "running"}), "awaiting_input");
        waiting["input_wait"] = json!({"wait_id": "1.1", "source": "node", "prompt": "Ship it?",
            "choices": [{"key": "pass", "label": "Ship"}, {"key": "revise"}],
            "opened_at": 5, "deadline_ms": 90});
        waiting["answer_command"] = json!("tasty agent task-answer --id tr-1 --wait-id 1.1");
        assert_eq!(
            input_lines(&waiting, 90),
            [
                "awaiting input (node): Ship it?",
                "choices: pass (Ship), revise",
                "deadline: 90 (passed; the next write or runner tick fails the task)",
                "answer with: tasty agent task-answer --id tr-1 --wait-id 1.1",
            ]
        );
        assert_eq!(input_lines(&waiting, 89)[2], "deadline: 90");
        assert!(input_lines(&card(json!({"kind": "running"}), "executing"), 0).is_empty());
    }

    #[test]
    fn detail_shows_the_session_the_budget_and_the_postprocess_run() {
        let mut shown = card(json!({"kind": "running"}), "retry_wait");
        assert_eq!(phase_line(&shown, "retry_wait"), "phase: retry_wait");
        shown["postprocess"] = json!({"state": "pending", "run": 2, "not_before_ms": 9});
        assert_eq!(
            phase_line(&shown, "retry_wait"),
            "phase: retry_wait (run 2)"
        );
        assert_eq!(session_line(&shown), None);
        shown["provider"] = json!("claude");
        shown["surface_id"] = json!(12);
        shown["awaiting_input_since"] = json!(5);
        assert_eq!(
            session_line(&shown).as_deref(),
            Some("agent session: claude surface 12, awaiting input since 5")
        );
        shown["budget_wait"] =
            json!({"task_id": "tr-1", "whys": ["insufficient_cpu", "protected_for"]});
        assert_eq!(
            budget_line(&shown).as_deref(),
            Some("waiting for the budget: insufficient_cpu, protected_for")
        );
    }
}

//! 네트워크로 넘긴 제출의 표시: 제출한 자리의 표준 오류 안내와 `tool network pending`의 요약.

use serde_json::{Value, json};
use tasty_i18n::{t, t_fmt};

/// 정의와 입력이 든 항목의 종류: 네트워크로 넘긴 제출과 로컬 실행의 기록.
const WITH_DEFINITION: [&str; 2] = ["submission", "local_run"];

/// 제출의 답이 넘김 대기면 그 안내. 표준 출력의 JSON은 그대로 두고 표준 오류에 쓴다. 제출한 머신이
/// 네트워크에 속해 있지 않으면 경고를 더한다.
pub(crate) fn notice(answer: &Value) -> Option<String> {
    // task-handoff 의 handed_over 는 성공 여부를 담은 bool 이다.
    answer.get("handed_over")?.as_object()?;
    let key = answer["request_key"].as_str().unwrap_or_default();
    let mut lines = vec![t_fmt("cli.handed_over.waiting", key)];
    if answer["in_network"] == json!(false) {
        for warning in ["cli.handed_over.on_hold", "cli.handed_over.taken_on_join"] {
            lines.push(t(warning).to_string());
        }
        let item = answer["handed_over"]["seq"].to_string();
        lines.push(t_fmt("cli.handed_over.run_here", &item));
    }
    Some(lines.join("\n"))
}

/// `network.pending`의 답에서 제출과 로컬 실행 기록의 정의와 입력, 결과를 빼고 이름과 요청 키를 항목에 바로 적는다. 본문의
/// 나머지와 다른 종류의 항목은 그대로다.
pub(crate) fn pending(answer: &Value) -> Value {
    let mut shown = answer.clone();
    for list in ["/items", "/received/waiting", "/received/handled"] {
        let items = shown.pointer_mut(list).and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            summarize(item);
        }
    }
    shown
}

fn summarize(item: &mut Value) {
    if !item["kind"]
        .as_str()
        .is_some_and(|kind| WITH_DEFINITION.contains(&kind))
    {
        return;
    }
    let Some(body) = item.get_mut("body").and_then(Value::as_object_mut) else {
        return;
    };
    let workflow = body.remove("workflow");
    let key = body.remove("key");
    body.remove("inputs");
    body.remove("run");
    if body.is_empty()
        && let Some(item) = item.as_object_mut()
    {
        item.remove("body");
    }
    if let Some(workflow) = workflow {
        item["name"] = workflow["name"].clone();
    }
    if let Some(key) = key {
        item["request_key"] = key;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handed(in_network: bool) -> Value {
        json!({"handed_over": {"origin": "ab", "seq": 3}, "in_network": in_network,
            "request_key": "k-1", "name": "build", "warnings": [], "jobs": []})
    }

    #[test]
    fn handing_a_question_to_the_user_is_not_a_network_submission() {
        for changed in [true, false] {
            assert_eq!(notice(&json!({"handed_over": changed})), None);
        }
    }

    #[test]
    fn a_handed_over_answer_names_the_request_key() {
        tasty_i18n::init("en");
        let text = notice(&handed(true)).expect("notice");
        assert_eq!(text, t_fmt("cli.handed_over.waiting", "k-1"));
        assert!(text.contains("k-1"), "{text}");
    }

    #[test]
    fn outside_a_network_three_warnings_follow() {
        tasty_i18n::init("en");
        let text = notice(&handed(false)).expect("notice");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert!(lines[1..].iter().all(|line| line.starts_with("Warning: ")));
        assert!(
            lines[3].contains("`tasty tool network pending run-local 3`"),
            "{text}"
        );
    }

    #[test]
    fn a_run_or_a_dry_run_gets_no_notice() {
        assert_eq!(notice(&json!({"run_id": "r", "request_key": "k"})), None);
        assert_eq!(notice(&json!({"valid": true, "jobs": []})), None);
    }

    #[test]
    fn pending_shows_the_name_key_and_state_of_a_submission() {
        let body = json!({"key": "k-1", "inputs": {"token": "s"},
            "workflow": {"name": "build", "jobs": []}});
        let result = json!({"kind": "workflow", "body": {"key": "k-2"}, "state": "not_asked"});
        let refused = json!({"key": "k-3", "refused": "no such pool"});
        let shown = pending(&json!({
            "items": [{"kind": "submission", "seq": 3, "state": "not_taken", "body": body}, result],
            "received": {
                "waiting": [{"kind": "submission", "body": body}],
                "handled": [{"kind": "submission", "body": refused}],
            },
        }));
        assert_eq!(
            shown["items"][0],
            json!({"kind": "submission", "seq": 3, "state": "not_taken",
                "name": "build", "request_key": "k-1"})
        );
        assert_eq!(shown["items"][1], result);
        assert_eq!(shown["received"]["waiting"][0]["name"], "build");
        assert_eq!(
            shown["received"]["handled"][0],
            json!({"kind": "submission", "request_key": "k-3",
                "body": {"refused": "no such pool"}})
        );
        // 마스터가 아니면 받은 항목이 없다.
        let leaf = json!({"items": [], "received": null});
        assert_eq!(pending(&leaf), leaf);
    }
}

//! `workflow-submit`·`workflow-run` 의 요청 만들기: 정의 파일 읽기, 입력 값 모으기, 멱등 키.
//!
//! 정의는 적힌 그대로 보낸다. 직접 적은 task 를 저장하고 id 로 가리킨 task 의 판을 정하는 것은 호스트가
//! 한다. 이름으로 가리킨 하위 정의만 보관함에서 읽어 그 자리에 넣는다.

use super::{put_caller_surface, with_element_inputs};
use crate::commands::agent::{QuestionOptions, RunInputs};

/// 제출할 정의가 어디에 있는가.
#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    /// 정의 파일(`-` 는 표준 입력).
    File(&'a str),
    /// 저장한 정의 `이름[@버전]`.
    Stored(&'a str),
}

/// 실행 정의를 읽어 제출이나 검증 요청으로 만든다. 저장한 파일은 고쳐 쓰지 않는다.
pub(super) fn workflow_submit(
    dry_run: bool,
    source: Source<'_>,
    run: &RunInputs,
    questions: &QuestionOptions,
) -> (&'static str, serde_json::Value) {
    let mut workflow = match source {
        Source::File(file) => read_json_file(file),
        Source::Stored(reference) => load_stored(reference),
    };
    if let Err(e) = place_called_definitions(&mut workflow, &mut Vec::new(), &load_stored) {
        fail(&e);
    }
    let mut p = serde_json::json!({ "workflow": workflow });
    put_run_inputs(&mut p, run);
    if !questions.answerer.is_empty() {
        p["answerers"] = questions.answerer.iter().cloned().collect();
    }
    if let Some(ms) = questions.answer_handoff_ms {
        p["answer_handoff_ms"] = ms.into();
    }
    put_caller_surface(&mut p);
    let method = if dry_run {
        "agent.workflow_validate"
    } else {
        "agent.workflow_submit"
    };
    (method, p)
}

/// 입력 값과 `--best-effort` 를 요청에 싣는다. 같은 이름을 여러 옵션으로 주면 JSON 값이 남는다.
pub(super) fn put_run_inputs(p: &mut serde_json::Value, run: &RunInputs) {
    let mut values = serde_json::Map::new();
    for (name, value) in text_inputs(&run.inputs, &run.file_inputs) {
        values.insert(name, serde_json::Value::from(value));
    }
    values.extend(with_element_inputs(
        &run.json_inputs,
        &run.pool_inputs,
        &run.element_inputs,
    ));
    if !values.is_empty() {
        p["inputs"] = serde_json::Value::Object(values);
    }
    if run.best_effort {
        p["durability"] = serde_json::Value::from("best_effort");
    }
}

/// `--input` 값 뒤에 `--input-file` 이 가리킨 파일의 글을 문자열 입력으로 잇는다. 파일은 지금 읽고,
/// 읽지 못하거나 UTF-8 이 아니면 알리고 끝낸다. 같은 이름을 둘 다 주면 파일의 글이 남는다.
fn text_inputs(inputs: &[(String, String)], files: &[(String, String)]) -> Vec<(String, String)> {
    let mut all = inputs.to_vec();
    for (name, path) in files {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
            crate::out::errln!(
                "{}",
                tasty_i18n::t_args(
                    "cli.agent.flag_file_read_failed",
                    &[path, "--input-file", &e.to_string()]
                )
            );
            std::process::exit(1);
        });
        all.push((name.clone(), text));
    }
    all
}

/// JSON 파일(`-` 는 표준 입력)을 읽는다. 읽지 못하거나 JSON 이 아니면 알리고 끝낸다.
pub(crate) fn read_json_file(file: &str) -> serde_json::Value {
    let text = if file == "-" {
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf).map(|_| buf)
    } else {
        std::fs::read_to_string(file)
    };
    let text = text.unwrap_or_else(|e| {
        crate::out::errln!(
            "{}",
            tasty_i18n::t_args(
                "cli.agent.flag_file_read_failed",
                &[file, "<file>", &e.to_string()]
            )
        );
        std::process::exit(1);
    });
    serde_json::from_str(&text).unwrap_or_else(|e| {
        crate::out::errln!(
            "{}",
            tasty_i18n::t_fmt2("cli.agent.flag_not_json", "<file>", &e.to_string())
        );
        std::process::exit(1);
    })
}

fn fail(error: &str) -> ! {
    crate::out::errln!(
        "{}",
        tasty_i18n::t_fmt("cli.agent.workflow_def_error", error)
    );
    std::process::exit(1)
}

/// 저장한 정의 `이름[@버전]` 을 읽는다. 자리마다 task id 가 적혀 있다. 없거나 틀렸으면 알리고 끝낸다.
fn load_stored(reference: &str) -> serde_json::Value {
    use crate::local::workflow_defs as defs;
    let loaded = defs::library_dir()
        .ok_or_else(|| anyhow::anyhow!("{}", tasty_i18n::t("cli.agent.workflow_def_no_home")))
        .and_then(|root| defs::resolve(&root, reference))
        .and_then(|stored| defs::load(&stored));
    loaded.unwrap_or_else(|e| fail(&e.to_string()))
}

/// `workflow-submit` 의 멱등 키. 주지 않으면 이 호출의 새 키를 만든다.
pub(crate) fn workflow_submit_key(given: Option<&str>) -> String {
    if let Some(k) = given {
        return k.to_string();
    }
    let nanos = tasty_utils::time::since_epoch(tasty_utils::time::now_system())
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("workflow-submit-{}-{nanos}", std::process::id())
}

/// 자리의 `call.definition` 이 저장한 정의의 이름이면 그 정의를 읽어 넣는다. 넣은 정의 안의 호출도 같다.
/// 자기 자신으로 돌아오는 이름은 거절한다.
fn place_called_definitions(
    workflow: &mut serde_json::Value,
    stack: &mut Vec<String>,
    read: &dyn Fn(&str) -> serde_json::Value,
) -> Result<(), String> {
    let jobs = workflow
        .get_mut("jobs")
        .and_then(|jobs| jobs.as_array_mut());
    for job in jobs.into_iter().flatten() {
        let slots = job
            .pointer_mut("/graph/tasks")
            .and_then(|slots| slots.as_array_mut());
        for slot in slots.into_iter().flatten() {
            let Some(called) = slot.pointer_mut("/call/definition") else {
                continue;
            };
            let Some(name) = called.as_str().map(str::to_owned) else {
                place_called_definitions(called, stack, read)?;
                continue;
            };
            if stack.contains(&name) {
                return Err(format!(
                    "workflow reference cycle: {} -> {name}",
                    stack.join(" -> ")
                ));
            }
            *called = read(&name);
            stack.push(name);
            place_called_definitions(called, stack, read)?;
            stack.pop();
        }
    }
    Ok(())
}

#[test]
fn a_called_definition_named_by_reference_is_placed_and_a_cycle_is_refused() {
    use serde_json::json;
    let calls = |definition: serde_json::Value| {
        json!({"jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "c", "call": {"definition": definition, "job": "main"}}]}}]})
    };
    let leaf = json!({"jobs": [{"id": "main", "graph": {"tasks": [{"id": "a", "task": "t"}]}}]});
    // 직접 적은 하위 정의 안의 이름도 찾아 넣는다.
    let mut body = calls(calls(json!("nested@1")));
    place_called_definitions(&mut body, &mut Vec::new(), &|name| {
        assert_eq!(name, "nested@1");
        leaf.clone()
    })
    .unwrap();
    assert_eq!(body, calls(calls(leaf.clone())));
    let mut looping = calls(json!("a"));
    let refused = place_called_definitions(&mut looping, &mut Vec::new(), &|name| {
        calls(json!(if name == "a" { "b" } else { "a" }))
    })
    .unwrap_err();
    assert!(refused.contains("a -> b -> a"), "{refused}");
}

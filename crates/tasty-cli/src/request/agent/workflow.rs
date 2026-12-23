//! `workflow-submit`·`workflow-run` 의 요청 만들기: 정의 파일 읽기, 입력 값 모으기, 멱등 키.

use super::put_caller_surface;

pub(super) fn workflow_submit(
    dry_run: bool,
    file: &str,
    inputs: &[(String, String)],
    json_inputs: &[(String, serde_json::Value)],
    task: Option<&str>,
) -> (&'static str, serde_json::Value) {
    let (method, mut p) = build_workflow_submit_params(file, inputs, json_inputs, task);
    if let Some(task) = task {
        p["task"] = serde_json::Value::from(task);
    }
    (
        if dry_run {
            "agent.workflow_validate"
        } else {
            method
        },
        p,
    )
}

/// `--input` 값 뒤에 `--input-file` 이 가리킨 파일의 글을 문자열 입력으로 잇는다. 파일은 지금 읽고,
/// 읽지 못하거나 UTF-8 이 아니면 알리고 끝낸다. 같은 이름을 둘 다 주면 파일의 글이 남는다.
pub(super) fn text_inputs(
    inputs: &[(String, String)],
    files: &[(String, String)],
) -> Vec<(String, String)> {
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

/// 저장한 정의 `이름[@버전]` 의 파일 경로. 없으면 알리고 끝낸다.
pub(super) fn stored_definition(reference: &str) -> String {
    let found = crate::local::workflow_defs::library_dir()
        .ok_or_else(|| anyhow::anyhow!("{}", tasty_i18n::t("cli.agent.workflow_def_no_home")))
        .and_then(|root| crate::local::workflow_defs::resolve(&root, reference));
    match found {
        Ok(stored) => stored.path.to_string_lossy().into_owned(),
        Err(e) => {
            crate::out::errln!(
                "{}",
                tasty_i18n::t_fmt("cli.agent.workflow_def_error", &e.to_string())
            );
            std::process::exit(1);
        }
    }
}

/// `workflow-submit`: 파일(`-` 는 표준 입력)의 실행 정의를 읽고 이름으로 가리킨 정의를 그 내용으로 바꾼다.
fn build_workflow_submit_params(
    file: &str,
    inputs: &[(String, String)],
    json_inputs: &[(String, serde_json::Value)],
    only_task: Option<&str>,
) -> (&'static str, serde_json::Value) {
    let mut workflow = read_json_file(file);
    // A standalone task must not try to resolve libraries used only by unrelated jobs.
    if let Some(name) = only_task {
        if let Some(decls) = workflow.get_mut("tasks").and_then(|v| v.as_object_mut()) {
            decls.retain(|key, _| key == name);
        }
        if let Some(root) = workflow.as_object_mut() {
            root.remove("jobs");
        }
    }
    let mut stack = Vec::new();
    if let Err(e) = prepare_definition(&mut workflow, &mut stack, &|name| {
        read_json_file(&stored_definition(name))
    }) {
        crate::out::errln!("{}", tasty_i18n::t_fmt("cli.agent.workflow_def_error", &e));
        std::process::exit(1)
    }
    let mut p = serde_json::json!({ "workflow": workflow });
    // 같은 이름을 둘 다 주면 뒤에 넣는 JSON 값이 남는다.
    let mut values = serde_json::Map::new();
    for (name, value) in inputs {
        values.insert(name.clone(), serde_json::Value::from(value.as_str()));
    }
    for (name, value) in json_inputs {
        values.insert(name.clone(), value.clone());
    }
    if !values.is_empty() {
        p["inputs"] = serde_json::Value::Object(values);
    }
    put_caller_surface(&mut p);
    ("agent.workflow_submit", p)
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

// Resolve references in the submitting CLI's library. The runner receives a self-contained
// definition.
fn prepare_definition(
    workflow: &mut serde_json::Value,
    stack: &mut Vec<String>,
    read: &impl Fn(&str) -> serde_json::Value,
) -> Result<(), String> {
    let mut prepare = |task: &mut serde_json::Value| -> Result<(), String> {
        if task.pointer("/command/kind").and_then(|v| v.as_str()) != Some("workflow") {
            return Ok(());
        }
        let Some(def) = task.pointer_mut("/command/definition") else {
            return Ok(());
        };
        if let Some(name) = def.as_str() {
            if stack.iter().any(|n| n == name) {
                return Err(format!(
                    "workflow reference cycle: {} -> {name}",
                    stack.join(" -> ")
                ));
            }
            stack.push(name.to_owned());
            *def = read(name);
            prepare_definition(def, stack, read)?;
            stack.pop();
        } else if def.is_object() {
            prepare_definition(def, stack, read)?;
        }
        Ok(())
    };
    if let Some(decls) = workflow.get_mut("tasks").and_then(|d| d.as_object_mut()) {
        for task in decls.values_mut() {
            prepare(task)?;
        }
    }
    for job in workflow
        .get_mut("jobs")
        .and_then(|d| d.as_array_mut())
        .into_iter()
        .flatten()
    {
        for task in job
            .pointer_mut("/graph/tasks")
            .and_then(|d| d.as_array_mut())
            .into_iter()
            .flatten()
        {
            prepare(task)?;
        }
    }
    Ok(())
}

#[test]
fn nested_workflow_references_are_resolved_and_cycles_reported() {
    use serde_json::json;
    let root = json!({"jobs":[{"graph":{"tasks":[{"command":{"kind":"workflow","definition":"nested@1"}}]}}]});
    let mut body = root.clone();
    prepare_definition(&mut body, &mut vec![], &|name| {
        assert_eq!(name, "nested@1");
        json!({"tasks":{"work":{"command":{"kind":"run","command":["true"]}}}})
    })
    .unwrap();
    assert_eq!(
        body.pointer("/jobs/0/graph/tasks/0/command/definition/tasks/work/command"),
        Some(&json!({"kind":"run","command":["true"]}))
    );
    assert!(
        prepare_definition(&mut root.clone(), &mut vec![], &|_| root.clone())
            .unwrap_err()
            .contains("cycle")
    );
}

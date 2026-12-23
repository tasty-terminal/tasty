//! `workflow-submit`·`workflow-run` 의 요청 만들기: 정의 파일 읽기, 입력 값 모으기, 멱등 키.

use super::put_caller_surface;

/// 제출할 정의가 어디에 있는가.
#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    /// 정의 파일(`-` 는 표준 입력).
    File(&'a str),
    /// 저장한 정의 `이름[@버전]`.
    Stored(&'a str),
}

pub(super) fn workflow_submit(
    dry_run: bool,
    source: Source<'_>,
    inputs: &[(String, String)],
    json_inputs: &[(String, serde_json::Value)],
    task: Option<&str>,
) -> (&'static str, serde_json::Value) {
    let (method, p) = build_workflow_submit_params(source, inputs, json_inputs, task);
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

/// 정의의 task 참조를 내용으로 푼다. 엔진은 task 내용이 자리에 적힌 정의를 받는다.
fn with_task_content(mut definition: serde_json::Value) -> serde_json::Value {
    use crate::local::workflow_defs as defs;
    match defs::extract::resolve(&mut definition, &task_content) {
        Ok(()) => definition,
        Err(error) => fail(&defs::invalid_at(error)),
    }
}

/// task id 의 지금 판 내용.
fn task_content(id: &str) -> Result<serde_json::Value, String> {
    let root = crate::local::workflow_defs::task_library().map_err(|e| e.to_string())?;
    tasty_agent::task_def::files::find(&root, id, None)
        .and_then(|stored| tasty_agent::task_def::files::read(&stored))
        .map_err(|e| crate::local::task_defs::task_error(&e))
}

/// `--task` 로 하나만 실행할 task 를 정의의 `tasks` 에 남기고 job 을 뺀다. 돌려주는 값은 엔진에 보낼
/// 선언 이름이다.
///
/// 정의에 그 이름의 선언이 있으면 그것이다. 없으면 바깥 정의의 job 자리가 가리키는 task 가운데 자리 id,
/// task id, `name` 가운데 하나가 `wanted` 인 것을 쓴다(저장한 정의에는 `tasks` 가 없다). `wanted` 가
/// 선언 이름으로 쓸 수 없는 글이면 task id 를 선언 이름으로 쓴다.
fn keep_only_task(workflow: &mut serde_json::Value, wanted: &str) -> String {
    let mut key = wanted.to_string();
    let declared = workflow
        .get("tasks")
        .and_then(|v| v.as_object())
        .is_some_and(|decls| decls.contains_key(wanted));
    if declared {
        // A standalone task must not try to resolve libraries used only by unrelated jobs.
        if let Some(decls) = workflow.get_mut("tasks").and_then(|v| v.as_object_mut()) {
            decls.retain(|key, _| key == wanted);
        }
    } else {
        let mut matched = std::collections::BTreeMap::new();
        for (slot, id) in crate::local::workflow_defs::extract::job_tasks(workflow) {
            let content = task_content(&id).unwrap_or_else(|e| fail(&e));
            let name = content.get("name").and_then(|n| n.as_str());
            if slot == wanted || id == wanted || name == Some(wanted) {
                matched.insert(id, content);
            }
        }
        if matched.len() > 1 {
            let ids: Vec<&str> = matched.keys().map(String::as_str).collect();
            fail(&tasty_i18n::t_fmt2(
                "cli.agent.workflow_task_ambiguous",
                wanted,
                &ids.join(", "),
            ));
        }
        if let Some((id, content)) = matched.pop_first() {
            if !tasty_agent::task_def::valid_task_id(&key) {
                key = id;
            }
            workflow["tasks"] = serde_json::json!({ key.as_str(): content });
        }
    }
    if let Some(root) = workflow.as_object_mut() {
        root.remove("jobs");
    }
    key
}

/// 실행 정의를 읽어 엔진이 받는 모양으로 만든다: task 참조를 내용으로 풀고, 이름으로 가리킨 정의를 그
/// 내용으로 바꾼다. 저장한 파일은 고쳐 쓰지 않는다.
fn build_workflow_submit_params(
    source: Source<'_>,
    inputs: &[(String, String)],
    json_inputs: &[(String, serde_json::Value)],
    only_task: Option<&str>,
) -> (&'static str, serde_json::Value) {
    let mut workflow = match source {
        Source::File(file) => read_json_file(file),
        Source::Stored(reference) => load_stored(reference),
    };
    let only_task = only_task.map(|wanted| keep_only_task(&mut workflow, wanted));
    let mut workflow = with_task_content(workflow);
    let mut stack = Vec::new();
    if let Err(e) = prepare_definition(&mut workflow, &mut stack, &|name| {
        with_task_content(load_stored(name))
    }) {
        fail(&e);
    }
    let mut p = serde_json::json!({ "workflow": workflow });
    if let Some(task) = only_task {
        p["task"] = serde_json::Value::from(task);
    }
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

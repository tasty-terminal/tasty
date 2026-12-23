//! workflow 정의 안에 적힌 task 를 꺼내 task id 참조로 바꾸고, 참조를 다시 내용으로 푼다.
//!
//! 저장된 정의에서 job 의 task 자리는 `{"id", "task": "<task id>", "bindings", "depends_on",
//! "on_failure", "transitions"}` 다. 자리에 내용을 직접 적었거나(`task` 에 object, 또는 자리에 `command`
//! 등을 바로), 최상위 `tasks` 에 선언하고 `use` 로 가리킨 정의는 [`extract`] 가 내용을 꺼내 참조로 바꾼다.
//! 꺼낸 내용은 내용에서 만든 id 를 받는다. 선언의 이름은 내용의 `name` 이 된다. 정의의 `types` 에 있는
//! 타입을 이름으로 썼으면 내용에는 그 타입을 풀어 적는다.
//!
//! 다른 task 나 workflow 를 가리키는 내용(하위 workflow 호출, `reduce`, 다른 task 의 세션을 쓰는 agent
//! task)은 task 정의가 될 수 없어 자리에 그대로 남는다. 하위 호출이 품은 정의 안의 task 는 같은 규칙으로
//! 꺼낸다.
//!
//! 실행하는 쪽은 내용이 자리에 직접 적힌 정의를 받으므로, 제출 전에 [`resolve`] 가 참조를 내용으로 푼다.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};
use tasty_agent::task_def::{self, CONTENT_KEYS, Refusal};
use tasty_i18n::{t, t_fmt};

use crate::local::task_defs::{refusal, task_error};

/// 오류 문구와 정의 안의 위치(JSON Pointer).
pub type Located = (String, String);

/// inline fallback 정의에서 task 내용인 키.
const FALLBACK_CONTENT_KEYS: [&str; 3] = ["name", "command", "metadata"];

/// 정의에서 꺼낸 task 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Extracted {
    pub id: String,
    pub content: Value,
}

/// 꺼내기의 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct Extraction {
    /// 내용이 참조로 바뀐 정의.
    pub definition: Value,
    /// 꺼낸 task. 같은 내용은 한 번만 든다.
    pub tasks: Vec<Extracted>,
    /// 최상위 `tasks` 에 선언돼 있던 이름과 그 task id. task 정의가 될 수 없는 선언은 없다.
    pub declared: BTreeMap<String, String>,
}

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn is_content_key(key: &str) -> bool {
    CONTENT_KEYS.contains(&key)
}

/// 자리 하나에 직접 적힌 내용. 없으면 빈 object 다.
fn content_of(fields: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    fields
        .iter()
        .filter(|(key, _)| keys.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// task 를 가리키는 자리에 내용의 항목을 함께 적었으면 거절한다.
fn beside(fields: &Map<String, Value>, at: &str) -> Result<(), Located> {
    match fields.keys().find(|key| is_content_key(key)) {
        None => Ok(()),
        Some(key) => Err((
            t_fmt("cli.agent.workflow_def_beside_task", key),
            format!("{at}/{}", escape(key)),
        )),
    }
}

enum Declared {
    /// task 정의로 꺼냈다.
    Stored(String),
    /// task 정의가 될 수 없어, 쓰는 자리에 내용을 그대로 적는다.
    Inline(Map<String, Value>),
}

#[derive(Default)]
struct Extractor {
    tasks: Vec<Extracted>,
}

impl Extractor {
    /// 내용을 task 정의로 꺼낸다. `types` 는 그 내용이 적힌 정의의 이름 있는 타입이고, 내용에 쓰인
    /// 이름은 선언으로 풀어 적는다.
    fn take(
        &mut self,
        mut content: Value,
        types: Option<&Value>,
        at: &str,
    ) -> Result<String, Located> {
        task_def::named_types::write_out(&mut content, types)
            .map_err(|(reason, location)| (refusal(&reason), format!("{at}{location}")))?;
        task_def::check(&content).map_err(|error| match error {
            task_def::TaskDefError::Invalid { reason, location } => {
                (refusal(&reason), format!("{at}{location}"))
            }
            other => (task_error(&other), at.to_string()),
        })?;
        let id = task_def::content_id(&content);
        if !self.tasks.iter().any(|task| task.id == id) {
            self.tasks.push(Extracted {
                id: id.clone(),
                content,
            });
        }
        Ok(id)
    }

    /// 하위 workflow 호출이 정의를 품고 있으면 그 안의 task 를 꺼낸다.
    fn nested(&mut self, content: &mut Value, at: &str) -> Result<(), Located> {
        if content.pointer("/command/kind").and_then(Value::as_str) != Some("workflow") {
            return Ok(());
        }
        match content.pointer_mut("/command/definition") {
            Some(definition) if definition.is_object() => self
                .definition(definition, &format!("{at}/command/definition"))
                .map(|_| ()),
            _ => Ok(()),
        }
    }

    fn definition(
        &mut self,
        definition: &mut Value,
        at: &str,
    ) -> Result<BTreeMap<String, String>, Located> {
        let declarations = match definition.as_object_mut().and_then(|m| m.remove("tasks")) {
            None => Map::new(),
            Some(Value::Object(declarations)) => declarations,
            Some(_) => {
                return Err((
                    t("cli.agent.workflow_def_tasks_not_object").into(),
                    format!("{at}/tasks"),
                ));
            }
        };
        let types = definition.get("types").cloned();
        let types = types.as_ref();
        let mut by_name: BTreeMap<String, Declared> = BTreeMap::new();
        let mut declared = BTreeMap::new();
        for (name, mut declaration) in declarations {
            let here = format!("{at}/tasks/{}", escape(&name));
            let Some(fields) = declaration.as_object() else {
                return Err((refusal(&Refusal::NotObject), here));
            };
            if let Some(key) = fields.keys().find(|key| !is_content_key(key)) {
                return Err((
                    t_fmt("cli.agent.workflow_def_declaration_key", key),
                    format!("{here}/{}", escape(key)),
                ));
            }
            self.nested(&mut declaration, &here)?;
            if task_def::refers_elsewhere(&declaration).is_some() {
                let fields = declaration.as_object().cloned().unwrap_or_default();
                by_name.insert(name, Declared::Inline(fields));
                continue;
            }
            if let Some(fields) = declaration.as_object_mut()
                && !fields.contains_key("name")
            {
                fields.insert("name".into(), Value::String(name.clone()));
            }
            let id = self.take(declaration, types, &here)?;
            declared.insert(name.clone(), id.clone());
            by_name.insert(name, Declared::Stored(id));
        }
        let jobs = definition
            .get_mut("jobs")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten();
        for (i, job) in jobs.enumerate() {
            let slots = job
                .pointer_mut("/graph/tasks")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten();
            for (j, slot) in slots.enumerate() {
                self.slot(
                    slot,
                    &format!("{at}/jobs/{i}/graph/tasks/{j}"),
                    &by_name,
                    types,
                )?;
            }
        }
        Ok(declared)
    }

    fn slot(
        &mut self,
        slot: &mut Value,
        at: &str,
        declarations: &BTreeMap<String, Declared>,
        types: Option<&Value>,
    ) -> Result<(), Located> {
        let Some(fields) = slot.as_object_mut() else {
            return Ok(());
        };
        if let Some(used) = fields.remove("use") {
            let Some(name) = used.as_str() else {
                return Err((
                    t("cli.agent.workflow_def_use_not_name").into(),
                    format!("{at}/use"),
                ));
            };
            let Some(declaration) = declarations.get(name) else {
                return Err((
                    t_fmt("cli.agent.workflow_def_use_unknown", name),
                    format!("{at}/use"),
                ));
            };
            beside(fields, at)?;
            match declaration {
                Declared::Stored(id) => {
                    fields.insert("task".into(), Value::String(id.clone()));
                }
                Declared::Inline(content) => {
                    for (key, value) in content {
                        fields.insert(key.clone(), value.clone());
                    }
                }
            }
        } else if let Some(task) = fields.get("task").cloned() {
            beside(fields, at)?;
            match task {
                Value::String(id) if task_def::valid_task_id(&id) => {}
                Value::Object(_) => self.written_under_task(fields, task, types, at)?,
                _ => {
                    return Err((
                        t("cli.agent.workflow_def_task_kind").into(),
                        format!("{at}/task"),
                    ));
                }
            }
        } else if fields.contains_key("command") {
            let mut content = Value::Object(content_of(fields, &CONTENT_KEYS));
            self.nested(&mut content, at)?;
            if task_def::refers_elsewhere(&content).is_some() {
                if let Some(command) = content.get("command") {
                    fields.insert("command".into(), command.clone());
                }
            } else {
                let id = self.take(content, types, at)?;
                fields.retain(|key, _| !is_content_key(key));
                fields.insert("task".into(), Value::String(id));
            }
        }
        match fields.get_mut("on_failure") {
            Some(on_failure) => self.fallback(on_failure, &format!("{at}/on_failure")),
            None => Ok(()),
        }
    }

    /// `task` 에 직접 적은 내용을 꺼낸다. task 정의가 될 수 없는 내용은 자리에 그대로 놓는다.
    fn written_under_task(
        &mut self,
        fields: &mut Map<String, Value>,
        mut content: Value,
        types: Option<&Value>,
        at: &str,
    ) -> Result<(), Located> {
        let here = format!("{at}/task");
        self.nested(&mut content, &here)?;
        fields.remove("task");
        if task_def::refers_elsewhere(&content).is_some() {
            for (key, value) in content.as_object().into_iter().flatten() {
                fields.insert(key.clone(), value.clone());
            }
        } else {
            let id = self.take(content, types, &here)?;
            fields.insert("task".into(), Value::String(id));
        }
        Ok(())
    }

    /// `on_failure` 의 inline fallback 정의(중첩 포함)에 적힌 내용을 꺼낸다.
    fn fallback(&mut self, on_failure: &mut Value, at: &str) -> Result<(), Located> {
        let Some(fields) = on_failure.get_mut("inline").and_then(Value::as_object_mut) else {
            return Ok(());
        };
        let at = format!("{at}/inline");
        if let Some(task) = fields.get("task").filter(|task| task.is_object()).cloned() {
            beside(fields, &at)?;
            self.written_under_task(fields, task, None, &at)?;
        } else if fields.contains_key("command") && !fields.contains_key("task") {
            let mut content = Value::Object(content_of(fields, &FALLBACK_CONTENT_KEYS));
            self.nested(&mut content, &at)?;
            if task_def::refers_elsewhere(&content).is_some() {
                if let Some(command) = content.get("command") {
                    fields.insert("command".into(), command.clone());
                }
            } else {
                let id = self.take(content, None, &at)?;
                fields.retain(|key, _| !FALLBACK_CONTENT_KEYS.contains(&key.as_str()));
                fields.insert("task".into(), Value::String(id));
            }
        }
        match fields.get_mut("on_failure") {
            Some(next) => self.fallback(next, &format!("{at}/on_failure")),
            None => Ok(()),
        }
    }
}

/// 정의에 직접 적힌 task 를 꺼내고 자리를 참조로 바꾼 정의를 만든다. 아무것도 쓰지 않는다.
pub fn extract(definition: &Value) -> Result<Extraction, Located> {
    let mut extractor = Extractor::default();
    let mut out = definition.clone();
    let declared = extractor.definition(&mut out, "")?;
    Ok(Extraction {
        definition: out,
        tasks: extractor.tasks,
        declared,
    })
}

/// 자리 하나와 그 위치를 받는 함수.
type Visit<'a> = dyn FnMut(&mut Map<String, Value>, &str) -> Result<(), Located> + 'a;

/// 정의 안의 자리를 차례로 준다. 하위 호출이 품은 정의의 자리와 inline fallback 정의도 준다.
fn walk(definition: &mut Value, at: &str, visit: &mut Visit<'_>) -> Result<(), Located> {
    fn fallbacks(
        fields: &mut Map<String, Value>,
        at: &str,
        visit: &mut Visit<'_>,
    ) -> Result<(), Located> {
        let at = format!("{at}/on_failure/inline");
        let Some(inline) = fields
            .get_mut("on_failure")
            .and_then(|on_failure| on_failure.get_mut("inline"))
            .and_then(Value::as_object_mut)
        else {
            return Ok(());
        };
        visit(inline, &at)?;
        nested(inline, &at, visit)?;
        fallbacks(inline, &at, visit)
    }
    fn nested(
        fields: &mut Map<String, Value>,
        at: &str,
        visit: &mut Visit<'_>,
    ) -> Result<(), Located> {
        let Some(command) = fields.get_mut("command") else {
            return Ok(());
        };
        if command.get("kind").and_then(Value::as_str) != Some("workflow") {
            return Ok(());
        }
        match command.get_mut("definition") {
            Some(inner) if inner.is_object() => {
                walk(inner, &format!("{at}/command/definition"), visit)
            }
            _ => Ok(()),
        }
    }
    let declarations = definition
        .get_mut("tasks")
        .and_then(Value::as_object_mut)
        .into_iter()
        .flatten();
    for (name, declaration) in declarations {
        if let Some(fields) = declaration.as_object_mut() {
            nested(fields, &format!("{at}/tasks/{}", escape(name)), visit)?;
        }
    }
    let jobs = definition
        .get_mut("jobs")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten();
    for (i, job) in jobs.enumerate() {
        let slots = job
            .pointer_mut("/graph/tasks")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten();
        for (j, slot) in slots.enumerate() {
            let here = format!("{at}/jobs/{i}/graph/tasks/{j}");
            let Some(fields) = slot.as_object_mut() else {
                continue;
            };
            visit(fields, &here)?;
            nested(fields, &here, visit)?;
            fallbacks(fields, &here, visit)?;
        }
    }
    Ok(())
}

/// 정의 안의 task 참조를 내용으로 푼다. `read` 는 task id 의 지금 판 내용을 준다. `task` 에 내용을 직접
/// 적은 자리는 그 내용을 자리에 놓는다. 풀린 정의에는 `task` 키가 남지 않는다.
pub fn resolve(
    definition: &mut Value,
    read: &dyn Fn(&str) -> Result<Value, String>,
) -> Result<(), Located> {
    walk(definition, "", &mut |fields, at| {
        let Some(task) = fields.remove("task") else {
            return Ok(());
        };
        let here = format!("{at}/task");
        let content = match task {
            Value::String(id) => read(&id).map_err(|message| (message, here.clone()))?,
            Value::Object(_) => task,
            _ => return Err((t("cli.agent.workflow_def_task_kind").into(), here)),
        };
        let Value::Object(content) = content else {
            return Err((refusal(&Refusal::NotObject), here));
        };
        for (key, value) in content {
            if fields.contains_key(&key) {
                return Err((
                    t_fmt("cli.agent.workflow_def_beside_task", &key),
                    format!("{at}/{}", escape(&key)),
                ));
            }
            fields.insert(key, value);
        }
        Ok(())
    })
}

/// 저장된 정의인지 본다. 자리와 inline fallback 은 모두 task id 를 가리켜야 한다. task 정의가 될 수 없는
/// 내용(하위 workflow 호출 등)만 자리에 직접 적혀 있을 수 있고, 하위 호출이 품은 정의도 같은 규칙이다.
pub fn check_stored(definition: &Value) -> Result<(), Located> {
    let mut copy = definition.clone();
    walk(&mut copy, "", &mut |fields, at| {
        let written = Value::Object(content_of(fields, &CONTENT_KEYS));
        let accepted = match fields.get("task") {
            Some(Value::String(id)) => task_def::valid_task_id(id),
            Some(_) => false,
            None => task_def::refers_elsewhere(&written).is_some(),
        };
        if accepted {
            return Ok(());
        }
        Err((
            t("cli.agent.workflow_def_needs_task_id").into(),
            at.to_string(),
        ))
    })
}

/// 바깥 정의의 job 자리가 가리키는 task(자리 id, task id).
pub fn job_tasks(definition: &Value) -> Vec<(String, String)> {
    definition
        .get("jobs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|job| job.pointer("/graph/tasks")?.as_array())
        .flatten()
        .filter_map(|slot| {
            let id = slot.get("id").and_then(Value::as_str).unwrap_or_default();
            let task = slot.get("task")?.as_str()?;
            Some((id.to_string(), task.to_string()))
        })
        .collect()
}

/// 저장된 정의가 가리키는 task id. 하위 호출이 품은 정의와 inline fallback 이 가리키는 것도 든다.
pub fn references(definition: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut copy = definition.clone();
    let walked = walk(&mut copy, "", &mut |fields, _| {
        if let Some(id) = fields.get("task").and_then(Value::as_str) {
            out.insert(id.to_string());
        }
        Ok(())
    });
    if let Err((message, location)) = walked {
        tracing::debug!(message, location, "task references were not read");
    }
    out
}

#[cfg(test)]
#[path = "tests/extract_tests.rs"]
mod tests;

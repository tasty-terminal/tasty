//! 정의에 직접 적은 task 를 저장하고 id 참조로 바꾼다.
//!
//! task 는 자리의 `task` 에 id 대신 내용으로 적거나, 최상위 `tasks: {이름: 내용}` 에 적고 자리에서
//! `use: "<이름>"` 으로 가리킨다. 내용에는 task 가 받는 입력과 하는 일만 두고, 값의 출처와 순서는
//! 자리가 적는다.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::binding::escape;
use crate::error::{DefinitionError, Error, Result};
use crate::ports::{SaveError, TaskRuns};

/// 자리가 적는 키. task 내용에는 쓸 수 없다.
const SLOT_ONLY_KEYS: [&str; 5] = ["id", "depends_on", "bindings", "on_failure", "transitions"];
const MAX_TASK_NAME_LEN: usize = 64;
/// 단독 실행의 job id 와 결과 이름.
const STANDALONE_JOB: &str = "task";
const STANDALONE_OUTPUT: &str = "output";

type Checked<T> = std::result::Result<T, DefinitionError>;

/// 직접 적은 task 를 모두 저장하고, 자리마다 task id 만 남긴 정의를 돌려준다. 하위 호출의 정의 안도
/// 같다. 이미 id 만 적은 정의는 그대로다.
pub fn extract(definition: &Value, tasks: &dyn TaskRuns) -> Result<Value> {
    let declared = declarations(definition)?;
    let mut out = definition.clone();
    if let Some(top) = out.as_object_mut() {
        top.remove("tasks");
    }
    let mut saver = Saver {
        tasks,
        types: definition.get("types").and_then(Value::as_object),
        declared,
        saved: BTreeMap::new(),
    };
    let jobs = out.get_mut("jobs").and_then(Value::as_array_mut);
    for (i, job) in jobs.into_iter().flatten().enumerate() {
        let slots = job
            .pointer_mut("/graph/tasks")
            .and_then(Value::as_array_mut);
        for (j, slot) in slots.into_iter().flatten().enumerate() {
            if let Some(slot) = slot.as_object_mut() {
                saver.slot(slot, &format!("/jobs/{i}/graph/tasks/{j}"))?;
            }
        }
    }
    Ok(out)
}

/// 최상위 `tasks` 를 읽는다. 없으면 빈 표다.
fn declarations(definition: &Value) -> Checked<Map<String, Value>> {
    let declared = match definition.get("tasks") {
        None => return Ok(Map::new()),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => {
            return Err(DefinitionError::new(
                "'tasks' must be an object of task declarations by name",
                "/tasks",
            ));
        }
    };
    for (name, content) in &declared {
        let at = format!("/tasks/{}", escape(name));
        let named = (1..=MAX_TASK_NAME_LEN).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !named {
            return Err(DefinitionError::new(
                format!(
                    "task name '{name}' must be 1-{MAX_TASK_NAME_LEN} characters of [a-z0-9_-]"
                ),
                at,
            ));
        }
        check_content(content, &at)?;
    }
    Ok(declared)
}

fn check_content<'c>(content: &'c Value, at: &str) -> Checked<&'c Map<String, Value>> {
    let Some(fields) = content.as_object() else {
        return Err(DefinitionError::new("a task must be an object", at));
    };
    match SLOT_ONLY_KEYS
        .iter()
        .chain(&["use"])
        .find(|k| fields.contains_key(**k))
    {
        Some(key) => Err(DefinitionError::new(
            format!("'{key}' belongs to the job task that uses this task"),
            format!("{at}/{key}"),
        )),
        None => Ok(fields),
    }
}

struct Saver<'s> {
    tasks: &'s dyn TaskRuns,
    types: Option<&'s Map<String, Value>>,
    declared: Map<String, Value>,
    /// 선언 이름 → 저장한 id.
    saved: BTreeMap<String, String>,
}

impl Saver<'_> {
    fn slot(&mut self, slot: &mut Map<String, Value>, at: &str) -> Result<()> {
        if let Some(child) = slot.get_mut("call").and_then(|c| c.get_mut("definition")) {
            let nested = format!("{at}/call/definition");
            *child = extract(child, self.tasks).map_err(|e| match e {
                Error::Definition(e) => Error::Definition(e.under(&nested)),
                other => other,
            })?;
        }
        let id = if let Some(used) = slot.remove("use") {
            if slot.contains_key("task") {
                return Err(
                    DefinitionError::new("set either 'task' or 'use', not both", at).into(),
                );
            }
            self.declared_id(&used, &format!("{at}/use"))?
        } else if let Some(content @ Value::Object(_)) = slot.get("task") {
            let name = slot.get("id").and_then(Value::as_str).unwrap_or_default();
            self.save(content, name, &format!("{at}/task"))?
        } else {
            return Ok(());
        };
        slot.insert("task".into(), Value::String(id));
        Ok(())
    }

    fn declared_id(&mut self, used: &Value, at: &str) -> Result<String> {
        let Some(name) = used.as_str() else {
            return Err(DefinitionError::new("'use' must be a declared task name", at).into());
        };
        if let Some(id) = self.saved.get(name) {
            return Ok(id.clone());
        }
        let Some(content) = self.declared.get(name) else {
            return Err(
                DefinitionError::new(format!("'use' names no declared task: {name}"), at).into(),
            );
        };
        let id = self.save(content, name, &format!("/tasks/{}", escape(name)))?;
        self.saved.insert(name.to_string(), id.clone());
        Ok(id)
    }

    /// 내용 하나를 저장한다. 이름이 없으면 정의에서의 이름을 붙이고, 정의의 `types` 가운데 내용이
    /// 참조하는 것을 함께 넣는다. 그래서 저장한 task 는 이 정의 없이도 읽힌다.
    fn save(&self, content: &Value, name: &str, at: &str) -> Result<String> {
        let mut fields = check_content(content, at)?.clone();
        fields
            .entry("name")
            .or_insert_with(|| Value::String(name.to_string()));
        let copied = self.copy_types(&mut fields);
        self.tasks
            .save(&Value::Object(fields))
            .map_err(|e| match e {
                SaveError::Unavailable(e) => e.into(),
                SaveError::Invalid { message, location } => {
                    let from_types = copied
                        .iter()
                        .any(|t| location.starts_with(&format!("/types/{}", escape(t))));
                    let location = if from_types {
                        location
                    } else {
                        format!("{at}{location}")
                    };
                    DefinitionError::new(message, location).into()
                }
            })
    }

    /// 반환: 정의의 `types` 에서 가져온 이름.
    fn copy_types(&self, content: &mut Map<String, Value>) -> Vec<String> {
        let Some(types) = self.types else {
            return Vec::new();
        };
        let mut wanted = Vec::new();
        for key in ["input_schema", "output_schema", "types"] {
            content.get(key).inspect(|v| refs(v, &mut wanted));
        }
        let mut copied: Vec<String> = Vec::new();
        let own = content.get("types").and_then(Value::as_object);
        let mut found = Map::new();
        while let Some(name) = wanted.pop() {
            if found.contains_key(&name) || own.is_some_and(|o| o.contains_key(&name)) {
                continue;
            }
            // 없는 이름은 task 쪽의 타입 검사가 그 자리와 함께 거절한다.
            if let Some(schema) = types.get(&name) {
                refs(schema, &mut wanted);
                found.insert(name.clone(), schema.clone());
                copied.push(name);
            }
        }
        if !found.is_empty()
            && let Some(all) = content
                .entry("types")
                .or_insert_with(|| json!({}))
                .as_object_mut()
        {
            all.extend(found);
        }
        copied
    }
}

/// 타입 선언이 `{"ref": 이름}` 으로 가리키는 이름을 모은다.
fn refs(schema: &Value, out: &mut Vec<String>) {
    match schema {
        Value::Object(m) => {
            if let Some(name) = m.get("ref").and_then(Value::as_str) {
                out.push(name.to_string());
            }
            m.values().for_each(|v| refs(v, out));
        }
        Value::Array(items) => items.iter().for_each(|v| refs(v, out)),
        _ => {}
    }
}

/// 최상위 `tasks` 에 선언한 task 하나만 실행하는 정의를 만든다. 그 task 의 입력 필드가 그대로 실행
/// 입력이 되고, 출력은 job `task` 의 결과 `output` 이다. 돌려주는 정의는 [`extract`] 를 거쳐야 한다.
pub fn standalone(definition: &Value, name: &str) -> Checked<Value> {
    let declared = declarations(definition)?;
    let Some(content) = declared.get(name) else {
        return Err(DefinitionError::new(
            format!("the workflow declares no task named {name}"),
            "/tasks",
        ));
    };
    let fields = match content.get("input_schema") {
        None => Map::new(),
        Some(schema) => schema
            .get("fields")
            .and_then(Value::as_object)
            .filter(|_| schema.get("type") == Some(&json!("object")))
            .cloned()
            .ok_or_else(|| {
                DefinitionError::new(
                    format!("task {name} can run alone only with an object input_schema or none"),
                    format!("/tasks/{}/input_schema", escape(name)),
                )
            })?,
    };
    let bindings: Map<String, Value> = fields
        .keys()
        .map(|field| (field.clone(), json!({ "from_input": field })))
        .collect();
    let mut out = Map::new();
    for key in ["contract_version", "types"] {
        if let Some(v) = definition.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    out.insert("name".into(), json!(name));
    out.insert("tasks".into(), json!({ name: content }));
    out.insert("inputs".into(), Value::Object(fields));
    out.insert(
        "jobs".into(),
        json!([{
            "id": STANDALONE_JOB,
            "graph": {"tasks": [{"id": name, "use": name, "bindings": bindings}]},
            "result": {STANDALONE_OUTPUT: {"from_task": name}},
        }]),
    );
    Ok(Value::Object(out))
}

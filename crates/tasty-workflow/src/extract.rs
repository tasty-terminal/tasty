//! 정의에 직접 적은 task 를 저장하고 id 참조로 바꾼다.
//!
//! task 는 자리의 `task` 에 id 대신 내용으로 적거나, 최상위 `tasks: {이름: 내용}` 에 적고 자리에서
//! `use: "<이름>"` 으로 가리킨다. 내용에는 task 가 받는 입력과 하는 일만 두고, 값의 출처와 순서는
//! 자리가 적는다.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use tasty_contract::types::TypeSchema;

use crate::binding::escape;
use crate::error::{DefinitionError, Error, Result};
use crate::ports::{SaveError, TaskRuns};

/// 자리가 적는 키. task 내용에는 쓸 수 없다.
const SLOT_ONLY_KEYS: [&str; 6] = [
    "id",
    "depends_on",
    "same_machine_as",
    "bindings",
    "on_failure",
    "transitions",
];
const MAX_TASK_NAME_LEN: usize = 64;
/// task 하나의 타입 선언에서 이름을 풀어 적는 횟수의 상한.
const MAX_INLINED_TYPES: usize = 1000;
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

    /// 내용 하나를 저장한다. 이름이 없으면 정의에서의 이름을 붙이고, 내용이 이름으로 가리키는 타입은
    /// 정의의 `types` 에서 찾아 풀어 적는다. 그래서 저장한 task 는 이 정의 없이도 읽힌다.
    fn save(&self, content: &Value, name: &str, at: &str) -> Result<String> {
        let mut fields = check_content(content, at)?.clone();
        fields
            .entry("name")
            .or_insert_with(|| Value::String(name.to_string()));
        if let Some(types) = self.types {
            let mut inliner = Inliner::new(types);
            for key in ["input_schema", "output_schema"] {
                if let Some(schema) = fields.get_mut(key) {
                    inliner
                        .inline(schema)
                        .map_err(|why| DefinitionError::new(why, format!("{at}/{key}")))?;
                }
            }
        }
        self.tasks
            .save(&Value::Object(fields))
            .map_err(|e| match e {
                SaveError::Unavailable(e) => e.into(),
                SaveError::Invalid { message, location } => {
                    DefinitionError::new(message, format!("{at}{location}")).into()
                }
            })
    }
}

/// 타입 선언의 `{"ref": 이름}` 을 그 이름의 선언으로 바꾼다. 없는 이름과 자기를 다시 가리키는 이름은 그대로
/// 두며, task 의 타입 검사가 그 자리와 함께 거절한다.
struct Inliner<'t> {
    types: &'t Map<String, Value>,
    /// 풀고 있는 이름.
    open: Vec<String>,
    replaced: usize,
}

impl<'t> Inliner<'t> {
    fn new(types: &'t Map<String, Value>) -> Self {
        Self {
            types,
            open: Vec::new(),
            replaced: 0,
        }
    }

    fn inline(&mut self, schema: &mut Value) -> std::result::Result<(), String> {
        let named = schema.get("ref").and_then(Value::as_str);
        let Some(name) = named.map(str::to_string) else {
            return self.inline_parts(schema);
        };
        let Some(declared) = self.types.get(&name).filter(|_| !self.open.contains(&name)) else {
            return Ok(());
        };
        // 이름이 이름을 여러 번 가리키면 푼 선언이 걷잡을 수 없이 커진다.
        self.replaced += 1;
        if self.replaced > MAX_INLINED_TYPES {
            return Err(format!(
                "a task schema must not refer to named types more than {MAX_INLINED_TYPES} times"
            ));
        }
        let mut declared = declared.clone();
        self.open.push(name);
        let inlined = self.inline(&mut declared);
        self.open.pop();
        inlined?;
        let Some(fields) = declared.as_object_mut() else {
            return Ok(());
        };
        // 참조 쪽의 표기는 그대로 옮긴다. null 을 이미 받거나 받을 수 없는 타입에는 `nullable` 을 쓰지 못한다.
        let plain = matches!(
            fields.get("type").and_then(Value::as_str),
            Some("json" | "unit" | "pool_element")
        );
        for (key, value) in schema.as_object().into_iter().flatten() {
            let unused = key == "nullable" && (plain || value == &Value::Bool(false));
            if key != "ref" && !unused {
                fields.insert(key.clone(), value.clone());
            }
        }
        *schema = declared;
        Ok(())
    }

    /// 필드와 항목의 선언. `default` 는 값이므로 보지 않는다.
    fn inline_parts(&mut self, schema: &mut Value) -> std::result::Result<(), String> {
        let fields = schema.get_mut("fields").and_then(Value::as_object_mut);
        for field in fields.into_iter().flat_map(Map::values_mut) {
            self.inline(field)?;
        }
        schema
            .get_mut("items")
            .map_or(Ok(()), |items| self.inline(items))
    }
}

/// 최상위 `tasks` 에 선언한 task 하나만 실행하는 정의를 만든다. 그 task 의 입력 필드가 그대로 실행
/// 입력이 되고, 출력은 job `task` 의 결과 `output` 이다. 정의나 그 task 가 `local` 이면
/// 만든 정의도 그렇다. 돌려주는 정의는 [`extract`] 를 거쳐야 한다.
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
    for key in ["contract_version", "local", "types"] {
        if let Some(v) = definition.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    if content.get("local") == Some(&json!(true)) {
        out.insert("local".into(), json!(true));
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

/// 저장된 task 하나만 실행하는 정의를 만든다. 자리 id 는 [`STANDALONE_JOB`] 이고, `input` 은 그 task 의
/// 입력 타입이다. 입력 필드가 그대로 실행 입력이 되고 출력은 job `task` 의 결과 `output` 이다. `local` 은 그 task 의
/// 내용이 적은 값이다.
pub fn single(
    task_id: &str,
    input: &TypeSchema,
    name: Option<&str>,
    local: bool,
) -> Checked<Value> {
    let refuse = |why: String| DefinitionError::new(why, "/input_schema");
    let schema = serde_json::to_value(input).map_err(|e| refuse(e.to_string()))?;
    let fields = match schema.get("fields").and_then(Value::as_object) {
        Some(fields) => fields.clone(),
        None if *input == TypeSchema::unit() => Map::new(),
        None => {
            return Err(refuse(
                "a task can run alone only with an object input_schema or none".into(),
            ));
        }
    };
    let bindings: Map<String, Value> = fields
        .keys()
        .map(|field| (field.clone(), json!({ "from_input": field })))
        .collect();
    let slot = json!({"id": STANDALONE_JOB, "task": task_id, "bindings": bindings});
    let mut out = json!({
        "contract_version": 2,
        "inputs": fields,
        "jobs": [{
            "id": STANDALONE_JOB,
            "graph": {"tasks": [slot]},
            "result": {STANDALONE_OUTPUT: {"from_task": STANDALONE_JOB}},
        }],
    });
    if let Some(name) = name {
        out["name"] = json!(name);
    }
    if local {
        out["local"] = json!(true);
    }
    Ok(out)
}

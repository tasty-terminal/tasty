//! 이름 있는 타입을 task 내용에 풀어 적는다.
//!
//! workflow 정의는 최상위 `types` 에 타입을 이름으로 선언하고 task 의 입력·출력 스키마에서
//! `{"ref": "<이름>"}` 으로 쓴다. task 정의는 그 `types` 없이도 읽혀야 하므로, 정의에서 task 를 꺼낼 때
//! 이름을 그 타입의 선언으로 바꾼다. 타입의 대입 검사는 구조로 하므로 뜻은 바뀌지 않는다.

use serde_json::{Map, Value};

use super::Refusal;

/// 거절한 까닭과 내용 안의 위치(JSON Pointer).
pub type Located = (Refusal, String);

/// `ref` 옆에 적을 수 있는 키 가운데 그대로 옮기는 것.
const FIELD_KEYS: [&str; 2] = ["optional", "default"];

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// 내용의 `input_schema`·`output_schema` 에 적힌 타입 이름을 `types` 의 선언으로 바꾼다. 이름을 쓰지
/// 않는 내용은 그대로 둔다.
pub fn write_out(content: &mut Value, types: Option<&Value>) -> Result<(), Located> {
    for key in ["input_schema", "output_schema"] {
        if let Some(schema) = content.get_mut(key) {
            expand(schema, types, &format!("/{key}"), &mut Vec::new())?;
        }
    }
    Ok(())
}

/// 스키마 하나를 푼다. 형식이 틀린 곳은 건드리지 않는다. 형식은 [`super::check`] 가 본다.
fn expand(
    schema: &mut Value,
    types: Option<&Value>,
    at: &str,
    stack: &mut Vec<String>,
) -> Result<(), Located> {
    let Some(fields) = schema.as_object_mut() else {
        return Ok(());
    };
    if let Some(name) = fields.get("ref").and_then(Value::as_str).map(String::from) {
        let written = target(&name, fields, types, at, stack)?;
        *schema = written;
        return Ok(());
    }
    if let Some(inner) = fields.get_mut("fields").and_then(Value::as_object_mut) {
        for (name, field) in inner {
            expand(
                field,
                types,
                &format!("{at}/fields/{}", escape(name)),
                stack,
            )?;
        }
    }
    for key in ["items", "value"] {
        if let Some(inner) = fields.get_mut(key) {
            expand(inner, types, &format!("{at}/{key}"), stack)?;
        }
    }
    Ok(())
}

/// 이름이 가리키는 선언을 풀고, 이름 옆에 적힌 `nullable`·`optional`·`default` 를 합친 스키마.
fn target(
    name: &str,
    beside: &Map<String, Value>,
    types: Option<&Value>,
    at: &str,
    stack: &mut Vec<String>,
) -> Result<Value, Located> {
    if let Some(key) = beside.keys().find(|key| {
        !["ref", "nullable"].contains(&key.as_str()) && !FIELD_KEYS.contains(&key.as_str())
    }) {
        return Err((
            Refusal::BesideRef(key.clone()),
            format!("{at}/{}", escape(key)),
        ));
    }
    let Some(declared) = types.and_then(|types| types.get(name)) else {
        return Err((
            Refusal::UndeclaredType(name.to_string()),
            format!("{at}/ref"),
        ));
    };
    if stack.iter().any(|seen| seen == name) {
        return Err((
            Refusal::RecursiveType(name.to_string()),
            format!("{at}/ref"),
        ));
    }
    let mut written = declared.clone();
    stack.push(name.to_string());
    expand(&mut written, types, at, stack)?;
    stack.pop();
    if let Some(fields) = written.as_object_mut() {
        for key in FIELD_KEYS {
            if let Some(value) = beside.get(key) {
                fields.insert(key.into(), value.clone());
            }
        }
        // unit 과 json 은 이미 null 을 받고, 풀 요소는 배정으로만 채워진다. 셋 다 선언에 직접 `nullable` 을
        // 적을 수 없다.
        let no_nullable = matches!(
            fields.get("type").and_then(Value::as_str),
            Some("unit" | "json" | "pool_element")
        );
        match beside.get("nullable") {
            None | Some(Value::Bool(false)) => {}
            Some(Value::Bool(true)) if no_nullable => {}
            Some(value) => {
                fields.insert("nullable".into(), value.clone());
            }
        }
    }
    Ok(written)
}

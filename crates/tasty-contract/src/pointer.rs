//! JSON Pointer(RFC 6901) — 토큰 나누기, 스키마와 값에서 그 자리 찾기.

use serde_json::Value;

use crate::types::{FieldSchema, TypeDefs, TypeError, TypeErrorKind, TypeKind, TypeSchema};

/// RFC 6901 pointer 를 토큰으로 나눈다. 빈 문자열은 전체다.
pub fn pointer_tokens(pointer: &str) -> Result<Vec<String>, String> {
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    let Some(rest) = pointer.strip_prefix('/') else {
        return Err(format!(
            "JSON pointer '{pointer}' must be empty or start with '/'"
        ));
    };
    rest.split('/')
        .map(|raw| {
            let mut out = String::with_capacity(raw.len());
            let mut chars = raw.chars();
            while let Some(c) = chars.next() {
                if c == '~' {
                    match chars.next() {
                        Some('0') => out.push('~'),
                        Some('1') => out.push('/'),
                        _ => {
                            return Err(format!(
                                "JSON pointer '{pointer}' has an invalid '~' escape"
                            ));
                        }
                    }
                } else {
                    out.push(c);
                }
            }
            Ok(out)
        })
        .collect()
}

/// 앞자리 0 이 없는 10진 배열 인덱스인가.
pub fn is_array_index(token: &str) -> bool {
    !token.is_empty()
        && token.bytes().all(|b| b.is_ascii_digit())
        && (token == "0" || !token.starts_with('0'))
}

/// 스키마 안에서 pointer 가 가리키는 타입. 두 번째 값은 그 위치의 값이 빠질 수 있는지
/// (default 없는 optional 필드를 지난다)다. list 원소와 `json` 안쪽은 실행 시 확인한다.
pub fn schema_at(
    defs: &TypeDefs,
    schema: &TypeSchema,
    pointer: &str,
) -> Result<(TypeSchema, bool), TypeError> {
    let mismatch = |at: &str, expected: &str, actual: String| TypeError {
        kind: TypeErrorKind::TypeMismatch,
        path: at.to_string(),
        expected: expected.to_string(),
        actual,
    };
    let tokens = pointer_tokens(pointer).map_err(|m| mismatch(pointer, "a JSON pointer", m))?;
    let mut cur = schema.clone();
    let mut may_be_absent = false;
    let mut at = String::new();
    for token in tokens {
        at = format!("{at}/{}", token.replace('~', "~0").replace('/', "~1"));
        let resolved = defs.resolve(&cur)?;
        if resolved.nullable {
            may_be_absent = true;
        }
        let next = match resolved.kind {
            TypeKind::Object { fields } | TypeKind::PoolElement { fields, .. } => {
                match fields.get(&token) {
                    Some(FieldSchema {
                        schema,
                        optional,
                        default,
                    }) => {
                        if *optional && default.is_none() {
                            may_be_absent = true;
                        }
                        schema.clone()
                    }
                    None => {
                        return Err(TypeError {
                            kind: TypeErrorKind::MissingField,
                            path: at,
                            expected: "a field declared in the source output".into(),
                            actual: format!("\"{token}\""),
                        });
                    }
                }
            }
            TypeKind::List { items, .. } if is_array_index(&token) => (**items).clone(),
            TypeKind::Json => return Ok((TypeSchema::json(), may_be_absent)),
            other => {
                return Err(mismatch(
                    &at,
                    "an object field or list index",
                    format!(
                        "{} has no \"{token}\"",
                        TypeSchema::new(other.clone()).describe()
                    ),
                ));
            }
        };
        cur = next;
    }
    Ok((cur, may_be_absent))
}

/// 값 안에서 pointer 가 가리키는 자리. 그 자리가 없으면 없다.
pub fn value_at<'v>(value: &'v Value, pointer: &str) -> Option<&'v Value> {
    let tokens = pointer_tokens(pointer).ok()?;
    let mut cur = value;
    for t in &tokens {
        cur = match cur {
            Value::Object(m) => m.get(t.as_str())?,
            Value::Array(a) => a.get(t.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

#[cfg(test)]
#[path = "tests/pointer_tests.rs"]
mod tests;

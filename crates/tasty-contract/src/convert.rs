//! binding 이 source 값을 대상 타입으로 받을 때 적는 명시 변환.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::{TypeError, TypeErrorKind};

/// 명시 변환. 변환 없이 받을 수 없는 타입은 생성 시 거절한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conversion {
    /// source 값을 실행 시 대상 타입으로 검증한다. `json` 출력을 구체 타입으로 받을 때 쓴다.
    Assert,
    /// string·enum·int64·boolean 을 문자열로 바꾼다. int64 는 10진 표기다.
    ToString,
    /// int64 를 float64 로 바꾼다. f64 로 정확히 표현되지 않는 값은 실행 시 오류다.
    Int64ToFloat64,
}

/// 값을 명시 변환한다. 변환이 없거나 `assert` 면 그대로 돌려준다.
pub fn convert_value(convert: Option<Conversion>, v: Value) -> Result<Value, TypeError> {
    let mismatch = |expected: &str, v: &Value| TypeError {
        kind: TypeErrorKind::TypeMismatch,
        path: String::new(),
        expected: expected.to_string(),
        actual: crate::types::describe_value(v),
    };
    match convert {
        None | Some(Conversion::Assert) => Ok(v),
        Some(Conversion::ToString) => match &v {
            Value::String(_) => Ok(v),
            Value::Bool(b) => Ok(Value::String(b.to_string())),
            Value::Number(n) if n.is_i64() => Ok(Value::String(n.to_string())),
            _ => Err(mismatch("string, int64 or boolean for to_string", &v)),
        },
        Some(Conversion::Int64ToFloat64) => {
            let i = crate::types::int64_of(&v).map_err(|kind| TypeError {
                kind,
                ..mismatch("int64", &v)
            })?;
            let f = i as f64;
            if f as i128 != i as i128 {
                return Err(TypeError {
                    kind: TypeErrorKind::OutOfRange,
                    path: String::new(),
                    expected: "an int64 that float64 represents exactly".into(),
                    actual: i.to_string(),
                });
            }
            serde_json::Number::from_f64(f)
                .map(Value::Number)
                .ok_or_else(|| mismatch("a finite float64", &v))
        }
    }
}

#[cfg(test)]
#[path = "tests/convert_tests.rs"]
mod tests;

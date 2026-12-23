//! 섹션마다의 변환. `to_doc`은 설정에서 문서로, `apply`는 문서에서 설정으로 옮긴다.
//!
//! 섹션 일부만 내보내는 구조체는 `..` 없이 분해한다. 새 필드가 생기면 컴파일이 멈춰 내보낼지 정하게 된다.

pub(crate) mod appearance;
pub(crate) mod bars;
pub(crate) mod general;
pub(crate) mod keybindings;
pub(crate) mod plugin_settings;
pub(crate) mod small;

use tasty_account_doc::{Problem, SectionError};

pub(crate) fn error(path: impl Into<String>, problem: Problem) -> SectionError {
    SectionError {
        path: path.into(),
        problem,
    }
}

/// 문서의 정해진 문자열로 옮긴다. 목록에 없으면 기본값을 쓰고 `path`를 적는다.
fn choice<T>(found: Option<T>, default: T, path: &str, repaired: &mut Vec<String>) -> T {
    found.unwrap_or_else(|| {
        repaired.push(path.to_owned());
        default
    })
}

/// 문서의 정수. TOML 정수를 넘는 값은 가장 큰 값으로 쓴다.
fn to_i64<T: TryInto<i64>>(value: T) -> i64 {
    value.try_into().unwrap_or(i64::MAX)
}

/// 32비트 정수. 넘치는 값은 가장 큰 값이 되어 섹션의 범위 규칙이 고친다.
fn to_u32<T: TryInto<u32>>(value: T) -> u32 {
    value.try_into().unwrap_or(u32::MAX)
}

/// 문서가 0 이상으로 확인한 정수. 이 기기의 정수가 담지 못하면 가장 큰 값으로 읽는다.
fn to_usize(value: i64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// 문서가 0 이상으로 확인한 정수.
fn to_u64(value: i64) -> u64 {
    value.unsigned_abs()
}

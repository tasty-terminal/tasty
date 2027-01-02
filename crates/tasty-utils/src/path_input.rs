//! 사람이 로컬 경로 칸에 넣은 값 하나를 해석 전에 보정한다.
//! 이미 확정된 파일명, CLI·IPC 원문, 원격 경로, 명령문과 인수에는 적용하지 않는다.
//! 적용 시점과 해석기의 역할은 `docs/concepts/path-resolution.md`에 있다.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathInput {
    /// 호출처의 경로 해석기에 넘길 값. 빈 값의 의미는 호출처가 정한다.
    pub text: String,
    /// 환경변수를 펼쳤으면 사용자가 결과를 확인할 수 있게 한다. 값은 로그에 남기지 않는다.
    pub expanded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathInputError {
    /// NUL이 있거나 보정 결과가 재처리 때 다른 경로로 바뀐다.
    Invalid,
    UnclosedQuote,
    NotOnePath,
    /// 오류에는 환경변수의 이름과 실패 이유만 담는다.
    Variable {
        name: String,
        fault: VariableFault,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableFault {
    Empty,
    NotUnicode,
    HasQuote,
    HasPercent,
}

impl fmt::Display for PathInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid local path input"),
            Self::UnclosedQuote => f.write_str("unclosed double quote in path"),
            Self::NotOnePath => f.write_str("double quotes must enclose a single path"),
            Self::Variable { name, fault } => {
                let reason = match fault {
                    VariableFault::Empty => "is empty",
                    VariableFault::NotUnicode => "is not valid Unicode",
                    VariableFault::HasQuote => "contains a double quote",
                    VariableFault::HasPercent => "contains a percent sign",
                };
                write!(f, "environment variable {name} {reason}")
            }
        }
    }
}

impl std::error::Error for PathInputError {}

/// Windows에서 바깥 공백과 큰따옴표 한 쌍을 벗기고 정의된 환경변수를 한 번 펼친다.
/// 다른 OS에서는 원문을 그대로 돌려준다. 파일 접근이나 기준 폴더 선택은 하지 않는다.
pub fn local_path_input(raw: &str) -> Result<PathInput, PathInputError> {
    #[cfg(windows)]
    {
        windows_rules(raw, &|name| match std::env::var_os(name) {
            None => Lookup::Undefined,
            Some(value) => match value.into_string() {
                Ok(value) => Lookup::Value(value),
                Err(_) => Lookup::NotUnicode,
            },
        })
    }
    #[cfg(not(windows))]
    {
        Ok(PathInput {
            text: raw.to_owned(),
            expanded: false,
        })
    }
}

#[cfg(any(windows, test))]
enum Lookup {
    Undefined,
    Value(String),
    NotUnicode,
}

#[cfg(any(windows, test))]
fn windows_rules(raw: &str, lookup: &dyn Fn(&str) -> Lookup) -> Result<PathInput, PathInputError> {
    if raw.contains('\0') {
        return Err(PathInputError::Invalid);
    }
    let raw = raw.trim();
    let path = match raw.matches('"').count() {
        0 => raw,
        2 if raw.starts_with('"') && raw.ends_with('"') => raw[1..raw.len() - 1].trim(),
        n if n % 2 == 1 => return Err(PathInputError::UnclosedQuote),
        _ => return Err(PathInputError::NotOnePath),
    };
    if !path.contains('%') || crate::path_resolve::is_url(path) {
        return Ok(PathInput {
            text: path.to_owned(),
            expanded: false,
        });
    }
    expand_variables(path, lookup)
}

#[cfg(any(windows, test))]
fn variable(name: &str, lookup: &dyn Fn(&str) -> Lookup) -> Result<Option<String>, VariableFault> {
    if name.is_empty() || name.contains(['=', '\\', '/', ':', '"']) {
        return Ok(None);
    }
    match lookup(name) {
        Lookup::Undefined => Ok(None),
        Lookup::NotUnicode => Err(VariableFault::NotUnicode),
        Lookup::Value(value) if value.is_empty() => Err(VariableFault::Empty),
        Lookup::Value(value) if value.contains('"') => Err(VariableFault::HasQuote),
        Lookup::Value(value) if value.contains('%') => Err(VariableFault::HasPercent),
        Lookup::Value(value) => Ok(Some(value)),
    }
}

#[cfg(any(windows, test))]
fn expand_variables(
    mut rest: &str,
    lookup: &dyn Fn(&str) -> Lookup,
) -> Result<PathInput, PathInputError> {
    let mut text = String::with_capacity(rest.len());
    let mut expanded = false;
    let mut expanded_since_percent = false;
    while let Some((prefix, after)) = rest.split_once('%') {
        text.push_str(prefix);
        if let Some((name, tail)) = after.split_once('%')
            && let Some(value) =
                variable(name, lookup).map_err(|fault| PathInputError::Variable {
                    name: name.to_owned(),
                    fault,
                })?
        {
            text.push_str(&value);
            expanded = true;
            expanded_since_percent = true;
            rest = tail;
            continue;
        }
        // 남은 두 % 사이에 값이 끼어 새 변수가 되면 다음 보정에서 경로가 바뀐다.
        if expanded_since_percent
            && let Some((_, name)) = text.rsplit_once('%')
            && !matches!(variable(name, lookup), Ok(None))
        {
            return Err(PathInputError::Invalid);
        }
        expanded_since_percent = false;
        text.push('%');
        rest = after;
    }
    text.push_str(rest);
    // 확장으로 생긴 바깥 공백을 자르면 다른 파일을 가리킬 수 있다.
    if text.trim() != text {
        return Err(PathInputError::Invalid);
    }
    Ok(PathInput { text, expanded })
}

#[cfg(test)]
mod tests;

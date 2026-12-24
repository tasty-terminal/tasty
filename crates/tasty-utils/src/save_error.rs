//! 파일을 저장하지 못한 이유. 로그와 응답이 쓰는 전체 글과, 파일 경로를 뺀 까닭을 함께 든다.
//!
//! 무엇이 저장되지 않았는지 이미 말하는 화면은 [`SaveError::cause`]만 보인다. 경로가 길어도 까닭이 잘리지 않는다.

use std::error::Error;
use std::fmt;
use std::io;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveError {
    text: String,
    /// 전체 글과 다를 때만 든다.
    cause: Option<String>,
}

impl SaveError {
    pub fn new(text: impl Into<String>, cause: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cause: Some(cause.into()),
        }
    }

    /// `error`를 `text`로 알린다. 까닭은 `error`나 그 원인이 [`SaveError`]면 그것의 까닭이고, 아니면 `text`다.
    pub fn told_as(text: impl Into<String>, error: &(dyn Error + 'static)) -> Self {
        Self {
            text: text.into(),
            cause: Self::find(error).map(|found| found.cause().to_owned()),
        }
    }

    /// 파일 경로가 없는 까닭.
    pub fn cause(&self) -> &str {
        self.cause.as_deref().unwrap_or(&self.text)
    }

    pub fn into_cause(self) -> String {
        self.cause.unwrap_or(self.text)
    }

    /// 전체 글과 까닭 앞에 같은 말을 붙인다.
    pub fn prefixed(self, prefix: &str) -> Self {
        Self {
            text: format!("{prefix}{}", self.text),
            cause: self.cause.map(|cause| format!("{prefix}{cause}")),
        }
    }

    /// `io::Error`의 `source`는 담긴 오류를 건너뛰므로 따로 꺼내 본다.
    fn find<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a Self> {
        let mut next = Some(error);
        while let Some(error) = next {
            let held = error
                .downcast_ref::<io::Error>()
                .and_then(io::Error::get_ref)
                .and_then(|held| held.downcast_ref::<Self>());
            if let Some(found) = error.downcast_ref::<Self>().or(held) {
                return Some(found);
            }
            next = error.source();
        }
        None
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl Error for SaveError {}

impl From<String> for SaveError {
    fn from(text: String) -> Self {
        Self { text, cause: None }
    }
}

impl From<&str> for SaveError {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<&io::Error> for SaveError {
    fn from(error: &io::Error) -> Self {
        Self::told_as(error.to_string(), error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cause_survives_an_io_error_and_the_text_stays_whole() {
        let inner = SaveError::new("/a/b is locked", "locked");
        let error = io::Error::other(inner);
        assert_eq!(error.to_string(), "/a/b is locked");
        let told = SaveError::told_as(format!("/a/c: {error}"), &error);
        assert_eq!(told.to_string(), "/a/c: /a/b is locked");
        assert_eq!(told.cause(), "locked");
        let unknown = told.prefixed("unknown: ");
        assert_eq!(unknown.to_string(), "unknown: /a/c: /a/b is locked");
        assert_eq!(unknown.cause(), "unknown: locked");
    }

    #[test]
    fn a_plain_error_is_its_own_cause() {
        let error = SaveError::from(&io::Error::other("full"));
        assert_eq!(
            (error.to_string().as_str(), error.cause()),
            ("full", "full")
        );
    }
}

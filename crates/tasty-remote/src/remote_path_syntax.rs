//! 연결한 원격 Tasty의 경로 문법을 attach descriptor에서 정한다.
//! 순서는 서버가 알린 `path_syntax`, 그다음 `pty_input`, 둘 다 없으면 경로마다 모양 추정이다.

use serde_json::Value;
use tasty_ipc::stream;
use tasty_utils::host_path::PathSyntax;

/// 한 연결의 원격 경로 문법과 그 근거.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteSyntax {
    /// 서버가 descriptor `path_syntax`로 알렸다.
    Announced(PathSyntax),
    /// `path_syntax`가 없거나 모르는 값이라 서버 PTY 입력 형식으로 정했다.
    /// Windows 빌드만 Windows 콘솔 입력을 알리므로 서버 OS와 같다.
    PtyInput(PathSyntax),
    /// 서버가 둘 다 알리지 않았다. 경로마다 [`PathSyntax::guess`]로 추정한다.
    Unknown,
}

impl RemoteSyntax {
    /// descriptor 원문에서 판정한다. `pty_input`은 키가 있을 때만 근거로 쓴다
    /// (구조체로 읽으면 없는 키가 VT로 채워져 구 서버와 구별되지 않는다).
    pub fn from_descriptor(descriptor: &Value) -> Self {
        if let Some(syntax) = descriptor
            .get(stream::DESCRIPTOR_PATH_SYNTAX)
            .and_then(Value::as_str)
            .and_then(PathSyntax::from_wire)
        {
            return Self::Announced(syntax);
        }
        match descriptor
            .get(stream::DESCRIPTOR_PTY_INPUT)
            .and_then(Value::as_str)
        {
            Some(stream::PTY_INPUT_WIN32_CONSOLE) => Self::PtyInput(PathSyntax::Windows),
            Some(stream::PTY_INPUT_VT) => Self::PtyInput(PathSyntax::Posix),
            _ => Self::Unknown,
        }
    }

    /// 원격이 준 경로 `sample`에 쓸 문법. 근거가 없으면 그 경로의 모양으로 추정한다.
    pub fn for_path(self, sample: &str) -> PathSyntax {
        match self {
            Self::Announced(syntax) | Self::PtyInput(syntax) => syntax,
            Self::Unknown => PathSyntax::guess(sample),
        }
    }

    /// 경로 모양으로 추정하는 연결인지. 연결 정보에 추정임을 보일 때 쓴다.
    pub fn is_guessed(self) -> bool {
        self == Self::Unknown
    }
}

#[cfg(test)]
#[path = "tests/remote_path_syntax_tests.rs"]
mod tests;

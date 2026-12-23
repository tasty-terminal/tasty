//! 요청을 받지 않은 까닭.

/// `network.*` 요청을 받지 않았을 때의 JSON-RPC 오류 코드. `data.reason`이 까닭이다.
pub const ERR_NETWORK_REFUSED: i32 = -32026;

/// 요청을 받지 않은 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// 프로그램이 읽는 까닭.
    pub reason: &'static str,
    /// 사람이 읽는 설명.
    pub message: String,
}

impl Refusal {
    pub(crate) fn new(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

    /// 요청 채널의 답으로 쓰는 JSON-RPC 오류 객체.
    pub(crate) fn error(&self) -> serde_json::Value {
        serde_json::json!({
            "code": ERR_NETWORK_REFUSED,
            "message": self.message,
            "data": { "reason": self.reason },
        })
    }
}

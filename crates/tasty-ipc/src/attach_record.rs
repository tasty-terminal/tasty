//! `attach.into_gui`의 연결 레코드 인자(`record`)의 이름과 기능 버전.
//! 구 GUI는 이 인자를 버리고 포트와 workspace만으로 접수(`queued:true`)할 수 있어, CLI는 이 인자를 실은
//! 요청을 보내기 전에 ipc.attach-record 지원을 확인한다. 서버 파서·capability 선언·CLI가 이 모듈의
//! 상수를 공유한다.

/// 협상 목록에 오르는 이름.
pub const CAPABILITY: &str = "ipc.attach-record";

/// 기능 버전.
pub const VERSION: u32 = 1;

/// 대상 포트의 연결 레코드 파일 경로.
pub const PARAM: &str = "record";

/// 이 인자를 받는 메서드.
pub const METHOD: &str = "attach.into_gui";

/// 해당 메서드에 `record`가 실렸으면 true다. 인자가 없는 기존 호출은 요구하지 않는다.
pub fn requested_by(method: &str, params: &serde_json::Value) -> bool {
    method == METHOD && params.get(PARAM).is_some_and(|v| !v.is_null())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_an_into_gui_request_with_a_record_requires_the_contract() {
        assert!(requested_by(METHOD, &json!({"port": 1, PARAM: "/r"})));
        assert!(!requested_by(METHOD, &json!({"port": 1})));
        assert!(!requested_by(METHOD, &json!({"port": 1, PARAM: null})));
        assert!(!requested_by("remote.attach", &json!({PARAM: "/r"})));
    }
}

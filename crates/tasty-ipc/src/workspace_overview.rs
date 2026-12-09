//! `workspace.overview` 의 응답 형식과 지원 선언. 원격 client 가 워크스페이스·서피스 목록과 점유를 한 번에 읽는다.
//!
//! 형식은 tasty-attach-protocol 이 정의하고 이 경로로 다시 내보낸다. 이 메서드를 모르는 구 서버는
//! [`crate::protocol::METHOD_NOT_FOUND`] 로 답하므로 client 는 오류 문자열이 아니라 그 코드로 미지원을 판정한다
//! ([`is_unsupported`]).

pub use tasty_attach_protocol::WORKSPACE_OVERVIEW_CAPABILITY as CAPABILITY;
pub use tasty_attach_protocol::{OverviewSurface, OverviewWorkspace, WorkspaceOverview};
/// [`CAPABILITY`] 의 버전.
pub const VERSION: u32 = 1;

/// `workspace.overview` 의 오류 응답이 "서버가 이 메서드를 모른다"인지. 숫자 코드만 본다.
pub fn is_unsupported(error: &crate::protocol::JsonRpcError) -> bool {
    error.code == crate::protocol::METHOD_NOT_FOUND
}

#[cfg(test)]
mod tests {
    use super::is_unsupported;
    use crate::protocol::{JsonRpcResponse, METHOD_NOT_FOUND};
    use serde_json::json;

    const METHOD: &str = "workspace.overview";

    /// Given 메서드 표와 디스패치에 이 이름이 없는 서버 When client 가 `workspace.overview` 를 부르면
    /// Then 선로의 `error.code` 는 `METHOD_NOT_FOUND`(-32601)이고 client 는 그 숫자로 미지원을 판정한다.
    /// 대조: 이 이름을 등록한 빌드가 디스패치 팔 없이 답하면 -32017 이고 미지원으로 읽지 않는다.
    #[test]
    fn a_server_that_does_not_know_the_method_answers_method_not_found() {
        assert!(
            crate::method_meta::is_registered_name(METHOD),
            "이 빌드의 표에는 있어야 한다"
        );
        let old = JsonRpcResponse::unrouted_in(json!(7), METHOD, None, false);
        let wire = serde_json::to_string(&old).expect("직렬화");
        let raw: serde_json::Value = serde_json::from_str(&wire).expect("JSON");
        assert_eq!(raw["error"]["code"], json!(-32601), "{wire}");
        let read: JsonRpcResponse = serde_json::from_str(&wire).expect("응답 형식");
        let error = read.error.expect("오류 응답이어야 한다");
        assert_eq!(error.code, METHOD_NOT_FOUND);
        assert!(is_unsupported(&error), "{wire}");

        let gated = JsonRpcResponse::unrouted_for_external_caller(json!(7), METHOD)
            .error
            .expect("오류 응답이어야 한다");
        assert_eq!(gated.code, -32017);
        assert!(!is_unsupported(&gated), "{gated:?}");
    }

    /// 판정은 메시지가 아니라 숫자다. 메시지가 달라도 -32601 이면 미지원, 메시지가 같아도 다른 코드면 아니다.
    #[test]
    fn the_verdict_reads_the_number_not_the_message() {
        let error = |code, message: &str| crate::protocol::JsonRpcError {
            code,
            message: message.into(),
            data: None,
        };
        assert!(is_unsupported(&error(-32601, "")));
        assert!(!is_unsupported(&error(
            -32603,
            "Method not found: workspace.overview"
        )));
    }
}

//! 연결의 첫 줄이 JSON-RPC 요청인지 가른다.
//!
//! 첫 줄이 요청이 아닌 연결은 IPC 클라이언트가 아니다. 같은 사용자 권한으로 도는 다른 프로토콜의
//! 클라이언트(브라우저의 웹 페이지 등)도 loopback 포트에 연결할 수 있으므로, 그런 연결의 뒤따르는 줄을
//! 요청으로 읽지 않고 아무것도 실행하지 않은 채 닫는다(docs/architecture/ipc-server.md "연결과 신뢰 범위").
//! 첫 줄 뒤의 해석할 수 없는 줄은 오류만 답하고 연결을 유지한다.

use super::TcpIpcServer;
use crate::ipc::protocol::{JsonRpcRequest, JsonRpcResponse};

/// 첫 줄로 읽은 요청과 입장 집계에 쓰는 trim 후 바이트 길이.
pub(super) struct FirstRequest {
    pub(super) request: JsonRpcRequest,
    pub(super) wire_bytes: usize,
}

/// 첫 줄을 분류한 결과.
pub(super) enum FirstLine {
    Request(FirstRequest),
    /// HTTP 요청줄 모양이다. 응답 없이 닫는다.
    HttpRequestLine,
    /// 그 밖의 요청이 아닌 줄(빈 줄 포함). 입력 원문을 응답에 넣지 않는다.
    NotARequest(String),
}

/// 다음 줄의 요청 판정과 같이 trim 한 뒤 역직렬화한다. 실패한 줄만 HTTP 모양인지 본다.
pub(super) fn classify(line: &str) -> FirstLine {
    let trimmed = line.trim();
    match serde_json::from_str::<JsonRpcRequest>(trimmed) {
        Ok(request) => FirstLine::Request(FirstRequest {
            request,
            wire_bytes: trimmed.len(),
        }),
        Err(_) if is_http_request_line(line) => FirstLine::HttpRequestLine,
        Err(_) => FirstLine::NotARequest("invalid first request".into()),
    }
}

/// 줄 끝의 LF 또는 CRLF 하나를 뗀 한 줄 전체가 `메서드 SP 대상 SP HTTP/숫자.숫자` 인가.
/// 메서드는 RFC 9110 token, 대상은 공백 없는 한 덩어리, 버전은 RFC 9112 형식이다. 메서드 목록이나
/// 대상의 모양은 제한하지 않는다. 개행 없이 연결이 끝나 줄 끝이 없는 줄도 같은 모양이면 HTTP 요청줄로 본다.
pub(super) fn is_http_request_line(line: &str) -> bool {
    let body = line
        .strip_suffix('\n')
        .map_or(line, |rest| rest.strip_suffix('\r').unwrap_or(rest));
    let mut fields = body.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return false;
    };
    !method.is_empty()
        && method.bytes().all(is_tchar)
        && !target.is_empty()
        && !target.chars().any(char::is_whitespace)
        && is_http_version(version)
}

fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

fn is_http_version(version: &str) -> bool {
    matches!(
        version.as_bytes(),
        [b'H', b'T', b'T', b'P', b'/', major, b'.', minor]
            if major.is_ascii_digit() && minor.is_ascii_digit()
    )
}

impl TcpIpcServer {
    /// HTTP 요청줄로 시작한 연결은 응답 없이 닫는다. 그 프로토콜의 클라이언트에 다른 프로토콜의 바이트를
    /// 돌려주지 않는다. 남은 요청 바이트를 비우지 않으므로 상대는 연결 재설정을 받을 수 있다.
    pub(super) fn refuse_http_first_line(peer: Option<std::net::SocketAddr>) {
        tracing::warn!(
            "IPC connection from {peer:?} closed: its first line was an HTTP request line, \
             not a JSON-RPC request — nothing ran"
        );
    }

    /// 요청이 아닌 첫 줄은 id null 파싱 오류를 한 줄 알린 뒤 닫는다. 정상 루프의 쓰기 timeout 보다
    /// 앞이므로 여기서 건다. 상대가 이미 보낸 바이트는 줄 상한 거절과 같은 방식으로 비운다.
    pub(super) fn refuse_non_request_first_line(
        writer: &mut std::net::TcpStream,
        peer: Option<std::net::SocketAddr>,
        parse_error: &str,
    ) {
        tracing::warn!(
            "IPC connection from {peer:?} closed: its first line was not a JSON-RPC request — nothing ran"
        );
        Self::arm_response_write_timeout(writer);
        let resp = JsonRpcResponse::error(
            serde_json::Value::Null,
            -32700,
            format!(
                "Parse error: {parse_error} — the first line of a connection must be a JSON-RPC \
                 request; nothing ran and the connection is closed"
            ),
        );
        Self::write_final_line(writer, &resp, peer);
        super::closing_drain::close_after_refusal(writer, "first-line");
    }
}

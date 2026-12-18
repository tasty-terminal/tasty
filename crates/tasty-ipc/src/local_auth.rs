//! 로컬 연결 첫 줄의 인증 봉투. 비밀은 요청 객체나 파싱 오류에 남기지 않는다.

use crate::{connection_record::ConnectionToken, protocol::JsonRpcRequest};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct Outgoing<'a> {
    connection_token: &'a str,
    #[serde(flatten)]
    request: &'a JsonRpcRequest,
}

#[derive(Deserialize)]
struct Incoming {
    connection_token: String,
    #[serde(flatten)]
    request: JsonRpcRequest,
}

/// 첫 요청만 수송 계층의 인증 값으로 감싼다. 결과를 기록하지 않는다.
pub fn encode_first(
    request: &JsonRpcRequest,
    token: &ConnectionToken,
) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec(&Outgoing {
        connection_token: token.expose_hex(),
        request,
    })
}

/// 로컬 RPC만 받는다. 스트림은 별도의 서명과 인증을 거쳐야 한다.
pub fn verify_first(line: &str, token: &ConnectionToken) -> Option<JsonRpcRequest> {
    let incoming: Incoming = serde_json::from_str(line).ok()?;
    (token.matches(incoming.connection_token.as_bytes())
        && incoming.request.method != crate::remote_link::STREAM_OPEN_METHOD)
        .then_some(incoming.request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_request_is_bound_to_one_generation_and_stripped_before_dispatch() {
        let token = ConnectionToken::issue().unwrap();
        let raw = r#"{"jsonrpc":"2.0","id":1,"method":"system.info","session_token":"child","params":{}}"#;
        let mut req: JsonRpcRequest = serde_json::from_str(raw).unwrap();
        let line = String::from_utf8(encode_first(&req, &token).unwrap()).unwrap();
        let result = verify_first(&line, &token).unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::to_value(&req).unwrap()
        );
        assert!(verify_first(raw, &token).is_none());
        assert!(verify_first(&line, &ConnectionToken::issue().unwrap()).is_none());
        let duplicate = line.replacen('{', r#"{"connection_token":"other","#, 1);
        assert!(verify_first(&duplicate, &token).is_none());
        for index in 0..64 {
            let mut bytes = line.as_bytes().to_vec();
            bytes[line.find(token.expose_hex()).unwrap() + index] ^= 1;
            assert!(verify_first(std::str::from_utf8(&bytes).unwrap(), &token).is_none());
        }
        req.method = crate::remote_link::STREAM_OPEN_METHOD.into();
        let stream = String::from_utf8(encode_first(&req, &token).unwrap()).unwrap();
        assert!(verify_first(&stream, &token).is_none());
    }
}

//! attach holder 가 mirror 터미널의 화면·원문 출력을 서버 원본에서 읽는 제어 메시지.
//!
//! mirror 터미널은 attach snapshot(보이는 화면만)과 그 뒤의 출력으로 화면을 다시 만든다. 보이는 화면은
//! 원본과 같지만 출력 보관 버퍼에는 attach 이전 원문이 없고 합성 snapshot 바이트가 앞에 붙으며, 손실 뒤
//! 재동기화는 유실을 `skipped` 로 남기지 않는다. 그래서 `surface.screen_text`·`surface.read_since_mark` 는
//! 이 메시지로 서버 터미널을 읽는다. 별도 포트·서비스 없이 기존 holder 연결의 Control 프레임으로 오간다.
//!
//! 구 서버는 이 event 를 모르고 버린다. client 는 attach descriptor 에 [`CAPABILITY`] 가 있는 연결에만 보낸다.

// 이름은 tasty-attach-protocol이 정의하고 이 경로로 다시 내보낸다.
pub use tasty_attach_protocol::TERMINAL_READ_CAPABILITY as CAPABILITY;
/// [`CAPABILITY`] 의 버전.
pub const VERSION: u32 = 1;

/// 결과 한 프레임의 JSON 직렬화 상한. 프레임 상한([`crate::stream::MAX_FRAME_LEN`])의 절반이다.
/// 원문은 제어 문자가 JSON 에서 최대 6바이트로 늘어나므로 서버는 읽을 원문 길이를 줄여 이 안에 맞춘다.
/// 화면 읽기가 이 상한을 넘으면 줄 수를 줄이지 않고 `too_large` 로 거절한다.
pub const RESULT_BUDGET: usize = (crate::stream::MAX_FRAME_LEN as usize) / 2;

/// 서버가 한 번에 읽는 원문 바이트 상한. 이어 읽기는 `next_cursor` 로 한다.
pub const OUTPUT_CHUNK: usize = 256 * 1024;

pub use tasty_attach_protocol::terminal_read::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_result_round_trip_with_their_event_tags() {
        let req = TerminalReadMsg::TerminalReadRequest {
            request_id: 7,
            surface_id: 515,
            op: ReadOp::Output {
                from: ReadFrom::Cursor {
                    cursor: 10,
                    stream: "s-1".into(),
                },
                max_bytes: Some(4),
                strip_ansi: true,
            },
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["event"], "terminal_read_request");
        assert_eq!(json["op"]["op"], "output");
        assert_eq!(json["op"]["from"]["from"], "cursor");
        assert_eq!(
            serde_json::from_value::<TerminalReadMsg>(json).unwrap(),
            req
        );

        let res = TerminalReadMsg::TerminalReadResult {
            request_id: 7,
            outcome: ReadOutcome::Err {
                code: -32602,
                message: "m".into(),
                data: serde_json::json!({ "reason": "stream_mismatch" }),
            },
        };
        let json = serde_json::to_value(&res).unwrap();
        assert_eq!(json["event"], "terminal_read_result");
        assert_eq!(
            serde_json::from_value::<TerminalReadMsg>(json).unwrap(),
            res
        );
    }

    #[test]
    fn other_control_events_do_not_parse_as_terminal_reads() {
        let other = serde_json::json!({ "event": "git_query_request", "request_id": 1 });
        assert!(serde_json::from_value::<TerminalReadMsg>(other).is_err());
    }
}

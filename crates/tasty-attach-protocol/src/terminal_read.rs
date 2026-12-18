use serde::{Deserialize, Serialize};

/// client → 서버 요청과 서버 → client 결과.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum TerminalReadMsg {
    /// `surface_id` 는 서버 쪽 id 다. 서버는 그 surface 의 workspace 를 이 연결이 점유했을 때만 읽는다.
    TerminalReadRequest {
        request_id: u64,
        surface_id: u32,
        op: ReadOp,
    },
    TerminalReadResult {
        request_id: u64,
        outcome: ReadOutcome,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ReadOp {
    /// `surface.screen_text` 와 같은 추출.
    ScreenText {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<usize>,
        #[serde(default)]
        show_dim: bool,
    },
    /// `surface.read_since_mark` 와 같은 원문 조회. 서버의 공유 마크는 읽지도 바꾸지도 않는다.
    Output {
        from: ReadFrom,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_bytes: Option<usize>,
        #[serde(default)]
        strip_ansi: bool,
    },
    /// 현재 stream 과 보관 끝 위치. mirror 의 마크를 정한다.
    Position,
}

/// 원문을 어디부터 읽을지. 마크도 client 가 보관한 서버 위치이므로 [`ReadFrom::Cursor`] 로 보낸다.
/// stream 이 다르면 마크든 호출자 cursor 든 같은 `stream_mismatch` 로 거절한다. 처음부터 조용히 읽지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum ReadFrom {
    Cursor {
        cursor: u64,
        stream: String,
    },
    /// 마크를 설정하지 않은 mirror. 로컬 미설정 마크처럼 보관 시작부터 읽고 잃은 앞부분은 `skipped` 로 알린다.
    Start,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReadOutcome {
    /// 로컬 IPC 응답의 `result` 와 같은 모양. `surface_id` 는 서버 id 이므로 client 가 바꾼다.
    Ok { result: serde_json::Value },
    /// 로컬 IPC 오류와 같은 code·message·data(`reason` 포함).
    Err {
        code: i32,
        message: String,
        #[serde(default)]
        data: serde_json::Value,
    },
}

//! stream.open을 첫 줄로 보내 JSON-RPC 연결을 바이너리 스트림으로 전환한다.
//! 프레임 형식과 코덱·mux·bulk 청크·읽기 실패 분류는 tasty-net-frame이 정의하고 이 경로로 다시 내보낸다.
//! 점유·mirror 처리는 상위 계층이 맡는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use tasty_net_frame::{
    BULK_CHUNK_HEADER_LEN, FRAME_HEADER_LEN, MAX_FRAME_LEN, ReadFailure, StreamFrame, StreamTag,
    decode_bulk_chunk, decode_mux, encode_bulk_chunk, encode_mux, read_frame, write_frame,
};
// attach Control 메시지·capability 이름·descriptor 키는 tasty-attach-protocol이 정의하고 이 경로로 다시 내보낸다.
pub use tasty_attach_protocol::{
    AttachedWorkspaceDescriptor, AttentionKindWire, DESCRIPTOR_CAPABILITIES,
    DESCRIPTOR_PATH_SYNTAX, DESCRIPTOR_PTY_INPUT, FORCE_DETACH_WORKSPACE_GONE,
    FORCE_DETACHED_EVENT, ForceDetachNotice, ForceDetachedControl, ForwardOrigin,
    INHERIT_CWD_CAPABILITY, INPUT_ACK_CAPABILITY, InheritCwd, NOTIFICATION_SOUND_CAPABILITY,
    PATH_SYNTAX_POSIX, PATH_SYNTAX_WINDOWS, PTY_INPUT_VT, PTY_INPUT_WIN32_CONSOLE,
    RESIZE_ACK_CAPABILITY, RESIZE_ACK_VERSION, STRUCTURAL_REASON_PATH_NOT_FOUND_PREFIX,
    STRUCTURAL_REASON_RESTORE_EMPTY, SplitAxis, StreamControl, StructuralOp,
    WORKSPACE_CLOSE_CAPABILITY, descriptor_wants_win32_console_input, force_detach_notice,
    local_pty_input,
};

/// Method name whose presence as the first JSON-RPC line upgrades a connection
/// to the streaming channel.
pub const STREAM_OPEN_METHOD: &str = "stream.open";

/// handshake에서 동일한 값인지 비교하는 프로토콜 버전. 변경하면 기존 peer 연결이 거절된다.
/// 추가 기능은 capability와 ClientLossNotify 같은 별도 선언으로 협상한다.
pub const STREAM_PROTO: u32 = 1;

/// Idle interval between application-level [`StreamTag::Ping`] heartbeats sent
/// by either peer's write side while no other frame has gone out. Real traffic
/// (Data/Control) counts as liveness too — a peer only falls back to sending a
/// bare Ping once this long has passed with nothing else to send.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

/// Default socket read timeout applied to attach streams. Six heartbeats' worth
/// of slack so transient jitter or a brief network stall doesn't trip a false
/// disconnect — a peer is declared dead only after missing several heartbeats
/// in a row.
pub const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(30);

/// New attach connections read their read timeout from this value once. Clones
/// share it, so a settings change reaches later connections while sockets that
/// are already open keep the timeout they were given.
#[derive(Clone, Debug)]
pub struct SharedHeartbeatTimeout(Arc<AtomicU64>);

impl Default for SharedHeartbeatTimeout {
    fn default() -> Self {
        Self(Arc::new(AtomicU64::new(HEARTBEAT_TIMEOUT.as_secs())))
    }
}

impl SharedHeartbeatTimeout {
    pub fn get(&self) -> Duration {
        Duration::from_secs(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, timeout: Duration) {
        self.0.store(timeout.as_secs(), Ordering::Relaxed);
    }
}

/// `params` of the `stream.open` handshake request.
#[derive(Debug, Serialize, Deserialize)]
pub struct StreamOpenParams {
    #[serde(default)]
    pub proto: u32,
    /// attach할 surface ID. 지정하면 handshake 뒤 점유와 초기 snapshot 전송을 요청한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<u32>,
    /// attach할 workspace ID. 터미널별 Data에는 surface ID prefix가 붙는다.
    /// target과 함께 지정하면 서버가 거절한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_workspace: Option<u32>,
    /// bulk 파일 연결을 묶을 workspace ID. 대화형 holder가 되지 않으며 Data는 파일 청크다.
    /// 서버는 해당 workspace에 활성 holder가 있어야 전송을 허용한다. 다른 target과 상호 배타다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bulk_workspace: Option<u32>,
}

/// Control payload the server sends immediately after a successful upgrade.
#[derive(Debug, Serialize, Deserialize)]
pub struct StreamAck {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<u32>,
    #[serde(default)]
    pub proto: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 다시 내보낸 코덱이 지금 peer와 같은 바이트를 쓰고 읽는지 고정한다.
    #[test]
    fn the_reexported_codec_keeps_the_wire_bytes() {
        let mut buf = Vec::new();
        write_frame(&mut buf, StreamTag::Data, &encode_mux(0x0102_0304, b"hi")).unwrap();
        write_frame(&mut buf, StreamTag::Ping, &[]).unwrap();
        write_frame(&mut buf, StreamTag::Data, &encode_bulk_chunk(7, 2, b"x")).unwrap();
        let expected: Vec<u8> = [
            &[0u8, 0, 0, 0, 6, 1, 2, 3, 4, b'h', b'i'][..],
            &[2, 0, 0, 0, 0],
            &[0, 0, 0, 0, 13, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 2, b'x'],
        ]
        .concat();
        assert_eq!(buf, expected);

        let mut r = buf.as_slice();
        let mux = read_frame(&mut r).unwrap();
        assert_eq!(decode_mux(&mux.payload), Some((0x0102_0304, &b"hi"[..])));
        assert_eq!(
            read_frame(&mut r).unwrap(),
            StreamFrame::new(StreamTag::Ping, Vec::new())
        );
        let bulk = read_frame(&mut r).unwrap();
        assert_eq!(decode_bulk_chunk(&bulk.payload), Some((7, 2, &b"x"[..])));
        assert!(r.is_empty());
        assert_eq!(FRAME_HEADER_LEN, 5);
        assert_eq!(BULK_CHUNK_HEADER_LEN, 12);
        assert_eq!(MAX_FRAME_LEN, 1 << 20);
    }

    #[test]
    fn heartbeat_timeout_has_jitter_margin_over_interval() {
        // 한 번의 지연으로 끊기지 않도록 heartbeat보다 충분히 긴 timeout을 유지한다.
        assert!(HEARTBEAT_TIMEOUT >= HEARTBEAT_INTERVAL * 2);
        assert_eq!(HEARTBEAT_TIMEOUT, HEARTBEAT_INTERVAL * 6);
    }

    #[test]
    fn open_params_target_workspace_roundtrip() {
        let p = StreamOpenParams {
            proto: 1,
            target: None,
            target_workspace: Some(9),
            bulk_workspace: None,
        };
        let s = serde_json::to_string(&p).unwrap();
        let back: StreamOpenParams = serde_json::from_str(&s).unwrap();
        assert_eq!(back.target_workspace, Some(9));
        assert_eq!(back.target, None);
        assert_eq!(back.bulk_workspace, None);
        let old: StreamOpenParams = serde_json::from_str(r#"{"proto":1}"#).unwrap();
        assert_eq!(old.target_workspace, None);
        assert_eq!(old.bulk_workspace, None);
    }

    #[test]
    fn open_params_bulk_workspace_roundtrip_and_backward_compat() {
        let p = StreamOpenParams {
            proto: 1,
            target: None,
            target_workspace: None,
            bulk_workspace: Some(7),
        };
        let s = serde_json::to_string(&p).unwrap();
        assert!(s.contains(r#""bulk_workspace":7"#));
        let back: StreamOpenParams = serde_json::from_str(&s).unwrap();
        assert_eq!(back.bulk_workspace, Some(7));
        assert_eq!(back.target, None);
        assert_eq!(back.target_workspace, None);
        let old: StreamOpenParams =
            serde_json::from_str(r#"{"proto":1,"target_workspace":3}"#).unwrap();
        assert_eq!(old.bulk_workspace, None);
        assert_eq!(old.target_workspace, Some(3));
    }

    #[test]
    fn adding_a_control_variant_does_not_move_the_handshake_version() {
        assert_eq!(STREAM_PROTO, 1);
    }
}

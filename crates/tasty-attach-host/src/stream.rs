//! stream.open을 첫 줄로 보내 JSON-RPC 연결을 바이너리 스트림으로 전환한다. handshake(v2)와 채널의
//! 시간 제한·Ping은 tasty-net-transport가 맡는다(tasty-net-transport).
//! 프레임 형식과 코덱·mux·bulk 청크·읽기 실패 분류는 tasty-net-frame이 정의하고 이 경로로 다시 내보낸다.
//! 점유·mirror 처리는 상위 계층이 맡는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub const MESH_EDIT_CAPABILITY: &str = "mesh_edit_relay";
pub use tasty_net_frame::{
    BULK_CHUNK_HEADER_LEN, FRAME_HEADER_LEN, MAX_FRAME_LEN, ReadFailure, StreamFrame, StreamTag,
    decode_bulk_chunk, decode_mux, encode_bulk_chunk, encode_mux, read_frame, write_frame,
};
// attach Control 메시지·capability 이름·descriptor 키는 tasty-attach-protocol이 정의하고 이 경로로 다시 내보낸다.
pub use tasty_attach_protocol::{
    ATTACH_REJECTED_FORCE_DETACHED, AttachRequest, AttachedWorkspaceDescriptor, AttentionKindWire,
    DESCRIPTOR_CAPABILITIES, DESCRIPTOR_PATH_SYNTAX, DESCRIPTOR_PTY_INPUT,
    FILE_WORKSPACE_CAPABILITY, FORCE_DETACH_WORKSPACE_GONE, FORCE_DETACH_YIELDED,
    FORCE_DETACHED_EVENT, ForceDetachNotice, ForceDetachedControl, ForwardOrigin,
    INHERIT_CWD_CAPABILITY, INPUT_ACK_CAPABILITY, INPUT_RECEIPT_CAPABILITY,
    INPUT_RECEIPT_INPUT_CLOSED, INPUT_RECEIPT_NOT_HOLDER, INPUT_RECEIPT_TARGET_RETIRED,
    INPUT_RECEIPT_UNSUPPORTED, InheritCwd, NOTIFICATION_SOUND_CAPABILITY, OfferQuery,
    PATH_SYNTAX_POSIX, PATH_SYNTAX_WINDOWS, PTY_INPUT_VT, PTY_INPUT_WIN32_CONSOLE,
    RESIZE_ACK_CAPABILITY, RESIZE_ACK_VERSION, RESIZE_REDRAW_CAPABILITY, RESIZE_REDRAW_VERSION,
    SPLIT_PLACEMENT_CAPABILITY, STRUCTURAL_REASON_PATH_NOT_FOUND_PREFIX,
    STRUCTURAL_REASON_RESTORE_EMPTY, SplitAxis, SplitPlacement, StreamControl, StructuralOp,
    WORKSPACE_CLOSE_CAPABILITY, descriptor_wants_win32_console_input, force_detach_notice,
    is_force_detached_refusal, local_pty_input,
};
pub use tasty_attach_protocol::{decode_control, outbound, reply, rpc};

/// 설정 `heartbeat_timeout_secs`의 기본값(30초). 설정을 읽기 전의 새 연결이 쓴다.
pub const DEFAULT_LINK_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// New attach connections read their read timeout from this value once. Clones
/// share it, so a settings change reaches later connections while sockets that
/// are already open keep the timeout they were given.
#[derive(Clone, Debug)]
pub struct SharedHeartbeatTimeout(Arc<AtomicU64>);

impl Default for SharedHeartbeatTimeout {
    fn default() -> Self {
        Self(Arc::new(AtomicU64::new(
            DEFAULT_LINK_READ_TIMEOUT.as_secs(),
        )))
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

    /// Control 변형을 더해도 handshake `PROTO`는 그대로다. 추가 기능은 capability로 협상한다.
    #[test]
    fn adding_a_control_variant_does_not_move_the_handshake_version() {
        assert_eq!(tasty_net_transport::PROTO, 2);
    }
}

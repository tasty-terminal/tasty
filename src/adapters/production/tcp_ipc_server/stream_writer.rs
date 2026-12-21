//! 스트림 연결의 쓰기 스레드. sink 큐를 채널에 쓰고 끝나면 채널을 닫는다.
//!
//! 쓰기 제한과 유휴 Ping은 라이브러리 채널이 맡는다(받는 쪽 `HeartbeatPolicy::WhenIdle`). 읽지 않는
//! client에 막힌 쓰기도 쓰기 제한에서 끝나므로 sink를 지우면 writer가 깨어 정리가 끝난다.

use super::*;
use crate::ipc::stream::StreamTag;
use tasty_ipc::remote_link::{ChannelWriter, EndReason, Finish};

impl TcpIpcServer {
    /// 서버가 끝내는 연결의 프레임. client는 Detach와 그보다 먼저 오는 `force_detached` Control
    /// 어느 쪽을 받아도 연결을 닫는다(`notify_detached`). 연결을 준비하는 동안의 강제 끊기가 보내는
    /// 사유 `force_detached`의 `attach_error`도 같다. 다른 attach 거절은 끝내는 프레임이 아니다. 뒤따르는
    /// Detach를 끝까지 쓰면 그 Detach가 끝내는 프레임이 되어 정상 종료(`finish`)로 닫는다. Detach가 큐에
    /// 들어가지 못했거나 쓰기에 실패해 끝내는 프레임을 하나도 쓰지 못하고 writer가 끝나면 양방향으로
    /// 닫는다(`close_after_writer`).
    pub(super) fn frame_ends_connection(tag: StreamTag, payload: &[u8]) -> bool {
        match tag {
            StreamTag::Detach => true,
            StreamTag::Control => {
                stream::force_detach_notice(payload).is_some()
                    || stream::is_force_detached_refusal(payload)
            }
            _ => false,
        }
    }

    /// 프레임 하나를 쓴다. 쓰기를 이어 가면 true, 실패했거나 Detach를 썼으면 false다.
    /// client는 연결을 끝내는 프레임을 받자마자 닫을 수 있다. 표지를 쓰기 전에 세워야 읽기 쪽이
    /// 뒤따르는 EOF를 먼저 처리해도 정상 종료로 본다. 끝내는 프레임을 끝까지 쓴 경우에만
    /// `wrote_ending`을 세운다. 채널을 어떻게 닫을지는 표지가 아니라 이 값으로 정한다.
    pub(super) fn write_stream_frame(
        w: &ChannelWriter,
        tag: StreamTag,
        payload: &[u8],
        client_id: StreamClientId,
        server_ending: &AtomicBool,
        wrote_ending: &mut bool,
    ) -> bool {
        let ends = Self::frame_ends_connection(tag, payload);
        if ends {
            server_ending.store(true, Ordering::Release);
        }
        if let Err(e) = w.write_frame(tag, payload) {
            tracing::warn!(
                "stream client {client_id}: {tag:?} 프레임 송신 실패로 쓰기를 멈춘다(수신 timeout과 별개인 송신 오류): {e}"
            );
            return false;
        }
        *wrote_ending |= ends;
        tag != StreamTag::Detach
    }

    /// sink 큐의 프레임을 채널에 쓴다. 서버가 연결을 끝내는 프레임은 쓰기 전에 `server_ending`을
    /// 세워 읽기 쪽이 뒤따르는 EOF를 정상 종료로 본다.
    pub(super) fn spawn_stream_write_thread(
        writer: ChannelWriter,
        sink_rx: tasty_ipc::stream_hub::SinkReceiver,
        client_id: StreamClientId,
        server_ending: Arc<AtomicBool>,
    ) -> thread::JoinHandle<()> {
        let mut w = writer;
        thread::spawn(move || {
            let mut wrote_ending = false;
            // sink가 해제되면(unregister) recv가 끝난다.
            while let Ok(frame) = sink_rx.recv_held() {
                if !frame.is_current() {
                    continue;
                }
                if !Self::write_stream_frame(
                    &w,
                    frame.tag,
                    &frame.payload,
                    client_id,
                    &server_ending,
                    &mut wrote_ending,
                ) {
                    break;
                }
            }
            Self::close_after_writer(&mut w, client_id, wrote_ending);
        })
    }

    /// writer가 끝나면 이 연결은 더 쓸 수 없으므로 채널을 닫는다.
    /// 끝내는 프레임을 끝까지 쓴 연결은 라이브러리 종료 순서(`ChannelWriter::finish`)를 따른다. 쓰기
    /// 쪽을 먼저 닫아 client가 통지를 다 읽은 뒤 EOF를 보게 하고, 읽기 쪽은 `run_stream_read_loop`가
    /// 그 뒤 첫 프레임이나 client의 EOF에서 끝낸다. client가 닫지 않고 Ping만 보내면 라이브러리
    /// reader가 Ping을 걸러 읽기 루프가 깨어나지 못하므로, drain 상한이 지나면 링크를 양방향으로 닫아
    /// 읽기 스레드와 연결 슬롯을 회수한다.
    /// 그 밖의 연결(sink 해제, 끝내는 프레임을 포함한 송신 실패)은 링크를 양방향으로 닫는다. 막힌
    /// 읽기도 깨워야 client가 EOF를 보고 읽기 루프도 끝난다(Windows의 진행 중 I/O 취소 포함).
    pub(super) fn close_after_writer(
        w: &mut ChannelWriter,
        client_id: StreamClientId,
        wrote_ending: bool,
    ) {
        if wrote_ending {
            if let Finish::DrainCapReached { .. } = w.finish() {
                tracing::debug!(
                    "stream client {client_id}: 통지 뒤 drain 상한 안에 읽기가 끝나지 않아 양쪽을 닫았다"
                );
            }
        } else {
            w.closer().force_close(EndReason::Forced);
        }
    }
}

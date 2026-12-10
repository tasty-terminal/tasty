//! `stream.open` 으로 시작한 연결: handshake v2 를 받아 attach 링크는 스트림 연결로, bulk 채널은 파일
//! 청크 연결로, 요청 채널은 IPC 명령 큐로 가는 처리기로 돌린다.

use std::io::BufReader;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use tasty_ipc::remote_link::{self, Accepted, AttachTarget, AttemptCancel, RawChannel};
use tasty_ipc::stream_hub::{StreamClientId, StreamContext, StreamInbound};

use super::{CommandQueue, StreamReadEnd, StreamSide, TcpIpcServer};
use crate::ipc::server::IpcWaker;
use crate::ipc::stream::StreamTag;

impl TcpIpcServer {
    /// `stream.open` 첫 줄로 시작한 연결. handshake v2를 받아들인 뒤 attach 링크는 스트림 연결로,
    /// bulk 채널은 파일 청크 연결로, 요청 채널은 `queue`로 주 스레드에 묻는 처리기로 돌린다. 연결
    /// 신원(토큰·서명·자기 자신)은 라이브러리가 검사한다. 원격 attach 신원이 없으면(기기 키를 쓸 수 없음)
    /// 아무것도 보내지 않고 닫는다.
    pub(super) fn handle_stream_connection(
        reader: BufReader<std::net::TcpStream>,
        writer: std::net::TcpStream,
        line: &str,
        side: StreamSide,
        requests: (&CommandQueue, &Option<IpcWaker>),
        peer: Option<std::net::SocketAddr>,
    ) {
        let StreamSide { ctx, remote } = side;
        let Some(remote) = remote else {
            tracing::warn!("stream client from {peer:?} closed: remote attach is off");
            return;
        };
        let buffered = Self::bytes_after_first_line(reader);
        let channel = match RawChannel::from_tcp(writer) {
            Ok(channel) => channel,
            Err(error) => {
                tracing::warn!(%error, "stream client from {peer:?} closed: the channel could not be set up");
                return;
            }
        };
        let read_timeout = ctx.heartbeat_timeout.get();
        let config = remote.config_for(read_timeout);
        // 라이브러리의 첫 줄은 끝의 LF 하나만 뺀 바이트다(`read_first_line`과 같은 모양). CR은 남겨야
        // 라이브러리가 받은 줄의 실제 길이로 handshake 첫 줄 상한을 잰다.
        let accepted = remote_link::accept_handshake(
            channel,
            line.strip_suffix('\n').unwrap_or(line).as_bytes(),
            buffered,
            &config,
            &AttemptCancel::new(),
        );
        match accepted {
            Ok(Accepted::Link(link)) => Self::run_stream_link(*link, &ctx, read_timeout, peer),
            Ok(Accepted::Bulk(bulk)) => Self::run_bulk_channel(bulk, &ctx, read_timeout, peer),
            Ok(Accepted::Request(server)) => {
                let (queue, waker) = requests;
                Self::run_request_channel(server, queue, waker, read_timeout, peer);
            }
            Err(error) => {
                tracing::info!(%error, "stream client from {peer:?}: handshake refused or failed");
            }
        }
    }

    /// 첫 줄을 읽은 reader가 이미 소켓에서 읽어 둔 나머지 바이트. handshake 다음 메시지의 앞부분이라
    /// 버리지 않고 채널 앞에 붙인다. reader(소켓 복제본)는 여기서 놓는다.
    pub(super) fn bytes_after_first_line(reader: BufReader<std::net::TcpStream>) -> Vec<u8> {
        reader.buffer().to_vec()
    }

    /// 받아들인 attach 링크. StreamHub에 등록한 뒤 점유를 메인 루프에 요청하고, 링크가 끝날 때까지
    /// 수신 프레임을 넘긴다. 연결 번호는 handshake ACK에 실린 번호다.
    fn run_stream_link(
        mut link: remote_link::Link,
        ctx: &StreamContext,
        read_timeout: Duration,
        peer: Option<std::net::SocketAddr>,
    ) {
        let (Some(client_id), Some((mut reader, writer))) = (link.client_id(), link.take_ordered())
        else {
            tracing::warn!("stream client from {peer:?}: the accepted link has no ordered channel");
            return;
        };
        let target = AttachTarget::parse(link.ext()).unwrap_or(AttachTarget::None);
        let sink_rx = ctx.hub.register(client_id);
        tracing::debug!("stream client {client_id} attached from {peer:?}");
        let server_ending = Arc::new(AtomicBool::new(false));
        let write_handle =
            Self::spawn_stream_write_thread(writer, sink_rx, client_id, server_ending.clone());
        Self::dispatch_stream_attach(ctx, client_id, target);
        let end = StreamReadEnd {
            client_id,
            peer,
            read_timeout,
            server_ending,
        };
        Self::run_stream_read_loop(ctx, &end, &mut reader);
        drop(reader);
        Self::finish_stream_connection(ctx, client_id, Some(write_handle), peer);
        // 링크는 쓰기·읽기가 다 끝난 뒤에 놓는다. 먼저 놓으면 남은 프레임을 쓰기 전에 닫힌다.
        drop(link);
    }

    /// 받아들인 bulk 채널. 부모 attach와 같은 workspace의 파일 청크를 받는다. 저장 허가는 전송
    /// 시작·commit 때 부모 연결이 그 workspace의 holder인지로 본다.
    fn run_bulk_channel(
        bulk: remote_link::BulkChannel,
        ctx: &StreamContext,
        read_timeout: Duration,
        peer: Option<std::net::SocketAddr>,
    ) {
        let Some(remote_link::BulkTarget { workspace, parent }) =
            remote_link::parse_bulk_ext(bulk.ext())
        else {
            tracing::warn!("bulk client from {peer:?}: the accepted channel names no workspace");
            return;
        };
        let remote_link::BulkChannel {
            mut reader,
            writer,
            closer,
            ..
        } = bulk;
        let client_id = ctx.hub.alloc_id();
        let sink_rx = ctx.hub.register(client_id);
        ctx.hub.register_bulk(client_id, workspace, parent);
        tracing::debug!(
            "bulk client {client_id} for workspace {workspace} under client {parent} from {peer:?}"
        );
        let server_ending = Arc::new(AtomicBool::new(false));
        let write_handle =
            Self::spawn_stream_write_thread(writer, sink_rx, client_id, server_ending.clone());
        let end = StreamReadEnd {
            client_id,
            peer,
            read_timeout,
            server_ending,
        };
        Self::run_stream_read_loop(ctx, &end, &mut reader);
        drop(reader);
        Self::finish_stream_connection(ctx, client_id, Some(write_handle), peer);
        drop(closer);
    }

    /// sink 등록을 해제하고 writer 종료를 기다린 뒤 메인 루프에 연결 종료를 알린다.
    fn finish_stream_connection(
        ctx: &StreamContext,
        client_id: StreamClientId,
        write_handle: Option<thread::JoinHandle<()>>,
        peer: Option<std::net::SocketAddr>,
    ) {
        ctx.hub.unregister(client_id); // drops the sink sender → write thread exits
        if write_handle.is_some_and(|handle| handle.join().is_err()) {
            tracing::warn!("IPC writer thread panicked during connection cleanup");
        }
        // 메인 루프가 남아 있으면 이 연결의 점유를 해제한다. 이미 종료됐으면 통지 실패를 무시한다.
        if ctx
            .inbound_tx
            .send(StreamInbound::Disconnected { client_id })
            .is_ok()
        {
            (ctx.waker)();
        }
        tracing::debug!("stream client {} disconnected from {:?}", client_id, peer);
    }

    /// 점유·스냅샷·출력 tap은 엔진을 소유한 메인 루프에 맡긴다. 결과는 별도 Control로 보낸다.
    fn dispatch_stream_attach(
        ctx: &StreamContext,
        client_id: StreamClientId,
        target: AttachTarget,
    ) {
        let inbound = match target {
            AttachTarget::Workspace(target_workspace_id) => StreamInbound::AttachWorkspaceRequest {
                client_id,
                target_workspace_id,
            },
            AttachTarget::Surface(target_surface_id) => StreamInbound::AttachRequest {
                client_id,
                target_surface_id,
            },
            AttachTarget::None => return,
        };
        if ctx.inbound_tx.send(inbound).is_ok() {
            (ctx.waker)();
        }
    }

    /// 수신 프레임을 메인 루프로 넘겨 입력·크기 변경 등을 처리한다. Ping은 채널이 걸러 낸다.
    /// 읽기 오류로 끝나면 원인을 분류해 남긴다. client의 Detach와 메인 루프 소멸은 정상 종료다.
    pub(super) fn run_stream_read_loop(
        ctx: &StreamContext,
        end: &StreamReadEnd,
        reader: &mut remote_link::ChannelReader,
    ) {
        let client_id = end.client_id;
        loop {
            match reader.read_frame() {
                Ok(frame) if frame.tag == StreamTag::Detach => {
                    tracing::debug!("stream client {client_id}: client가 Detach로 연결을 끝냈다");
                    break;
                }
                Ok(_) if end.server_ending.load(Ordering::Acquire) => {
                    // 통지를 보낸 연결은 client가 닫지 않고 계속 보내도 서버가 끝낸다.
                    tracing::debug!(
                        "stream client {client_id}: 서버가 끝낸 연결의 수신 프레임을 버리고 닫는다"
                    );
                    break;
                }
                Ok(frame) => {
                    if ctx
                        .inbound_tx
                        .send(StreamInbound::Frame { client_id, frame })
                        .is_err()
                    {
                        break; // main loop gone
                    }
                    (ctx.waker)();
                }
                Err(e) => {
                    end.log_read_error(&e);
                    break;
                }
            }
        }
    }
}

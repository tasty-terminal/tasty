//! `stream.open` 으로 시작한 연결: handshake v2 를 받아 attach 링크는 스트림 연결로, bulk 채널은 파일
//! 청크 연결로, 요청 채널은 IPC 명령 큐로 가는 처리기로 돌린다.

use std::io::BufReader;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use tasty_ipc::client::stream::reverse;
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
        let StreamSide { ctx, remote, .. } = side;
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
            #[cfg(feature = "gui")]
            Ok(Accepted::Link(link)) if link.peer().local_holds() => {
                if remote.accept_mirror(link) {
                    (ctx.waker)();
                }
            }
            Ok(Accepted::Link(link)) => {
                if let Some(provider) = remote_link::ProviderLink::accepted(*link) {
                    Self::run_stream_link(provider, &ctx, read_timeout, peer);
                }
            }
            Ok(Accepted::Bulk(bulk)) if reverse::is_reply(bulk.ext()) => reverse::deliver(bulk),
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
    /// True only for loss of a live link. Neither side's explicit detach retries.
    pub(crate) fn run_stream_link(
        provider: remote_link::ProviderLink,
        ctx: &StreamContext,
        read_timeout: Duration,
        peer: Option<std::net::SocketAddr>,
    ) -> bool {
        let options = provider.options().clone();
        let (mut link, target, client_id) = provider.into_parts();
        let Some((mut reader, writer)) = link.take_ordered() else {
            tracing::warn!("stream client from {peer:?}: the accepted link has no ordered channel");
            return false;
        };
        let single = match target {
            AttachTarget::Surface(id)
                if link.peer().holder() == Some(remote_link::Holder::Acceptor) =>
            {
                Some(id)
            }
            _ => None,
        };
        let sink_rx = ctx.hub.register_provider(client_id, single);
        tracing::debug!("stream client {client_id} attached from {peer:?}");
        let server_ending = Arc::new(AtomicBool::new(false));
        let write_handle =
            Self::spawn_stream_write_thread(writer, sink_rx, client_id, server_ending.clone());
        Self::dispatch_stream_attach(ctx, client_id, target, options);
        let end = StreamReadEnd {
            client_id,
            peer,
            read_timeout,
            server_ending,
        };
        let offered = match target {
            AttachTarget::Workspace(workspace)
                if link.peer().holder() == Some(remote_link::Holder::Acceptor) =>
            {
                Some((&link, workspace))
            }
            _ => None,
        };
        let lost = Self::read_with_offer(ctx, &end, &mut reader, offered);
        let unexpected = lost && ctx.hub.client_binding(client_id).is_some();
        drop(reader);
        Self::finish_stream_connection(ctx, client_id, Some(write_handle), peer);
        // 링크는 쓰기·읽기가 다 끝난 뒤에 놓는다. 먼저 놓으면 남은 프레임을 쓰기 전에 닫힌다.
        drop(link);
        unexpected && !end.server_ending.load(Ordering::Acquire)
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
        Self::serve_bulk(
            bulk,
            ctx,
            read_timeout,
            peer,
            remote_link::BulkTarget { workspace, parent },
        );
    }
    fn serve_bulk(
        bulk: remote_link::BulkChannel,
        ctx: &StreamContext,
        read_timeout: Duration,
        peer: Option<std::net::SocketAddr>,
        remote_link::BulkTarget { workspace, parent }: remote_link::BulkTarget,
    ) {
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
        options: remote_link::AttachOptions,
    ) {
        let inbound = match target {
            AttachTarget::Workspace(target_workspace_id) => StreamInbound::AttachWorkspaceRequest {
                client_id,
                target_workspace_id,
                options,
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
    ) -> bool {
        Self::read_with_offer(ctx, end, reader, None)
    }
    fn read_with_offer(
        ctx: &StreamContext,
        end: &StreamReadEnd,
        reader: &mut remote_link::ChannelReader,
        offered: Option<(&remote_link::Link, u32)>,
    ) -> bool {
        let client_id = end.client_id;
        let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();
        let single = ctx.hub.offered_surface(client_id);
        let mut assembly = tasty_ipc::mesh_input::InputAssembly::default();
        loop {
            match reader.read_frame() {
                Ok(frame) if frame.tag == StreamTag::Detach => {
                    tracing::debug!("stream client {client_id}: client가 Detach로 연결을 끝냈다");
                    return false;
                }
                Ok(_) if end.server_ending.load(Ordering::Acquire) => {
                    // 통지를 보낸 연결은 client가 닫지 않고 계속 보내도 서버가 끝낸다.
                    tracing::debug!(
                        "stream client {client_id}: 서버가 끝낸 연결의 수신 프레임을 버리고 닫는다"
                    );
                    return false;
                }
                Ok(mut frame) => {
                    if frame.tag == StreamTag::Control
                        && frame.payload.len() <= 128
                        && let Some((link, workspace)) = offered
                        && let Some(parent) = link.client_id()
                        && let Some(ext) = reverse::response_ext(
                            &frame.payload,
                            remote_link::BulkTarget { workspace, parent },
                        )
                    {
                        workers.retain(|worker| !worker.is_finished());
                        if workers.len() < 4
                            && let Ok(channel) = link.open_bulk(Some(&ext))
                        {
                            let ctx = ctx.clone();
                            let timeout = end.read_timeout;
                            let peer = end.peer;
                            if let Ok(handle) = thread::Builder::new()
                                .name("reverse-bulk".into())
                                .spawn(move || {
                                    Self::serve_bulk(
                                        channel,
                                        &ctx,
                                        timeout,
                                        peer,
                                        remote_link::BulkTarget {
                                            workspace,
                                            parent: client_id,
                                        },
                                    )
                                })
                            {
                                workers.push(handle)
                            }
                        }
                        continue;
                    }
                    if let Some(surface) = single
                        && frame.tag == StreamTag::Data
                    {
                        let Some((id, data)) = crate::ipc::stream::decode_mux(&frame.payload)
                        else {
                            continue;
                        };
                        if id != surface {
                            continue;
                        }
                        frame.payload = data.to_vec();
                    }
                    let inbound = if frame.tag == StreamTag::MeshData {
                        let Some((surface_id, input)) = assembly.push(&frame.payload) else {
                            continue;
                        };
                        StreamInbound::MeshInput {
                            client_id,
                            surface_id,
                            input,
                        }
                    } else {
                        assembly = Default::default();
                        StreamInbound::Frame { client_id, frame }
                    };
                    if ctx.inbound_tx.send(inbound).is_err() {
                        return false; // main loop gone
                    }
                    (ctx.waker)();
                }
                Err(e) => {
                    end.log_read_error(&e);
                    return true;
                }
            }
        }
    }
}

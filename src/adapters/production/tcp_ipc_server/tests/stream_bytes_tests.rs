//! 서버 쓰기 스레드와 읽기 루프를 실제 소켓으로 잰다. 서버 쪽은 handshake 없이 라이브러리 채널로
//! 감싼 소켓(`RawChannel::framed`)이고 client 쪽은 프레임을 직접 읽는 소켓이다. 서버의 유휴 Ping
//! 간격을 길게 두어 client가 읽는 프레임에 Ping이 섞이지 않는다.

use super::*;
use crate::ipc::stream::StreamTag;
use tasty_ipc::remote_link::{
    ChannelConfig, ChannelReader, ChannelWriter, HeartbeatPolicy, RawChannel,
};
use tasty_ipc::{
    stream::StreamFrame,
    stream_hub::{PublicationFence, PushResult, StreamHub},
};
const FULL: usize = stream::MAX_FRAME_LEN as usize + stream::FRAME_HEADER_LEN;

/// 서버 채널의 설정: 읽기·쓰기 제한 60초, Ping은 유휴 60초 뒤.
fn server_config() -> ChannelConfig {
    ChannelConfig {
        read_timeout: Duration::from_secs(60),
        write_timeout: Duration::from_secs(60),
        heartbeat: HeartbeatPolicy::WhenIdle,
        heartbeat_interval: Duration::from_secs(60),
        drain_cap: Duration::from_secs(2),
    }
}

/// client 소켓(읽기 기한 2초)과 서버 채널의 읽기·쓰기 반쪽.
fn sockets() -> (std::net::TcpStream, ChannelReader, ChannelWriter) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let (server, _) = listener.accept().unwrap();
    let framed = RawChannel::from_tcp(server)
        .unwrap()
        .framed(&server_config())
        .unwrap();
    (client, framed.reader, framed.writer)
}
#[test]
fn actual_socket_writer_skips_retired_document_and_writes_live_frame() {
    let (mut client, _server_reader, server) = sockets();
    let hub = StreamHub::new();
    let rx = hub.register(5);
    let binding = hub.client_binding(5).unwrap();
    let owner = PublicationFence::default();
    let reservation = hub
        .reserve_frame(5, &binding, FULL)
        .unwrap()
        .for_owner(&owner);
    assert_eq!(
        hub.push_reserved(
            reservation,
            StreamFrame::new(StreamTag::Control, b"retired".to_vec())
        ),
        PushResult::Sent
    );
    drop(owner);
    assert_eq!(
        hub.push(5, StreamFrame::new(StreamTag::Control, b"live".to_vec())),
        PushResult::Sent
    );
    assert_eq!(
        hub.push(5, StreamFrame::new(StreamTag::Detach, vec![])),
        PushResult::Sent
    );
    let server_ending = Arc::new(AtomicBool::new(false));
    let writer = TcpIpcServer::spawn_stream_write_thread(server, rx, 1, server_ending.clone());
    assert_eq!(stream::read_frame(&mut client).unwrap().payload, b"live");
    assert_eq!(
        stream::read_frame(&mut client).unwrap().tag,
        StreamTag::Detach
    );
    writer.join().unwrap();
    // 읽기 루프가 뒤따르는 EOF를 정상 종료로 보도록 Detach 송신을 표시한다.
    assert!(server_ending.load(Ordering::Acquire));
    assert!(stream::read_frame(&mut client).is_err());
    assert!(hub.reserve_frame(5, &binding, FULL).is_some());
}
/// client는 끝내는 프레임을 받자마자 닫을 수 있으므로 표지는 쓰기 전에 선다.
/// 쓰기 쪽을 미리 닫아 쓰기가 반드시 실패하게 해, 쓰기 뒤에 세우는 순서를 검출한다.
#[test]
fn the_ending_mark_is_set_before_the_frame_write_starts() {
    let cases = [
        (StreamFrame::new(StreamTag::Detach, vec![]), true),
        (
            StreamFrame::new(
                StreamTag::Control,
                br#"{"event":"force_detached","reason":"local"}"#.to_vec(),
            ),
            true,
        ),
        (
            StreamFrame::new(StreamTag::Control, b"live".to_vec()),
            false,
        ),
        // 연결을 준비하는 동안의 강제 끊기는 `force_detached` 대신 이 거절로 끝난다.
        (
            StreamFrame::new(
                StreamTag::Control,
                br#"{"event":"attach_error","holder":null,"reason":"force_detached"}"#.to_vec(),
            ),
            true,
        ),
        // 일반 attach 거절은 바꾸지 않는다(뒤따르는 Detach가 끝낸다).
        (
            StreamFrame::new(
                StreamTag::Control,
                br#"{"event":"attach_error","holder":41,"reason":"already_attached"}"#.to_vec(),
            ),
            false,
        ),
    ];
    for (frame, ends) in cases {
        let tag = frame.tag;
        let (_client, _server_reader, mut server) = sockets();
        server.half_close().unwrap();
        let hub = StreamHub::new();
        let rx = hub.register(5);
        assert_eq!(hub.push(5, frame), PushResult::Sent);
        let server_ending = Arc::new(AtomicBool::new(false));
        let writer = TcpIpcServer::spawn_stream_write_thread(server, rx, 1, server_ending.clone());
        writer.join().unwrap();
        assert_eq!(server_ending.load(Ordering::Acquire), ends, "{tag:?}");
    }
}

#[test]
fn actual_socket_writer_discards_old_registration_without_publishing_to_replacement() {
    let (mut client, _server_reader, server) = sockets();
    let hub = StreamHub::new();
    let rx = hub.register(5);
    assert_eq!(
        hub.push(5, StreamFrame::new(StreamTag::Control, b"old".to_vec())),
        PushResult::Sent
    );
    let replacement = hub.register(5);
    let writer =
        TcpIpcServer::spawn_stream_write_thread(server, rx, 1, Arc::new(AtomicBool::new(false)));
    writer.join().unwrap();
    assert!(stream::read_frame(&mut client).is_err());
    assert!(replacement.try_recv().is_err());
    assert!(
        hub.reserve_frame(5, &hub.client_binding(5).unwrap(), FULL)
            .is_some()
    );
}

#[test]
fn actual_socket_writer_rechecks_authority_before_publishing_queued_frame() {
    let (mut client, _server_reader, server) = sockets();
    let hub = StreamHub::new();
    let rx = hub.register(5);
    let binding = hub.client_binding(5).unwrap();
    let current = Arc::new(AtomicBool::new(true));
    let check = current.clone();
    let reservation = hub
        .reserve_frame(5, &binding, FULL)
        .unwrap()
        .with_guard(Arc::new(move || check.load(Ordering::Acquire)));
    assert_eq!(
        hub.push_reserved(
            reservation,
            StreamFrame::new(StreamTag::Control, b"obsolete authority".to_vec())
        ),
        PushResult::Sent
    );
    current.store(false, Ordering::Release);
    hub.push(5, StreamFrame::new(StreamTag::Control, b"current".to_vec()));
    hub.push(5, StreamFrame::new(StreamTag::Detach, vec![]));
    let writer =
        TcpIpcServer::spawn_stream_write_thread(server, rx, 1, Arc::new(AtomicBool::new(false)));
    assert_eq!(stream::read_frame(&mut client).unwrap().payload, b"current");
    assert_eq!(
        stream::read_frame(&mut client).unwrap().tag,
        StreamTag::Detach
    );
    writer.join().unwrap();
    assert!(stream::read_frame(&mut client).is_err());
    assert!(hub.reserve_frame(5, &binding, FULL).is_some());
}

/// 실제 연결은 읽기 스레드가 채널의 읽기 반쪽을 들고 있어 writer가 끝나도 소켓이 남는다.
/// 서버가 끝낸 연결이면 writer가 쓰기 쪽을 닫아 client가 통지 뒤 EOF를 본다.
#[test]
fn a_server_ended_connection_reaches_the_client_as_eof_while_the_reader_holds_the_socket() {
    let (mut client, reader_copy, server) = sockets();
    let hub = StreamHub::new();
    let rx = hub.register(5);
    for frame in [
        StreamFrame::new(
            StreamTag::Control,
            br#"{"event":"force_detached","reason":"force_detach"}"#.to_vec(),
        ),
        StreamFrame::new(StreamTag::Detach, vec![]),
    ] {
        assert_eq!(hub.push(5, frame), PushResult::Sent);
    }
    let writer =
        TcpIpcServer::spawn_stream_write_thread(server, rx, 1, Arc::new(AtomicBool::new(false)));
    assert_eq!(
        stream::read_frame(&mut client).unwrap().tag,
        StreamTag::Control
    );
    assert_eq!(
        stream::read_frame(&mut client).unwrap().tag,
        StreamTag::Detach
    );
    writer.join().unwrap();
    let after = stream::read_frame(&mut client).unwrap_err();
    assert_eq!(after.kind(), std::io::ErrorKind::UnexpectedEof, "{after}");
    drop(reader_copy);
}

/// 통지를 보낸 뒤 client가 닫지 않고 계속 보내도 읽기 루프가 끝나고 프레임을 넘기지 않는다.
#[test]
fn the_read_loop_ends_on_the_first_frame_after_the_server_ended_the_connection() {
    let (mut client, mut server_reader, _server_writer) = sockets();
    let (inbound_tx, inbound_rx) = mpsc::channel();
    let ctx = StreamContext {
        hub: StreamHub::new(),
        inbound_tx,
        waker: Arc::new(|| {}),
        heartbeat_timeout: Default::default(),
    };
    let end = StreamReadEnd {
        client_id: 5,
        peer: None,
        read_timeout: Duration::from_secs(30),
        server_ending: Arc::new(AtomicBool::new(true)),
    };
    stream::write_frame(&mut client, StreamTag::Data, b"after").unwrap();
    let done = std::thread::spawn(move || {
        TcpIpcServer::run_stream_read_loop(&ctx, &end, &mut server_reader);
    });
    let started = std::time::Instant::now();
    done.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(inbound_rx.try_recv().is_err());
}

/// Given 서버가 끝내는 프레임(force_detached·Detach)을 보낸 연결, When client가 닫지 않고 Ping만 계속
/// 보내면, Then 라이브러리 reader가 Ping을 걸러도 drain 상한 뒤 링크가 닫혀 읽기 루프와 writer가 끝난다.
/// 서버 읽기 기한(60초)으로는 끝나지 않는다(Ping이 기한을 새로 연다).
#[test]
fn a_client_that_only_pings_after_the_server_ended_still_frees_the_reader() {
    let (mut client, mut server_reader, server) = sockets();
    let hub = StreamHub::new();
    let rx = hub.register(5);
    for frame in [
        StreamFrame::new(
            StreamTag::Control,
            br#"{"event":"force_detached","reason":"force_detach"}"#.to_vec(),
        ),
        StreamFrame::new(StreamTag::Detach, vec![]),
    ] {
        assert_eq!(hub.push(5, frame), PushResult::Sent);
    }
    let (inbound_tx, inbound_rx) = mpsc::channel();
    let ctx = StreamContext {
        hub: hub.clone(),
        inbound_tx,
        waker: Arc::new(|| {}),
        heartbeat_timeout: Default::default(),
    };
    let server_ending = Arc::new(AtomicBool::new(false));
    let end = StreamReadEnd {
        client_id: 5,
        peer: None,
        read_timeout: Duration::from_secs(60),
        server_ending: server_ending.clone(),
    };
    let (read_done_tx, read_done) = mpsc::channel();
    let reading = std::thread::spawn(move || {
        TcpIpcServer::run_stream_read_loop(&ctx, &end, &mut server_reader);
        drop(server_reader);
        read_done_tx.send(()).unwrap();
    });
    let writer = TcpIpcServer::spawn_stream_write_thread(server, rx, 5, server_ending);
    assert_eq!(
        stream::read_frame(&mut client).unwrap().tag,
        StreamTag::Control
    );
    assert_eq!(
        stream::read_frame(&mut client).unwrap().tag,
        StreamTag::Detach
    );
    // client는 닫지 않고 Ping만 보낸다. 링크가 닫히면 쓰기가 실패해 멈춘다.
    let pinging = std::thread::spawn(move || {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(10) {
            if stream::write_frame(&mut client, StreamTag::Ping, &[]).is_err() {
                return;
            }
            tasty_utils::time::sleep(Duration::from_millis(100));
        }
    });
    // drain 상한(2초) 뒤 닫힌다. 여유를 두되 서버 읽기 기한(60초)보다 훨씬 이르다.
    read_done
        .recv_timeout(Duration::from_secs(6))
        .expect("the read loop ended while the client kept pinging");
    writer.join().unwrap();
    reading.join().unwrap();
    pinging.join().unwrap();
    assert!(
        inbound_rx.try_recv().is_err(),
        "a Ping reached the main loop"
    );
}

/// 강제 끊김을 실제 writer와 소켓으로 끝까지 잰다. 읽기 스레드가 채널의 읽기 반쪽을 들고 있고,
/// 연결 정리(`finish_stream_connection`의 `unregister`)가 writer보다 먼저 와도
/// 통지를 넣었다고 답한 연결은 그 통지를 소켓에 쓰고, 못 넣은 연결은 곧바로 닫혀야 한다.
/// `blocked_reader`면 writer를 돌리기 전에 서버 읽기 반쪽에서 읽기를 걸어 둔다([`BlockedRead`]).
/// 곧바로 양쪽을 닫는 경로에서만 쓴다. 쓰기 쪽부터 닫는 경로는 drain 상한(2초)까지 읽기 쪽을 열어 두므로
/// 깨움 판정(2초 안)에 맞지 않는다.
/// 돌려주는 값은 응답의 `notified`, client가 받은 태그, client 읽기가 끝난 오류, 걸어 둔 읽기,
/// 읽기 스레드가 들고 있는 읽기 반쪽(걸어 두지 않았을 때), 그리고 아직 열어 둔 client 소켓이다.
fn force_detach_over_a_socket(
    free_slots: usize,
    blocked_reader: bool,
) -> (
    bool,
    Vec<StreamTag>,
    std::io::Error,
    Option<BlockedRead>,
    Option<ChannelReader>,
    std::net::TcpStream,
) {
    let (mut client, server_reader, server) = sockets();
    let (blocked, reader_copy) = if blocked_reader {
        (Some(BlockedRead::start(server_reader)), None)
    } else {
        (None, Some(server_reader))
    };
    let hub = StreamHub::new();
    let holder = hub.alloc_id();
    let rx = hub.register(holder);
    while hub.push(holder, StreamFrame::new(StreamTag::Data, vec![0])) == PushResult::Sent {}
    for _ in 0..free_slots {
        rx.recv().unwrap();
    }
    let (_state, mut session) = crate::state::tests::test_state();
    let notified = {
        let mut engine = session.borrow_mut();
        engine.remote.set_notifier(hub.clone());
        engine.live.occupancy.acquire(10, holder).unwrap();
        engine.force_detach(10).expect("held").notified
    };
    // 읽기 루프가 먼저 끝나 정리가 sink를 지운 순서를 만든다.
    hub.unregister(holder);
    let writer =
        TcpIpcServer::spawn_stream_write_thread(server, rx, 1, Arc::new(AtomicBool::new(false)));
    let mut tags = Vec::new();
    let end = loop {
        match stream::read_frame(&mut client) {
            Ok(frame) => tags.push(frame.tag),
            Err(error) => break error,
        }
    };
    writer.join().unwrap();
    (notified, tags, end, blocked, reader_copy, client)
}

/// 큐가 가득 차 통지를 못 넣으면 남은 큐를 버리고 곧바로 닫는다. client는 heartbeat 기한이 아니라
/// 바로 EOF를 본다(`sockets()`의 2초 읽기 기한 안).
#[test]
fn a_force_detach_that_could_not_queue_the_notice_closes_the_socket_at_once() {
    let (notified, tags, end, blocked, _reader_copy, _client) = force_detach_over_a_socket(0, true);
    assert!(!notified);
    assert!(tags.is_empty(), "{tags:?}");
    assert_eq!(end.kind(), std::io::ErrorKind::UnexpectedEof, "{end}");
    // client를 열어 둔 채로, 이미 막혀 있던 서버 읽기도 돌아와야 읽기 루프가 끝난다(양쪽 닫기).
    blocked.expect("started").assert_woken();
}

/// 자리가 하나만 남아 Control만 들어가도 `notified: true`면 그 통지는 소켓에 쓰이고 연결은 닫힌다.
#[test]
fn a_queued_force_detach_notice_reaches_the_socket_even_after_the_sink_is_released() {
    let (notified, tags, end, _blocked, _reader_copy, _client) =
        force_detach_over_a_socket(1, false);
    assert!(notified);
    assert_eq!(tags.last(), Some(&StreamTag::Control), "{:?}", tags.len());
    assert!(tags[..tags.len() - 1].iter().all(|t| *t == StreamTag::Data));
    assert_eq!(end.kind(), std::io::ErrorKind::UnexpectedEof, "{end}");
}

/// 자리가 넉넉하면 통지와 Detach가 모두 쓰인다. 정리가 먼저 와도 Detach가 버려지지 않는다.
#[test]
fn a_force_detach_with_room_writes_the_notice_and_the_detach_before_eof() {
    let (notified, tags, end, _blocked, _reader_copy, _client) =
        force_detach_over_a_socket(8, false);
    assert!(notified);
    assert_eq!(
        tags[tags.len() - 2..],
        [StreamTag::Control, StreamTag::Detach]
    );
    assert_eq!(end.kind(), std::io::ErrorKind::UnexpectedEof, "{end}");
}

/// writer가 닫기 전에 서버 읽기 반쪽에서 이미 막혀 있는 읽기. 서버 채널의 읽기 기한은 60초라
/// 기한 만료로는 돌아오지 않는다. 읽기 직전 준비 신호를 받고 50ms를 더 둔다. 신호는 recv 진입의
/// 증거가 아니다.
struct BlockedRead {
    reader: std::thread::JoinHandle<(Duration, bool)>,
}

impl BlockedRead {
    const LIMIT: Duration = Duration::from_secs(3);
    /// 이보다 늦게 돌아온 읽기는 깨움으로 보지 않는다.
    const WOKEN_WITHIN: Duration = Duration::from_secs(2);

    fn start(mut reader: ChannelReader) -> Self {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            ready_tx.send(()).unwrap();
            let started = std::time::Instant::now();
            let failed = reader.read_frame().is_err();
            (started.elapsed(), failed)
        });
        ready_rx.recv_timeout(Self::LIMIT).expect("reader ready");
        tasty_utils::time::sleep(Duration::from_millis(50));
        Self { reader }
    }

    /// 걸어 둔 읽기가 기한보다 이르게 실패(EOF·닫힘·취소)로 돌아왔다.
    fn assert_woken(self) {
        let (took, failed) = self.reader.join().unwrap();
        assert!(
            failed && took < Self::WOKEN_WITHIN,
            "the blocked server read was not woken: failed {failed} after {took:?}"
        );
    }
}

/// 끝내는 Control의 쓰기 자체가 실패하면 통지는 쓰이지 않았으므로 쓰기 쪽만 닫지 않고 양쪽을 닫는다.
/// 쓰기 쪽을 미리 닫아 쓰기를 실패시키고, 이미 막혀 있던 서버 읽기가 돌아오는지로 양쪽 닫기를 잰다.
#[test]
fn a_failed_ending_frame_write_closes_both_sides() {
    let (_client, server_reader, mut server) = sockets();
    let blocked = BlockedRead::start(server_reader);
    server.half_close().unwrap();
    let hub = StreamHub::new();
    let rx = hub.register(5);
    assert_eq!(
        hub.push(
            5,
            StreamFrame::new(
                StreamTag::Control,
                br#"{"event":"force_detached","reason":"force_detach"}"#.to_vec(),
            )
        ),
        PushResult::Sent
    );
    let server_ending = Arc::new(AtomicBool::new(false));
    let writer = TcpIpcServer::spawn_stream_write_thread(server, rx, 1, server_ending.clone());
    writer.join().unwrap();
    assert!(
        server_ending.load(Ordering::Acquire),
        "marked before the write"
    );
    blocked.assert_woken();
}

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::time::Duration;
#[cfg(unix)]
use tasty_utils::local_path::LocalPathExt as _;

use super::*;
use crate::client_session::OutFrame;
use tasty_ipc::remote_link::{
    AcceptConfig, Accepted, AttachRequest, BulkRequest, ChannelConfig, ChannelWriter, DomainAccept,
    DomainPolicy, DomainReject, HeartbeatPolicy, Link, RawChannel,
};

/// 시험 끝이 보내는 Ping 간격. 읽기 기한의 6분의 1과 이 값 중 짧은 쪽으로 보내므로, 기한이 긴 픽스처는
/// 시험 동안 Ping 을 보내지 않는다.
const QUIET_HEARTBEAT: Duration = Duration::from_secs(600);

/// 소켓을 handshake 없이 프레임 채널로 감싼다(읽기 기한 `read_timeout`). 상대는 날 소켓으로 프레임을
/// 읽고 쓴다. 링크가 없으므로 bulk 는 열 수 없다.
pub(crate) fn framed(
    socket: TcpStream,
    read_timeout: Duration,
) -> (ChannelReader, StreamWriter, LinkHold) {
    let config = ChannelConfig {
        read_timeout,
        write_timeout: read_timeout,
        heartbeat: HeartbeatPolicy::WhenIdle,
        heartbeat_interval: QUIET_HEARTBEAT,
        drain_cap: Duration::from_secs(2),
    };
    StreamConnection::from_framed(RawChannel::from_tcp(socket).unwrap(), &config)
        .unwrap()
        .into_parts()
}

/// 이 프로세스의 기기 키. 처음 부르는 시험이 실제 데이터 루트에 키를 만들지 않도록 이 스레드의 홈을
/// 임시 폴더로 둔 채 부른다(키는 프로세스 안에서 처음 값을 그대로 쓴다).
pub(crate) fn test_device_key() -> tasty_ipc::remote_link::DeviceKey {
    let _home = tasty_test_support::IsolatedHome::new();
    tasty_ipc::remote_link::device_key().expect("device key")
}

/// 요청 채널을 거는 스레드에는 시험의 홈 지정이 없어 실제 데이터 루트가 보인다. 시험 빌드는 그곳에 키를
/// 만들지 않는다.
#[test]
fn a_request_channel_does_not_create_a_key_in_the_data_root() {
    let _home = tasty_test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("home");
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("port");
    let port = listener.local_addr().expect("address").port();
    drop(listener);
    let token = tasty_ipc::connection_record::ConnectionToken::issue().expect("token");
    let mut endpoint = AttachEndpoint::with_token(port, token);
    assert!(endpoint.request_client(Duration::from_secs(1)).is_err());
    let left: Vec<_> = std::fs::read_dir(&home)
        .expect("home")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// 받는 쪽 시험 끝이 받아들이는 attach. 연결 번호는 7이다.
struct AttachAll;

impl DomainPolicy for AttachAll {
    fn accept_attach(&self, request: &AttachRequest<'_>) -> Result<DomainAccept, DomainReject> {
        AttachTarget::parse(request.ext())?;
        Ok(DomainAccept {
            client_id: Some(7),
            ..DomainAccept::default()
        })
    }

    fn accept_bulk(&self, _request: &BulkRequest<'_>) -> Result<DomainAccept, DomainReject> {
        Err(DomainReject::new(remote_link::BULK_OUTSIDE_PARENT))
    }
}

/// handshake v2 를 받은 시험 끝. 링크를 쥐고 있어 버리면 연결이 닫힌다.
pub(crate) struct TestPeer {
    pub(crate) reader: ChannelReader,
    pub(crate) writer: ChannelWriter,
    _link: Box<Link>,
}

impl TestPeer {
    /// Control 프레임 하나를 쓴다.
    pub(crate) fn control(&self, value: &serde_json::Value) {
        self.writer
            .write_frame(StreamTag::Control, &serde_json::to_vec(value).unwrap())
            .unwrap();
    }
}

/// 연결 하나를 받아 handshake v2 를 받는 시험 끝을 띄운다. 같은 프로세스라 인스턴스 ID 를 이 프로세스와
/// 다르게 둔다(같으면 자기 자신 attach 로 거절된다). 링크의 읽기·쓰기 기한은 `read_timeout` 이다.
/// `serve` 는 받은 끝으로 할 일을 하고 그 값을 돌려준다.
pub(crate) fn serve_attach<T: Send + 'static>(
    read_timeout: Duration,
    serve: impl FnOnce(TestPeer) -> T + Send + 'static,
) -> (AttachEndpoint, std::thread::JoinHandle<T>) {
    serve_attach_as("fake-remote-tasty", read_timeout, serve)
}

/// [`serve_attach`]와 같되 시험 끝의 인스턴스 ID 가 `instance` 다.
fn serve_attach_as<T: Send + 'static>(
    instance: &str,
    read_timeout: Duration,
    serve: impl FnOnce(TestPeer) -> T + Send + 'static,
) -> (AttachEndpoint, std::thread::JoinHandle<T>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = tasty_ipc::connection_record::ConnectionToken::issue().unwrap();
    let config = AcceptConfig::new(
        test_device_key(),
        instance,
        Some(token.clone()),
        Arc::new(AttachAll),
    )
    .unwrap()
    .with_timeouts(remote_link::link_timeouts(read_timeout));
    let handle = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        let mut channel = RawChannel::from_tcp(socket).unwrap();
        let line = remote_link::read_first_line(
            &mut channel,
            remote_link::MAX_HANDSHAKE_LINE,
            std::time::Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
        let accepted = remote_link::accept_handshake(
            channel,
            &line,
            Vec::new(),
            &config,
            &remote_link::AttemptCancel::new(),
        )
        .unwrap();
        let Accepted::Link(mut link) = accepted else {
            panic!("the test peer accepts only attach links");
        };
        let (reader, writer) = link.take_ordered().unwrap();
        serve(TestPeer {
            reader,
            writer,
            _link: link,
        })
    });
    (AttachEndpoint::with_token(port, token), handle)
}

/// 인스턴스 ID 가 `instance` 인 상대에게서 번호를 받은 뒤, 닫개를 등록하기 전에 `retire` 가 시도를 취소했을 때의
/// 실패와 받은 번호.
pub(crate) fn retired_after_the_ack(
    instance: &str,
    token: &super::super::outbound::AttemptToken,
    retire: impl FnOnce(),
) -> (anyhow::Error, u32) {
    let timeout = Duration::from_secs(30);
    let (mut endpoint, peer) = serve_attach_as(instance, timeout, |peer| peer);
    let connection = endpoint.connection(token.link_cancel()).unwrap();
    let (conn, client_id) = StreamConnection::open_on(
        connection,
        &remote_link::dial_config(test_device_key(), timeout),
        AttachTarget::Workspace(3),
        &Default::default(),
        token.link_cancel(),
    )
    .unwrap();
    let peer = peer.join().unwrap();
    retire();
    assert!(!token.is_active(), "the attempt was not retired");
    let error = receive_open_link(conn, client_id, "retired after the ack test", token)
        .map(drop)
        .expect_err("the retired attempt ends before the first answer");
    drop(peer);
    (error, client_id)
}

#[test]
fn closing_a_dead_connection_lets_the_peer_see_the_end_at_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut peer, _) = listener.accept().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    // reader·writer 를 살려 두어, 반을 버려서가 아니라 닫기가 끝을 보이게 한다.
    let (_reader, _writer, control) = framed(ours, Duration::from_secs(60));
    let workers = ConnectionWorkers::new(control, Vec::new());

    workers.close_socket();
    let mut buf = [0u8; 1];
    assert_eq!(
        peer.read(&mut buf)
            .expect("the peer reads the end, not a timeout"),
        0
    );
    drop(workers);
}

#[test]
fn reader_receipt_finishes_while_delta_is_restored_ahead_of_data() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut peer, _) = listener.accept().unwrap();
    let (conn, _writer, _control) = framed(ours, Duration::from_secs(60));
    let (sender, _queue) = super::super::connection::channel();
    sender.enable_input_receipts(true);
    sender.user_input_dispatched(std::time::Instant::now());
    let output = MirrorOutbox::new(sender.epoch());
    let (wake_tx, wake_rx) = std::sync::mpsc::channel();
    let wake = Arc::new(move || {
        wake_tx.send(()).expect("test receiver remains alive");
    });
    let reader = spawn_attach_reader_thread(
        conn,
        output.clone(),
        sender.clone(),
        wake,
        |_| {
            Some(MirrorEvent::StructuralDelta {
                workspace_id: 1,
                tree: serde_json::json!({}),
                surfaces: Vec::new(),
            })
        },
        AttachReaderEnd {
            remote_workspace: 1,
            heartbeat_timeout: stream::DEFAULT_LINK_READ_TIMEOUT,
            detach_sent: Arc::new(AtomicBool::new(false)),
            transport_end: Arc::new(TransportEnd::new()),
            finished: Arc::new(AtomicBool::new(false)),
            gate: None,
            probe: None,
        },
    );
    stream::write_frame(&mut peer, StreamTag::Control, b"{}").unwrap();
    wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    // The application cannot yet reserve IDs, so its Delta remains at the front.
    output.restore_front(output.drain());
    stream::write_frame(
        &mut peer,
        StreamTag::Control,
        &serde_json::to_vec(&StreamControl::InputProcessed { sequence: 1 }).unwrap(),
    )
    .unwrap();
    wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(sender.oldest_unprocessed_input().is_none());
    stream::write_frame(&mut peer, StreamTag::Data, &stream::encode_mux(9, b"after")).unwrap();
    wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let events = output.drain();
    assert!(
        matches!(&events[..], [MirrorEvent::StructuralDelta { .. }, MirrorEvent::Data(9, data, _)] if data == b"after")
    );
    peer.shutdown(std::net::Shutdown::Both).unwrap();
    reader.join().unwrap();
}

#[test]
fn html_transport_is_declared_only_to_servers_advertising_it_and_never_as_viewer() {
    use tasty_ipc::html_transfer::{
        CAPABILITY, HtmlRequest, RESOURCE_CAPABILITY, VIEWER_CAPABILITY,
    };
    for capabilities in [
        None,
        Some(vec![CAPABILITY]),
        Some(vec![VIEWER_CAPABILITY]),
        Some(vec![CAPABILITY, VIEWER_CAPABILITY]),
        Some(vec![CAPABILITY, VIEWER_CAPABILITY, RESOURCE_CAPABILITY]),
    ] {
        let enabled = capabilities
            .as_ref()
            .is_some_and(|v| v.contains(&CAPABILITY));
        let resources = capabilities
            .as_ref()
            .is_some_and(|v| v.contains(&RESOURCE_CAPABILITY));
        let entry = capabilities
            .as_ref()
            .is_some_and(|v| v.contains(&VIEWER_CAPABILITY));
        // 선언이 없는 상대의 마지막 읽기는 이쪽이 연결을 버린 EOF 로 끝난다.
        let (mut endpoint, peer) = serve_attach(Duration::from_secs(30), move |mut peer| {
            let mut descriptor = serde_json::json!({"event":"attached_workspace","name":"remote","tree":null,"surfaces":[{"remote_id":1,"role":"placeholder","kind":"html"}]});
            if let Some(capabilities) = capabilities {
                descriptor[stream::DESCRIPTOR_CAPABILITIES] = serde_json::json!(capabilities);
            }
            peer.control(&descriptor);
            let reader = &mut peer.reader;
            let loss = reader.read_frame().unwrap();
            assert!(matches!(
                serde_json::from_slice::<StreamControl>(&loss.payload).unwrap(),
                StreamControl::ClientLossNotify {}
            ));
            let effects = reader.read_frame().unwrap();
            assert!(matches!(
                serde_json::from_slice::<StreamControl>(&effects.payload).unwrap(),
                StreamControl::ClientTerminalEffects {}
            ));
            let next = reader.read_frame();
            if enabled {
                let HtmlRequest::HtmlCapabilities { capabilities } =
                    serde_json::from_slice(&next.unwrap().payload).unwrap()
                else {
                    panic!("expected HTML transport declaration")
                };
                assert_eq!(capabilities, vec![CAPABILITY]);
                assert!(!capabilities.iter().any(|c| c == VIEWER_CAPABILITY));
            } else {
                assert!(
                    next.is_err(),
                    "no declaration to an old or viewer-only peer"
                );
            }
        });
        let mut remote = super::super::outbound::Remote::new();
        let token = remote.begin_attempt(None, None).unwrap();
        let handshake = attach_handshake(
            &mut endpoint,
            1,
            &Default::default(),
            "HTML compatibility test",
            &token,
            stream::DEFAULT_LINK_READ_TIMEOUT,
        )
        .unwrap();
        assert_eq!(handshake.html.server_transfer, enabled);
        assert_eq!(handshake.html.server_entry, entry);
        assert_eq!(handshake.html.server_resources, resources);
        drop(handshake);
        remote.cancel_attempt(&token);
        peer.join().unwrap();
    }
}

/// 설정한 무응답 제한이 handshake 뒤 attach 링크의 읽기 기한으로 걸린다.
#[test]
fn the_heartbeat_timeout_is_the_link_read_timeout_after_the_handshake() {
    let (mut endpoint, peer) = serve_attach(Duration::from_secs(30), |peer| {
        peer.control(&serde_json::json!({"event":"attached_workspace"}));
        peer
    });
    let mut remote = super::super::outbound::Remote::new();
    let token = remote.begin_attempt(None, None).unwrap();
    let configured = Duration::from_secs(17);
    let handshake = attach_handshake(
        &mut endpoint,
        1,
        &Default::default(),
        "heartbeat setting test",
        &token,
        configured,
    )
    .unwrap();
    let (reader, _writer, _control) = handshake.conn.into_parts();
    assert_eq!(reader.read_timeout(), configured);
    remote.cancel_attempt(&token);
    drop(peer.join().unwrap());
}

/// 목록 조회·생성 때 본 상대(`expecting_instance`)와 handshake 상대의 인스턴스 ID가 다르면 attach 결과를
/// 읽기 전에 `TargetChanged`로 끝내고, 같거나 대조할 값이 없으면 붙는다(시험 상대는 "fake-remote-tasty").
#[test]
fn an_attach_to_another_instance_than_the_listed_one_is_refused() {
    for (expected, attaches) in [
        (Some("another-remote-tasty"), false),
        (Some("fake-remote-tasty"), true),
        (None, true),
    ] {
        // peer 는 늘 attach 에 답한다. 확인을 건너뛴 쪽은 오지 않을 프레임을 기다리지 않고 붙어서 단언에
        // 걸린다. 거절한 쪽은 이미 링크를 놓았을 수 있어 그 쓰기 실패는 따지지 않는다.
        let (endpoint, peer) = serve_attach(Duration::from_secs(30), move |peer| {
            let answer = serde_json::to_vec(&serde_json::json!({"event":"attached_workspace"}));
            let sent = peer
                .writer
                .write_frame(StreamTag::Control, &answer.unwrap());
            if attaches {
                sent.unwrap();
            }
            peer
        });
        let mut endpoint = endpoint.expecting_instance(expected.map(str::to_owned));
        let mut remote = super::super::outbound::Remote::new();
        let token = remote.begin_attempt(None, None).unwrap();
        let result = attach_handshake(
            &mut endpoint,
            1,
            &Default::default(),
            "target change test",
            &token,
            Duration::from_secs(30),
        );
        match result {
            Ok(_) => assert!(attaches, "{expected:?}: attached to another instance"),
            Err(error) => {
                assert!(!attaches, "{expected:?}: {error:#}");
                assert!(
                    error.downcast_ref::<TargetChanged>().is_some(),
                    "{expected:?}: {error:#}"
                );
            }
        }
        remote.cancel_attempt(&token);
        drop(peer.join().unwrap());
    }
}

/// 조회 때 본 인스턴스 ID는 handshake 의 선택 항목으로 함께 가서 서버도 대조할 수 있다. 다른 항목은 그대로다.
/// ID 형식이 아니거나 없으면 싣지 않는다.
#[test]
fn the_listed_instance_travels_with_the_attach_request() {
    for (listed, sent) in [
        (Some("0000000000000000000000000000000a"), Some(0xa)),
        (Some("another-remote-tasty"), None),
        (None, None),
    ] {
        let (endpoint, peer) = serve_attach(Duration::from_secs(30), |peer| {
            remote_link::AttachOptions::read(peer._link.ext())
        });
        let mut endpoint = endpoint.expecting_instance(listed.map(str::to_owned));
        let mut remote = super::super::outbound::Remote::new();
        let token = remote.begin_attempt(None, None).unwrap();
        let options = remote_link::AttachOptions {
            yields: true,
            ..Default::default()
        };
        let result = attach_handshake(
            &mut endpoint,
            1,
            &options,
            "listed instance test",
            &token,
            Duration::from_secs(30),
        );
        assert!(result.is_err(), "the peer closes without an answer");
        assert_eq!(
            peer.join().unwrap(),
            remote_link::AttachOptions {
                expect_instance: sent,
                ..options
            },
            "{listed:?}"
        );
        remote.cancel_attempt(&token);
    }
}

/// Given 조회 때 본 인스턴스 ID를 단 저장 프로필 끝점, When 연결 worker가 프로필을 풀면, Then 푼 끝점이
/// 그 ID를 그대로 지녀 다른 인스턴스인 상대와의 attach가 `TargetChanged`로 거절된다.
#[test]
fn a_resolved_profile_keeps_the_instance_seen_when_listing() {
    let (served, peer) = serve_attach(Duration::from_secs(30), |peer| {
        let answer = serde_json::to_vec(&serde_json::json!({"event":"attached_workspace"}));
        // 거절한 쪽은 이미 링크를 놓았을 수 있다.
        let _sent = peer
            .writer
            .write_frame(StreamTag::Control, &answer.unwrap());
        peer
    });
    let mut endpoint = AttachEndpoint::profile("rv".to_owned())
        .expecting_instance(Some("another-remote-tasty".to_owned()));
    endpoint
        .resolve_profile(|profile| {
            assert_eq!(profile, "rv");
            Ok(served)
        })
        .unwrap();
    assert_eq!(endpoint.expected_instance(), Some("another-remote-tasty"));
    let mut remote = super::super::outbound::Remote::new();
    let token = remote.begin_attempt(None, None).unwrap();
    let Err(error) = attach_handshake(
        &mut endpoint,
        1,
        &Default::default(),
        "profile target change test",
        &token,
        Duration::from_secs(30),
    ) else {
        panic!("the resolved profile leads to another instance but attached");
    };
    assert!(error.downcast_ref::<TargetChanged>().is_some(), "{error:#}");
    remote.cancel_attempt(&token);
    drop(peer.join().unwrap());
}

/// 서버 역할의 loopback peer 와 프레임 채널로 감싼 이쪽 연결. 읽기 기한은 `timeout` 이다.
fn acked_stream(timeout: Duration) -> (ChannelReader, StreamWriter, LinkHold, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (peer, _) = listener.accept().unwrap();
    let (reader, writer, control) = framed(ours, timeout);
    (reader, writer, control, peer)
}

#[test]
fn a_silent_peer_past_the_read_timeout_reads_as_a_heartbeat_timeout() {
    let (mut conn, _writer, _control, _peer) = acked_stream(Duration::from_millis(200));
    let error = anyhow::Error::new(
        conn.read_frame()
            .expect_err("the silent peer trips the read timeout"),
    );
    assert_eq!(
        stream::ReadFailure::of_error(error.as_ref()),
        stream::ReadFailure::HeartbeatTimeout,
        "{error}"
    );
}

#[test]
fn a_peer_that_closes_the_socket_reads_as_a_peer_close() {
    let (mut conn, _writer, _control, peer) = acked_stream(Duration::from_secs(5));
    drop(peer);
    let error = anyhow::Error::new(
        conn.read_frame()
            .expect_err("the closed peer ends the stream"),
    );
    assert_eq!(
        stream::ReadFailure::of_error(error.as_ref()),
        stream::ReadFailure::PeerClosed,
        "{error}"
    );
}

fn reader_end() -> AttachReaderEnd {
    AttachReaderEnd {
        remote_workspace: 513,
        heartbeat_timeout: Duration::from_secs(45),
        detach_sent: Arc::new(AtomicBool::new(false)),
        transport_end: Arc::new(TransportEnd::new()),
        finished: Arc::new(AtomicBool::new(false)),
        gate: None,
        probe: None,
    }
}

/// 시험용 reader 끝 정보. `end`와 `finished`를 시험이 관찰한다.
fn reader_link(end: &Arc<TransportEnd>, finished: &Arc<AtomicBool>) -> AttachReaderEnd {
    AttachReaderEnd {
        remote_workspace: 1,
        heartbeat_timeout: stream::DEFAULT_LINK_READ_TIMEOUT,
        detach_sent: Arc::new(AtomicBool::new(false)),
        transport_end: end.clone(),
        finished: finished.clone(),
        gate: None,
        probe: None,
    }
}

/// 시험용 쓰기 스레드 끝 정보. 이음새는 비워 둔다.
fn writer_link(
    end: &Arc<TransportEnd>,
    finished: &Arc<AtomicBool>,
    cap: Duration,
) -> AttachWriterEnd {
    AttachWriterEnd {
        transport_end: end.clone(),
        detach_sent: Arc::new(AtomicBool::new(false)),
        reader_finished: finished.clone(),
        reader_wait_cap: cap,
        seams: WriterSeams::default(),
    }
}

/// 이쪽이 먼저 사유를 올린(정리·쓰기 실패) 뒤의 수신 오류는 원격 원인이 아니라 경고하지 않는다.
#[test]
fn a_read_error_after_our_own_disconnect_is_not_a_warning() {
    let end = reader_end();
    end.transport_end.raise(EndReason::Lost);
    let eof = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
    let (warn, message) = end.outcome(&eof);
    assert!(!warn, "{message}");
    assert!(message.contains("PeerClosed"), "{message}");
    assert!(end.transport_end.is_ending());
}

/// 정리 경로: 로컬 해제가 사유를 올리고 소켓을 닫은 뒤 큐에 남은 Detach 의 쓰기 실패는 예상한 실패라
/// debug 다. 사유가 없던 연결의 쓰기 실패는 실제 쓰기 장애라 경고다.
#[test]
fn a_write_failure_after_a_local_release_is_not_a_warning() {
    let broken = std::io::Error::from(std::io::ErrorKind::BrokenPipe);
    let open = TransportEnd::new();
    let (warn, message) = write_failure_notice(&open, &broken, "");
    assert!(warn, "{message}");
    let released = TransportEnd::new();
    released.raise(EndReason::Lost);
    assert!(released.settle());
    let (warn, message) = write_failure_notice(&released, &broken, "");
    assert!(!warn, "{message}");
}

/// 처음 끊김을 알리는 수신 오류는 원인과 실제로 건 timeout을 경고로 남기고 끊김을 세운다.
#[test]
fn the_first_read_error_warns_with_its_cause_and_raises_the_disconnect() {
    let end = reader_end();
    let timeout = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::WouldBlock));
    let (warn, message) = end.outcome(&timeout);
    assert!(warn, "{message}");
    for part in ["remote workspace 513", "45 s read timeout"] {
        assert!(message.contains(part), "{part} in {message}");
    }
    assert!(end.transport_end.is_ending());
    assert_eq!(end.transport_end.settled(), None, "the reader exit settles");
}

/// 재동기화는 사유를 올리지 않고 Detach 만 보낸다. 그 뒤의 EOF 는 이쪽이 끝낸 연결이라
/// 경고하지 않되, 재attach 가 이어지도록 끊김 사유는 올린다.
#[test]
fn a_read_error_after_our_own_detach_is_not_a_warning_but_still_disconnects() {
    let end = reader_end();
    end.detach_sent.store(true, Ordering::SeqCst);
    let eof = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
    let (warn, message) = end.outcome(&eof);
    assert!(!warn, "{message}");
    assert!(message.contains("Detach"), "{message}");
    assert!(end.transport_end.is_ending());
}

/// 쓰기 스레드는 Detach 를 쓰기 전에 표지를 세운다. 쓰기 쪽을 미리 닫아 쓰기가 반드시 실패하게 해
/// 쓰기 뒤에 세우는 순서를 검출한다.
#[test]
fn the_writer_marks_our_detach_before_writing_it() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (_peer, _) = listener.accept().unwrap();
    ours.shutdown(std::net::Shutdown::Write).unwrap();
    let (_reader, ours, _control) = framed(ours, Duration::from_secs(60));
    let (sender, rx) = super::super::connection::channel();
    sender
        .send(OutFrame {
            tag: StreamTag::Detach,
            payload: Vec::new(),
        })
        .unwrap();
    let mut link = writer_link(
        &Arc::new(TransportEnd::new()),
        &Arc::new(AtomicBool::new(true)),
        Duration::from_secs(60),
    );
    let detach_sent = Arc::new(AtomicBool::new(false));
    link.detach_sent = detach_sent.clone();
    let writer = spawn_attach_write_thread(ours, rx, link, Arc::new(|| {}), " detach order test");
    writer.join().unwrap();
    assert!(detach_sent.load(Ordering::SeqCst));
}

/// 거절 descriptor의 사유를 연결 오류에서 다시 읽을 수 있다. 오류 문장 뒤에 덧붙은 말은 사유가 아니다.
#[test]
fn a_rejection_reason_reads_back_from_the_connection_error() {
    let ctrl = serde_json::json!({"event": "attach_error", "reason": "mirror_workspace"});
    let error = parse_attach_descriptor(&ctrl)
        .expect_err("rejected")
        .to_string();
    assert_eq!(
        attach_rejection_reason(&error),
        Some(REJECTED_MIRROR_WORKSPACE)
    );
    assert_eq!(
        attach_rejection_reason(&format!("the mirror could not be installed: {error}")),
        Some(REJECTED_MIRROR_WORKSPACE)
    );
    assert_eq!(attach_rejection_reason("connection refused"), None);
}

/// 서버가 `force_detached`를 보내고 닫은 연결에서 이쪽 쓰기가 먼저 실패해도, 쓰기 스레드는 확정하지
/// 않고 reader를 기다린다. reader가 통지를 처리해 `Forced`로 확정하고, 확정 뒤의 깨움만 확정된
/// 사유를 본다.
///
/// 순서는 신호로 맞춘다. 너무 큰 프레임으로 송신을 실패시키고, 쓰기 스레드가 쓰기 쪽을 닫은 것(상대가
/// 보는 EOF)을 확인한 뒤에야 상대가 통지를 보내고 reader를 시작한다.
#[test]
fn a_write_failure_waits_for_the_reader_to_see_a_force_detach_notice() {
    use std::io::Read;
    let (write_half, conn, mut peer) = opened_attach_pair();
    let end = Arc::new(TransportEnd::new());
    let finished = Arc::new(AtomicBool::new(false));
    // 깨울 때마다 그 순간의 확정 사유를 기록한다. App이 깨어나 읽는 값과 같다.
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let (end, seen) = (end.clone(), seen.clone());
        Arc::new(move || seen.lock().unwrap().push(end.settled()))
    };
    let (sender, rx) = failing_send();
    let writer = spawn_attach_write_thread(
        write_half,
        rx,
        writer_link(&end, &finished, Duration::from_secs(60)),
        wake.clone(),
        " force detach race test",
    );
    peer.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut rest = Vec::new();
    peer.read_to_end(&mut rest)
        .expect("the writer must close its send side when a write fails");
    assert!(rest.is_empty(), "the oversized frame must not be written");
    assert_eq!(
        end.settled(),
        None,
        "the writer settled before the reader finished"
    );
    stream::write_frame(
        &mut peer,
        StreamTag::Control,
        br#"{"event":"force_detached","reason":"force_detach_workspace"}"#,
    )
    .unwrap();
    peer.shutdown(std::net::Shutdown::Write).unwrap();
    let reader = spawn_attach_reader_thread(
        conn,
        MirrorOutbox::new(sender.epoch()),
        sender.clone(),
        wake,
        |_| None,
        reader_link(&end, &finished),
    );
    reader.join().unwrap();
    writer.join().unwrap();
    drop(sender);
    let seen = seen.lock().unwrap();
    let terminal: Vec<_> = seen.iter().flatten().collect();
    assert_eq!(terminal, vec![&EndReason::Forced], "{seen:?}");
    assert_eq!(end.settled(), Some(EndReason::Forced));
}

/// 프레임 채널로 감싼 연결 한 쌍. 이쪽 writer, reader, 상대 소켓을 돌려준다. 링크 닫개는 writer 가 쥔다.
fn opened_attach_pair() -> (StreamWriter, ChannelReader, TcpStream) {
    let (write_half, conn, peer, _probe) = opened_attach_pair_with(Duration::from_secs(60));
    (write_half, conn, peer)
}

/// [`opened_attach_pair`]에 읽기 기한을 정하고, 이쪽 소켓의 복제(닫힘 탐침용)도 돌려준다. 복제는 같은
/// 소켓이라 양쪽 닫기를 그대로 보인다.
fn opened_attach_pair_with(
    read_timeout: Duration,
) -> (StreamWriter, ChannelReader, TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (peer, _) = listener.accept().unwrap();
    let probe = ours.try_clone().unwrap();
    let (conn, write_half, _control) = framed(ours, read_timeout);
    (write_half, conn, peer, probe)
}

/// 송신을 반드시 실패시키는 너무 큰 프레임을 넣은 송신 채널.
fn failing_send() -> (
    std::sync::Arc<super::super::connection::ConnectionSender>,
    std::sync::mpsc::Receiver<super::super::connection::QueuedFrame>,
) {
    let (sender, rx) = super::super::connection::channel();
    sender
        .send(OutFrame {
            tag: StreamTag::Control,
            payload: vec![0; stream::MAX_FRAME_LEN as usize + 1],
        })
        .unwrap();
    (sender, rx)
}

fn panicking_decode(_: &[u8]) -> Option<MirrorEvent> {
    panic!("decode panics on purpose");
}

/// reader가 panic으로 끝나도 끝 표지와 끊김 표지가 서서, 송신이 실패한 writer가 상한(60초)을 기다리지 않고
/// 끝나고 끊김이 보인다.
#[test]
fn a_panicking_reader_still_lets_a_failed_writer_report_the_disconnect() {
    let (write_half, conn, mut peer) = opened_attach_pair();
    let end = Arc::new(TransportEnd::new());
    let finished = Arc::new(AtomicBool::new(false));
    let (sender, rx) = failing_send();
    let writer = spawn_attach_write_thread(
        write_half,
        rx,
        writer_link(&end, &finished, Duration::from_secs(60)),
        Arc::new(|| {}),
        " reader panic test",
    );
    stream::write_frame(&mut peer, StreamTag::Control, b"{}").unwrap();
    let reader = spawn_attach_reader_thread(
        conn,
        MirrorOutbox::new(sender.epoch()),
        sender.clone(),
        Arc::new(|| {}),
        panicking_decode,
        reader_link(&end, &finished),
    );
    assert!(reader.join().is_err(), "the reader panicked");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    assert!(
        tasty_utils::test_wait::holds_by(deadline, || writer.is_finished()),
        "the writer kept waiting for a reader that panicked"
    );
    writer.join().unwrap();
    assert!(finished.load(Ordering::SeqCst));
    assert_eq!(end.settled(), Some(EndReason::Lost));
    drop(sender);
}

/// 깨움 콜백이 panic해 reader가 unwinding하는 중에 guard가 같은 콜백을 다시 불러도 프로세스가
/// abort하지 않고, reader는 panic으로 끝나며 끝 표지와 끊김 표지가 선다. guard가 그 panic을 잡지
/// 않으면 시험 프로세스 전체가 abort한다.
#[test]
fn a_wake_callback_that_panics_again_while_the_reader_unwinds_does_not_abort() {
    let (_write_half, conn, mut peer) = opened_attach_pair();
    let end = Arc::new(TransportEnd::new());
    let finished = Arc::new(AtomicBool::new(false));
    let (sender, _rx) = super::super::connection::channel();
    let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = wakes.clone();
    stream::write_frame(&mut peer, StreamTag::Data, b"").unwrap();
    let reader = spawn_attach_reader_thread(
        conn,
        MirrorOutbox::new(sender.epoch()),
        sender.clone(),
        Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            panic!("wake panics on purpose");
        }),
        |_| None,
        reader_link(&end, &finished),
    );
    assert!(reader.join().is_err(), "the first wake panicked");
    assert_eq!(wakes.load(Ordering::SeqCst), 2, "the guard woke again");
    assert!(finished.load(Ordering::SeqCst));
    assert_eq!(end.settled(), Some(EndReason::Lost));
}

/// 소멸자가 panic하는 payload. unwinding 중에 drop되면 프로세스가 abort한다.
struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("the payload destructor panics on purpose");
    }
}

/// unwinding 중에 다시 panic한 깨움 콜백의 payload가 소멸자에서 panic해도 reader 끝 처리가
/// 프로세스를 abort시키지 않는다. payload를 drop하면 이 시험 실행 파일 전체가 abort한다.
#[test]
fn a_wake_payload_whose_destructor_panics_does_not_abort_the_reader_exit() {
    let (_write_half, conn, mut peer) = opened_attach_pair();
    let end = Arc::new(TransportEnd::new());
    let finished = Arc::new(AtomicBool::new(false));
    let (sender, _rx) = super::super::connection::channel();
    let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = wakes.clone();
    stream::write_frame(&mut peer, StreamTag::Data, b"").unwrap();
    let reader = spawn_attach_reader_thread(
        conn,
        MirrorOutbox::new(sender.epoch()),
        sender.clone(),
        Arc::new(move || {
            if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("the first wake panics on purpose");
            }
            std::panic::panic_any(PanicsOnDrop);
        }),
        |_| None,
        reader_link(&end, &finished),
    );
    assert!(reader.join().is_err(), "the first wake panicked");
    assert_eq!(wakes.load(Ordering::SeqCst), 2, "the guard woke again");
    assert!(finished.load(Ordering::SeqCst));
    assert_eq!(end.settled(), Some(EndReason::Lost));
}

/// reader가 끝나지 않는 연결에서도 송신이 실패한 writer는 상한 뒤 `Lost`로 확정하고 깨운다.
///
/// 기다림의 시작은 상대가 쓰기 쪽 닫힘의 EOF를 본 시각이고, 끝은 깨움 콜백이 불린 시각이다
/// (확정은 그 직전에 한다). 두 시각 모두 그 일을 겪은 스레드가 바로 찍으므로 시험 스레드의
/// 관측 지연이 들어가지 않는다. 남는 것은 두 스레드가 깨어나는 지연이다. 상대 스레드가 EOF를 늦게
/// 보면 잰 값이 줄고, 기다리지 않는 writer가 표지를 세우기 전에 밀려나면 잰 값이 늘어난다. 시험 전용
/// 상한을 1초로 두고 하한을 그 절반(500ms)으로 두어, 어느 쪽이든 지연이 수백 ms를 넘어야 판정이
/// 흔들리게 한다. 상한을 쓰는 실제 값(60초)은 이 시험의 대상이 아니다.
#[test]
fn a_failed_writer_reports_the_disconnect_after_the_wait_cap() {
    use std::io::Read;
    use std::sync::Mutex;
    use std::time::Instant;
    const CAP: Duration = Duration::from_secs(1);
    let (write_half, _conn, mut peer) = opened_attach_pair();
    peer.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let eof_seen = std::thread::spawn(move || {
        let mut rest = Vec::new();
        peer.read_to_end(&mut rest).map(|_| Instant::now())
    });
    let woke_at: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let stamp = woke_at.clone();
    let end = Arc::new(TransportEnd::new());
    let (sender, rx) = failing_send();
    let writer = spawn_attach_write_thread(
        write_half,
        rx,
        writer_link(&end, &Arc::new(AtomicBool::new(false)), CAP),
        Arc::new(move || {
            stamp.lock().unwrap().get_or_insert_with(Instant::now);
        }),
        " reader wait cap test",
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    assert!(
        tasty_utils::test_wait::holds_by(deadline, || writer.is_finished()),
        "the writer must give up waiting for the reader at the cap"
    );
    writer.join().unwrap();
    let eof_at = eof_seen
        .join()
        .unwrap()
        .expect("the peer sees the half-close as EOF");
    let woke_at = woke_at.lock().unwrap().expect("the writer woke the app");
    let waited = woke_at.saturating_duration_since(eof_at);
    assert!(
        waited >= CAP / 2,
        "the disconnect came before the cap: {waited:?}"
    );
    assert_eq!(end.settled(), Some(EndReason::Lost));
    drop(sender);
}

#[path = "transport_exit_tests.rs"]
mod exits;

/// 회수 대기는 기다림을 끝낸 그 확인으로 상한 도달을 정한다. 끝낸 직후 worker가 끝나도(두 번째
/// 확인부터 참) 상한까지 기다린 사실이 남아야 한다.
#[test]
fn the_reaper_wait_keeps_the_judgement_that_ended_it() {
    let mut checks = 0;
    let waited_out = wait_for_workers(
        || {
            checks += 1;
            checks > 1
        },
        Duration::ZERO,
    );
    assert!(waited_out, "the wait ended at its bound");
    assert_eq!(checks, 1, "the judgement is not checked again");
}

#[test]
fn the_reaper_wait_ends_early_when_the_workers_are_finished() {
    assert!(!wait_for_workers(|| true, Duration::from_secs(10)));
}

/// 끝점을 감싸 그것을 놓은 스레드를 남기는 시험 끝점. 채널과 증명은 감싼 끝점의 것이다.
struct DropWatched {
    inner: tasty_ipc::remote_link::Endpoint,
    dropped_on: Arc<std::sync::OnceLock<std::thread::ThreadId>>,
}

impl tasty_ipc::remote_link::EndpointHandle for DropWatched {
    fn connect_more(
        &self,
        cancel: &tasty_ipc::remote_link::AttemptCancel,
    ) -> Result<RawChannel, tasty_ipc::remote_link::ConnectError> {
        self.inner.connect_more(cancel)
    }

    fn auth(&self) -> Option<tasty_ipc::remote_link::DialAuth> {
        self.inner.auth()
    }
}

impl Drop for DropWatched {
    fn drop(&mut self) {
        let _first = self.dropped_on.set(std::thread::current().id());
    }
}

/// 연결이 건너온 끝점(SSH 경로에서는 터널 몫)은 시도나 세션 준비가 아니라 연결이 쥔다. 연결이 사는 동안
/// 놓이지 않고, 연결을 버리면 링크를 놓은 뒤 회수 스레드에서 놓인다(버린 스레드에서 놓지 않는다).
#[test]
fn the_endpoint_lives_as_long_as_the_connection_and_is_released_off_the_caller_thread() {
    let (endpoint, peer) = serve_attach(Duration::from_secs(30), |peer| {
        peer.control(&serde_json::json!({"event": "attached_workspace", "name": "remote", "tree": null, "surfaces": []}));
        peer
    });
    let dropped_on = Arc::new(std::sync::OnceLock::new());
    let watched = tasty_ipc::remote_link::Endpoint::new(Arc::new(DropWatched {
        inner: endpoint.endpoint().expect("a known token").clone(),
        dropped_on: dropped_on.clone(),
    }));
    let port = endpoint.port();
    drop(endpoint);
    let _key = test_device_key();
    let mut remote = crate::outbound::Remote::new();
    let token = remote.begin_attempt(None, None).unwrap();
    let prepared = PreparedConnection::connect(
        token.clone(),
        AttachEndpoint::reuse(watched, port),
        3,
        &Default::default(),
        Arc::new(|| {}),
        |_| None,
        Duration::from_secs(30),
    )
    .unwrap();
    let peer = peer.join().unwrap();
    assert!(
        dropped_on.get().is_none(),
        "the connection holds its endpoint"
    );
    assert!(prepared.transport.endpoint.is_some());
    let receipt = prepared.transport.workers.receipt();
    drop(prepared);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !receipt.is_done() {
        assert!(std::time::Instant::now() < deadline, "retirement timed out");
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    let released_on = dropped_on
        .get()
        .copied()
        .expect("the endpoint was released");
    assert_ne!(
        released_on,
        std::thread::current().id(),
        "the caller thread released the endpoint"
    );
    remote.cancel_attempt(&token);
    drop(peer);
}

/// SSH 경로에서 포트 발견과 터널이 다른 대상에 닿으면(`ssh -G`가 다른 사용자를 낸다) 라이브러리가
/// 토큰을 보내기 전에 `TargetMismatch`로 끝내고, 그 실패는 다시 걸지 않는 영구 실패로 분류된다.
#[cfg(unix)]
#[test]
fn a_target_mismatch_is_a_permanent_failure() {
    let dir = std::env::temp_dir().join_local(format!(
        "tasty-remote-target-mismatch-{}",
        std::process::id()
    ));
    /// 단언이 실패하거나 panic해도 폴더를 지운다.
    struct RemoveOnDrop<'a>(&'a std::path::Path);
    impl Drop for RemoveOnDrop<'_> {
        fn drop(&mut self) {
            // 실패가 원래 시험 결과를 가리지 않게 한다.
            std::fs::remove_dir_all(self.0).ok();
        }
    }
    std::fs::create_dir_all(&dir).unwrap();
    let _remove = RemoveOnDrop(&dir);
    let record = dir.join_local("record");
    let script = dir.join_local("ssh.sh");
    let line = tasty_ipc::connection_record::ConnectionRecord {
        port: 45123,
        token: tasty_ipc::connection_record::ConnectionToken::issue().unwrap(),
        instance_id: "fake-remote-tasty".into(),
    }
    .to_line();
    // 다중 스레드 시험 프로세스에서 실행 파일의 쓰기 서술자가 열려 있지 않도록 자식 셸로 쓴다.
    let body = format!(
        "#!/bin/sh\ncase \" $* \" in *\" -G \"*)\n\
         case \" $* \" in *\" -N \"*) u=tunnel;; *) u=discovery;; esac\n\
         printf 'hostname h.example\\nport 22\\nuser %s\\n' \"$u\"; exit 0;;\n\
         esac\ncat '{}'\n",
        record.display()
    );
    for (path, text, mode) in [
        (&record, line.as_str(), "600"),
        (&script, body.as_str(), "700"),
    ] {
        let status = std::process::Command::new("sh")
            .args([
                "-c",
                "printf '%s' \"$1\" > \"$2\" && chmod \"$3\" \"$2\"",
                "sh",
            ])
            .args([text, &path.display().to_string(), mode])
            .status()
            .unwrap();
        assert!(status.success());
    }
    let route = crate::ssh::AttachRoute {
        ssh: script.clone(),
        target: crate::ssh::SshTarget::parse("fake-host"),
        remote_tasty: "tasty".into(),
        mode: crate::ssh::PortMode::FileUnix,
        verify: false,
        debug: false,
        port_file: None,
    };
    let error = crate::ssh::connect_attach(&route, &tasty_ipc::remote_link::AttemptCancel::new())
        .map(drop)
        .expect_err("the targets differ");
    assert!(
        matches!(
            error.downcast_ref::<tasty_ipc::remote_link::ConnectError>(),
            Some(tasty_ipc::remote_link::ConnectError::TargetMismatch { .. })
        ),
        "{error:#}"
    );
    assert!(tasty_ipc::remote_link::is_permanent(&error), "{error:#}");
    // 대조: 다시 걸 수 있는 연결 실패는 영구가 아니다.
    let refused = anyhow::Error::from(tasty_ipc::remote_link::ConnectError::Io(
        std::io::Error::from(std::io::ErrorKind::ConnectionRefused),
    ));
    assert!(!tasty_ipc::remote_link::is_permanent(&refused));
}

/// loopback 대상은 SSH 없이 그 포트의 직접 끝점이 되고(토큰은 연결 worker가 읽는다), 원격 호스트는
/// SSH 경로가 된다. 저장 프로필 끝점은 연결 worker가 풀 때까지 SSH 포트 자리라 자기 포트 검사에 걸리지
/// 않는다.
#[test]
fn a_loopback_target_is_a_direct_endpoint_and_a_host_is_an_ssh_route() {
    let way = AttachWay::resolve(
        crate::ssh::SshTarget::parse("127.0.0.1:45123"),
        "tasty",
        "auto",
        None,
    )
    .unwrap();
    let endpoint = way
        .open(&tasty_ipc::remote_link::AttemptCancel::new())
        .unwrap();
    assert_eq!(endpoint.port(), 45123);
    assert!(!endpoint.is_ssh());
    assert!(endpoint.endpoint().is_none(), "the token is read later");
    assert!(matches!(
        AttachWay::resolve(
            crate::ssh::SshTarget::parse("build-eu"),
            "tasty",
            "auto",
            None
        )
        .unwrap(),
        AttachWay::Ssh(_)
    ));
    let profile = AttachEndpoint::profile("build-eu".into());
    assert!(profile.is_ssh());
    assert_eq!(profile.port(), SSH_ENDPOINT_PORT);
}

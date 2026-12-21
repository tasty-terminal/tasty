use super::*;

use crate::ipc::stream;
use crate::ipc::stream::{StreamControl, StreamTag};

#[test]
fn bulk_chunk_frames_roundtrip_and_reassembly() {
    let transfer_id = 0xABCD_1234_5678_9F01u64;
    // 여러 프레임에 걸쳐 다시 조립되는지 확인할 크기다.
    let total = BULK_CHUNK_RAW_LEN * 2 + 777;
    let data: Vec<u8> = (0..total).map(|i| (i % 251) as u8).collect();

    let frames = bulk_chunk_frames(transfer_id, &data);
    assert_eq!(frames.len(), 3, "2.5 청크 = 3 파트");

    let mut reassembled = Vec::new();
    for (expected_seq, framed) in frames.iter().enumerate() {
        assert!(framed.len() <= stream::MAX_FRAME_LEN as usize);
        let (tid, seq, part) = stream::decode_bulk_chunk(framed).expect("valid bulk chunk header");
        assert_eq!(tid, transfer_id);
        assert_eq!(seq as usize, expected_seq);
        reassembled.extend_from_slice(part);
    }
    assert_eq!(reassembled, data, "재조립 바이트가 원본과 동일");
}

#[test]
fn bulk_chunk_frames_empty_is_zero_chunks() {
    assert!(bulk_chunk_frames(1, &[]).is_empty());
}

#[test]
fn bulk_chunk_frames_exact_boundary_is_single_chunk() {
    let data = vec![7u8; BULK_CHUNK_RAW_LEN];
    let frames = bulk_chunk_frames(9, &data);
    assert_eq!(frames.len(), 1);
    let (_, seq, part) = stream::decode_bulk_chunk(&frames[0]).unwrap();
    assert_eq!(seq, 0);
    assert_eq!(part.len(), BULK_CHUNK_RAW_LEN);
}

/// handshake v2 attach 링크 하나와 그 아래 bulk 채널 하나를 받는 상대. 받는 쪽은 같은 프로세스라
/// 인스턴스 ID가 같으므로 거는 쪽은 다른 인스턴스 ID로 건다.
mod peer {
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tasty_ipc::client::{BulkOpener, StreamConnection};
    use tasty_ipc::connection_record::ConnectionToken;
    use tasty_ipc::remote_link::{
        self, AcceptConfig, Accepted, AttachRequest, AttachTarget, AttemptCancel, BulkChannel,
        BulkRequest, DialConfig, DomainAccept, DomainPolicy, DomainReject, RawChannel,
    };

    const WAIT: Duration = Duration::from_secs(10);

    struct AcceptAll;

    impl DomainPolicy for AcceptAll {
        fn accept_attach(
            &self,
            _request: &AttachRequest<'_>,
        ) -> Result<DomainAccept, DomainReject> {
            Ok(DomainAccept {
                client_id: Some(5),
                ..DomainAccept::default()
            })
        }

        fn accept_bulk(&self, _request: &BulkRequest<'_>) -> Result<DomainAccept, DomainReject> {
            Ok(DomainAccept::default())
        }
    }

    fn accept(listener: &TcpListener, config: &AcceptConfig) -> Accepted {
        let (socket, _) = listener.accept().expect("accept");
        let mut channel = RawChannel::from_tcp(socket).expect("channel");
        let line = remote_link::read_first_line(
            &mut channel,
            remote_link::MAX_HANDSHAKE_LINE,
            Instant::now() + WAIT,
        )
        .expect("first line");
        remote_link::accept_handshake(channel, &line, Vec::new(), config, &AttemptCancel::new())
            .expect("handshake")
    }

    /// 거는 쪽의 attach 연결(링크를 쥔다)과 bulk 여는 손잡이, 받는 쪽 스레드. 받는 쪽은 attach 링크를
    /// 쥔 채 bulk 채널 하나를 받아 `serve`에 넘기고, 그 결과와 링크를 돌려준다.
    pub(super) struct Linked<T> {
        pub(super) conn: StreamConnection,
        pub(super) opener: BulkOpener,
        pub(super) served: std::thread::JoinHandle<(T, Box<remote_link::Link>)>,
        _keys: [tempfile::TempDir; 2],
    }

    pub(super) fn linked<T: Send + 'static>(
        serve: impl FnOnce(BulkChannel) -> T + Send + 'static,
    ) -> Linked<T> {
        linked_after(None, serve)
    }

    pub(super) fn linked_after<T: Send + 'static>(
        stall: Option<std::sync::mpsc::Sender<()>>,
        serve: impl FnOnce(BulkChannel) -> T + Send + 'static,
    ) -> Linked<T> {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let token = ConnectionToken::issue().expect("token");
        let server_dir = tempfile::tempdir().expect("key dir");
        let server_key = remote_link::device_key_in(server_dir.path()).expect("key");
        let config = remote_link::accept_config(server_key, token.clone(), Arc::new(AcceptAll));
        let served = std::thread::spawn(move || {
            let Accepted::Link(link) = accept(&listener, &config) else {
                panic!("not an attach link");
            };
            if let Some(ready) = stall {
                // Hold the first socket before the handshake reply. The next one must still succeed.
                let (mut socket, _) = listener.accept().unwrap();
                let mut line = String::new();
                use std::io::{BufRead, Read};
                socket.set_read_timeout(Some(WAIT)).unwrap();
                assert!(
                    std::io::BufReader::new(&mut socket)
                        .read_line(&mut line)
                        .unwrap()
                        > 0
                );
                ready.send(()).unwrap();
                let mut rest = Vec::new();
                let _closed = socket.read_to_end(&mut rest);
            }
            let Accepted::Bulk(bulk) = accept(&listener, &config) else {
                panic!("not a bulk channel");
            };
            (serve(bulk), link)
        });
        let client_dir = tempfile::tempdir().expect("key dir");
        let client_key = remote_link::device_key_in(client_dir.path()).expect("key");
        let dial = DialConfig::new(client_key, "another-instance")
            .expect("id")
            .with_timeouts(remote_link::link_timeouts(WAIT));
        let (conn, _client_id) = StreamConnection::open(
            &remote_link::loopback_endpoint(port, token, remote_link::LOCAL_CONNECT_TIMEOUT),
            &dial,
            AttachTarget::Workspace(3),
            &AttemptCancel::new(),
        )
        .expect("attach link");
        let opener = conn.bulk_opener();
        Linked {
            conn,
            opener,
            served,
            _keys: [server_dir, client_dir],
        }
    }
}

#[test]
fn a_bulk_transfer_declares_loss_notify_and_aborts_on_a_loss_notice() {
    let linked = peer::linked(|mut bulk| {
        let declared = bulk.reader.read_frame().expect("declaration");
        let loss = serde_json::to_vec(&StreamControl::Loss { frames: 1 }).expect("loss");
        bulk.writer
            .write_frame(StreamTag::Control, &loss)
            .expect("write loss");
        (declared, bulk)
    });

    let mut conn = open_bulk_connection(BulkEndpoint {
        opener: linked.opener.clone(),
        remote_ws: 3,
    })
    .expect("bulk connection");
    let err = await_bulk_result(
        &mut conn,
        11,
        &tasty_remote::connection::channel().0.epoch(),
    )
    .expect_err("결과를 모르면 성공이 아니다");
    let ((declared, _bulk), _link) = linked.served.join().expect("server");
    assert_eq!(declared.tag, StreamTag::Control);
    assert!(
        matches!(
            serde_json::from_slice::<StreamControl>(&declared.payload),
            Ok(StreamControl::ClientLossNotify {})
        ),
        "bulk 연결이 손실 통지를 선언해야 한다"
    );
    let msg = err.to_string();
    assert!(msg.contains("aborted"), "중단으로 보고해야 한다: {msg}");
    assert!(
        !msg.starts_with(BULK_REJECT_PREFIX),
        "원격 거부로 보이면 재시도가 막힌다: {msg}"
    );
}

/// bulk 채널은 부모 attach 링크 아래에서만 열린다. 부모를 놓은 뒤의 손잡이는 열지 않는다. 같은 손잡이가
/// 부모가 살아 있는 동안 여는 것이 양성 대조다.
#[test]
fn a_bulk_channel_does_not_open_after_its_parent_link_ended() {
    let linked = peer::linked(|mut bulk| bulk.reader.read_frame().is_ok());
    let opener = linked.opener.clone();
    let open = open_bulk_connection(BulkEndpoint {
        opener: opener.clone(),
        remote_ws: 3,
    })
    .expect("the parent is alive");
    let (declared, _link) = linked.served.join().expect("server");
    assert!(declared, "the live parent opened a bulk channel");
    drop(open);

    drop(linked.conn);
    let error = open_bulk_connection(BulkEndpoint {
        opener,
        remote_ws: 3,
    })
    .err()
    .expect("the parent has ended");
    assert!(
        error.to_string().contains("parent attach link has ended"),
        "{error}"
    );
}

/// 취소된 시도의 bulk 연결. 열기 전에 취소됐으면 열지 않고 취소 오류로 끝나며, 연 뒤에 취소되면 그 채널이
/// 닫혀 막힌 읽기가 깨어난다.
mod retired_attempt {
    use super::super::{BulkEndpoint, open_bulk_connection_bound};
    use super::peer;
    use std::time::Duration;
    use tasty_remote::outbound::{ATTEMPT_RETIRED, Remote};

    #[test]
    fn a_bulk_attempt_cancelled_before_the_open_ends_as_retired() {
        let linked = peer::linked(|bulk| bulk);
        let mut remote = Remote::new();
        let retired = remote.begin_attempt(None, None).unwrap();
        remote.cancel_attempt(&retired);
        let error = open_bulk_connection_bound(
            BulkEndpoint {
                opener: linked.opener.clone(),
                remote_ws: 3,
            },
            Some(&retired),
        )
        .err()
        .expect("the cancel ends the open");
        assert_eq!(error.to_string(), ATTEMPT_RETIRED);
        // 양성 대조: 활성 시도는 같은 손잡이로 연다.
        let active = remote.begin_attempt(None, None).unwrap();
        let _bulk = open_bulk_connection_bound(
            BulkEndpoint {
                opener: linked.opener.clone(),
                remote_ws: 3,
            },
            Some(&active),
        )
        .expect("an active attempt opens");
        drop(linked.served.join().expect("server"));
    }

    #[test]
    fn cancellation_during_bulk_handshake_keeps_the_parent_usable() {
        let (ready, reading) = std::sync::mpsc::channel();
        let linked = peer::linked_after(Some(ready), |bulk| bulk);
        let mut remote = Remote::new();
        let attempt = remote.begin_attempt(None, None).unwrap();
        let token = attempt.clone();
        let endpoint = BulkEndpoint {
            opener: linked.opener.clone(),
            remote_ws: 3,
        };
        let first = endpoint.clone();
        let (send, recv) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let error = open_bulk_connection_bound(first, Some(&token))
                .err()
                .expect("retired");
            send.send(error.to_string()).unwrap();
        });
        reading.recv_timeout(Duration::from_secs(5)).unwrap();
        remote.cancel_attempt(&attempt);
        assert_eq!(
            recv.recv_timeout(Duration::from_secs(2)).unwrap(),
            ATTEMPT_RETIRED
        );
        worker.join().unwrap();
        let active = remote.begin_attempt(None, None).unwrap();
        let _second = open_bulk_connection_bound(endpoint, Some(&active)).expect("same parent");
        drop(linked.served.join().unwrap());
    }

    #[test]
    fn cancelling_the_attempt_closes_its_open_bulk_channel() {
        let linked = peer::linked(|bulk| bulk);
        let mut remote = Remote::new();
        let attempt = remote.begin_attempt(None, None).unwrap();
        let mut bulk = open_bulk_connection_bound(
            BulkEndpoint {
                opener: linked.opener.clone(),
                remote_ws: 3,
            },
            Some(&attempt),
        )
        .expect("bulk");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ended = tx.send(bulk.recv().is_err());
        });
        // 받는 쪽은 아무것도 보내지 않는다. 취소 전에는 읽기가 끝나지 않는다.
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        remote.cancel_attempt(&attempt);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)),
            Ok(true),
            "the cancel did not close the bulk channel"
        );
        drop(linked.served.join().expect("server"));
    }
}

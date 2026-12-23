use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::client::StreamConnection;
use crate::stream::StreamTag;

const TIMEOUT: Duration = Duration::from_secs(10);

/// 대상을 그대로 받아들이고 연결 번호 7을 주는 도메인.
struct AcceptAll;

impl DomainPolicy for AcceptAll {
    fn accept_attach(&self, request: &AttachRequest<'_>) -> Result<DomainAccept, DomainReject> {
        AttachTarget::parse(request.ext())?;
        Ok(DomainAccept {
            client_id: Some(7),
            ..DomainAccept::default()
        })
    }

    fn accept_bulk(&self, _request: &BulkRequest<'_>) -> Result<DomainAccept, DomainReject> {
        Err(DomainReject::new(BULK_OUTSIDE_PARENT))
    }
}

fn key() -> (tempfile::TempDir, DeviceKey) {
    let dir = tempfile::tempdir().expect("temp dir");
    let key = device_key_in(dir.path()).expect("device key");
    (dir, key)
}

/// 루프백 수락 쪽 하나. 첫 연결 하나를 받아 handshake를 돌리고 결과를 돌려준다. 받는 쪽은 같은
/// 프로세스라 인스턴스 ID가 같으므로, 거는 쪽은 다른 인스턴스 ID로 건다.
fn serve_once(
    token: ConnectionToken,
) -> (
    u16,
    std::thread::JoinHandle<Result<Accepted, HandshakeError>>,
) {
    serve_with_proposal(token, None)
}

fn serve_with_proposal(
    token: ConnectionToken,
    approval: Option<bool>,
) -> (
    u16,
    std::thread::JoinHandle<Result<Accepted, HandshakeError>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = std::thread::spawn(move || {
        let (_dir, key) = key();
        let config = accept_config(key, token, Arc::new(AcceptAll));
        let config = match approval {
            None => config,
            Some(allow) => config.with_role_proposals(move |offer| {
                if allow {
                    offer.accept()
                } else {
                    offer.refuse()
                }
            }),
        };
        let (stream, _) = listener.accept().expect("accept");
        let mut channel = RawChannel::from_tcp(stream).expect("channel");
        let line = tasty_net_transport::read_first_line(
            &mut channel,
            tasty_net_transport::MAX_HANDSHAKE_LINE,
            Instant::now() + TIMEOUT,
        )
        .expect("first line");
        accept_handshake(channel, &line, Vec::new(), &config, &AttemptCancel::new())
    });
    (port, handle)
}

fn other_dialer() -> (tempfile::TempDir, DialConfig) {
    let (dir, key) = key();
    let config = DialConfig::new(key, "another-instance")
        .expect("id")
        .with_timeouts(link_timeouts(TIMEOUT));
    (dir, config)
}

#[test]
fn attach_targets_round_trip_through_ext() {
    for target in [
        AttachTarget::Surface(3),
        AttachTarget::Workspace(9),
        AttachTarget::None,
    ] {
        assert_eq!(AttachTarget::parse(target.ext().as_deref()), Ok(target));
    }
}

#[test]
fn two_targets_or_a_bulk_workspace_on_attach_are_refused() {
    for ext in [
        r#"{"target":1,"target_workspace":2}"#,
        r#"{"target_workspace":2,"bulk_workspace":2}"#,
        // 대상 키는 값의 타입과 상관없이 센다. 한쪽 값이 틀려도 다른 쪽 대상으로 받지 않는다.
        r#"{"target":"1","target_workspace":2}"#,
        r#"{"target":1,"target_workspace":null}"#,
        r#"{"target":-1,"target_workspace":2}"#,
        r#"{"target":1,"target_workspace":4294967296}"#,
    ] {
        assert_eq!(
            AttachTarget::parse(Some(ext)),
            Err(DomainReject::new(CONFLICTING_TARGETS)),
            "{ext}"
        );
    }
    // 양성 대조: 대상 하나는 받는다.
    assert_eq!(
        AttachTarget::parse(Some(r#"{"target_workspace":2}"#)),
        Ok(AttachTarget::Workspace(2))
    );
    assert_eq!(
        AttachTarget::parse(Some("not json")),
        Err(DomainReject::new(NO_TARGET))
    );
    // 대상 키가 하나인데 값이 u32가 아니면 대상 없는 연결로 받지 않고 거절한다.
    for ext in [
        r#"{"target":"1"}"#,
        r#"{"target_workspace":null}"#,
        r#"{"target_workspace":4294967296}"#,
    ] {
        assert_eq!(
            AttachTarget::parse(Some(ext)),
            Err(DomainReject::new(NO_TARGET)),
            "{ext}"
        );
    }
}

#[test]
fn the_bulk_ext_carries_its_workspace() {
    let target = BulkTarget {
        workspace: 12,
        parent: 7,
    };
    assert_eq!(parse_bulk_ext(Some(&bulk_ext(target))), Some(target));
    assert_eq!(parse_bulk_ext(Some(r#"{"target":12}"#)), None);
    // 부모 번호가 없는 ext는 bulk 대상이 아니다.
    assert_eq!(parse_bulk_ext(Some(r#"{"bulk_workspace":12}"#)), None);
    assert_eq!(
        parse_attach_grant(&attach_grant(AttachTarget::Workspace(12), 7)),
        Some(target)
    );
    assert_eq!(
        parse_attach_grant(&attach_grant(AttachTarget::Surface(12), 7)),
        None
    );
    assert_eq!(parse_attach_grant(&12u32.to_le_bytes()), None);
}

#[test]
fn version_refusals_are_incompatible_and_others_are_told_apart() {
    let rejected = |reason| HandshakeError::Rejected {
        reason,
        error: String::new(),
        ext: None,
    };
    let incompatible = [
        HandshakeError::PeerTooOld {
            evidence: TooOldEvidence::V1Ack,
        },
        HandshakeError::PeerTooOld {
            evidence: TooOldEvidence::PortOnlyDiscovery,
        },
        rejected(RejectReason::LegacyProtocol),
        rejected(RejectReason::UnsupportedProtocol),
    ];
    for error in &incompatible {
        assert_eq!(classify(error), FailureClass::Incompatible, "{error:?}");
    }
    for error in [
        rejected(RejectReason::TokenInvalid),
        rejected(RejectReason::TokenMissing),
        rejected(RejectReason::SelfAttach),
        rejected(RejectReason::Domain),
        HandshakeError::SelfAttach,
    ] {
        assert_eq!(classify(&error), FailureClass::Permanent, "{error:?}");
    }
    for error in [
        rejected(RejectReason::Busy),
        HandshakeError::TimedOut,
        HandshakeError::PeerClosed,
    ] {
        assert_eq!(classify(&error), FailureClass::Retryable, "{error:?}");
    }
    assert!(LinkError::port_only().is_incompatible());
}

#[test]
fn a_link_with_the_published_token_attaches_and_carries_frames() {
    let token = ConnectionToken::issue().expect("token");
    let (port, server) = serve_once(token.clone());
    let (_dir, config) = other_dialer();
    let endpoint = loopback_endpoint(port, token, LOCAL_CONNECT_TIMEOUT);
    let (mut conn, client_id) = StreamConnection::open(
        &endpoint,
        &config,
        AttachTarget::Workspace(4),
        &AttemptCancel::new(),
    )
    .expect("open");
    assert_eq!(client_id, 7);
    let Ok(Accepted::Link(mut link)) = server.join().expect("server") else {
        panic!("the server did not accept an attach link");
    };
    assert_eq!(
        AttachTarget::parse(link.ext()),
        Ok(AttachTarget::Workspace(4))
    );
    let (mut reader, writer) = link.take_ordered().expect("ordered");
    conn.send(StreamTag::Data, b"hello").expect("send");
    let frame = reader.read_frame().expect("read");
    assert_eq!(
        (frame.tag, frame.payload.as_slice()),
        (StreamTag::Data, &b"hello"[..])
    );
    writer.write_frame(StreamTag::Data, b"back").expect("write");
    let frame = conn.recv().expect("recv");
    assert_eq!(frame.payload, b"back");
}

#[test]
fn a_wrong_token_is_refused_permanently_and_the_right_one_is_not() {
    let token = ConnectionToken::issue().expect("token");
    let wrong = ConnectionToken::issue().expect("token");
    let (port, server) = serve_once(token.clone());
    let (_dir, config) = other_dialer();
    let error = dial_link(
        &loopback_endpoint(port, wrong, LOCAL_CONNECT_TIMEOUT),
        &config,
        AttachTarget::Workspace(1),
        &AttemptCancel::new(),
    )
    .expect_err("a wrong token");
    assert_eq!(error.class(), FailureClass::Permanent, "{error}");
    assert!(server.join().expect("server").is_err());
    // 양성 대조: 같은 수락 쪽 설정에 맞는 토큰은 붙는다.
    let (port, server) = serve_once(token.clone());
    dial_link(
        &loopback_endpoint(port, token, LOCAL_CONNECT_TIMEOUT),
        &config,
        AttachTarget::Workspace(1),
        &AttemptCancel::new(),
    )
    .expect("the right token");
    assert!(server.join().expect("server").is_ok());
}

#[test]
fn an_attach_to_this_instance_is_refused_without_a_link() {
    let token = ConnectionToken::issue().expect("token");
    let (port, server) = serve_once(token.clone());
    let (_dir, key) = key();
    let same = dial_config(key, TIMEOUT);
    let error = dial_link(
        &loopback_endpoint(port, token, LOCAL_CONNECT_TIMEOUT),
        &same,
        AttachTarget::Workspace(1),
        &AttemptCancel::new(),
    )
    .expect_err("self attach");
    assert_eq!(error.class(), FailureClass::Permanent, "{error}");
    let _refused = server.join().expect("server");
}

#[test]
fn a_proto_1_server_is_incompatible() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("accept");
        let mut line = String::new();
        BufReader::new(socket.try_clone().expect("clone"))
            .read_line(&mut line)
            .expect("line");
        // proto 1 서버의 거절 ACK.
        let ack = serde_json::json!({
            "ok": false,
            "proto": 1,
            "error": "unsupported stream proto 2 (server speaks 1)",
        });
        crate::stream::write_frame(
            &mut socket,
            StreamTag::Control,
            &serde_json::to_vec(&ack).expect("ack"),
        )
        .expect("write");
        socket
    });
    let (_dir, config) = other_dialer();
    let error = dial_link(
        &loopback_endpoint(
            port,
            ConnectionToken::issue().expect("token"),
            LOCAL_CONNECT_TIMEOUT,
        ),
        &config,
        AttachTarget::Workspace(1),
        &AttemptCancel::new(),
    )
    .expect_err("proto 1");
    let _socket = server.join().expect("server");
    assert!(error.is_incompatible(), "{error}");
    let wrapped = anyhow::Error::new(error).context("attach");
    assert!(is_incompatible(&wrapped));
}

/// Windows: 끝점이 여는 채널 소켓(attach·bulk 공통)은 자식 프로세스가 물려받지 않는다. 연결 직후 상속을
/// 일부러 켠 것(양성 대조)이 끄는 호출 뒤에 꺼져 있어야 한다.
#[cfg(windows)]
#[test]
fn the_endpoint_channel_socket_is_not_inheritable() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let endpoint = loopback_endpoint(
        port,
        ConnectionToken::issue().expect("token"),
        LOCAL_CONNECT_TIMEOUT,
    );
    super::inherit_probe::arm();
    let channel = endpoint
        .connect_more(&AttemptCancel::new())
        .expect("channel");
    assert_eq!(
        super::inherit_probe::take(),
        vec![true, false],
        "made inheritable before, not inheritable after the endpoint turned it off"
    );
    drop(channel);
}

/// 받는 쪽이 보내는 요청 채널 거절 코드는 다른 client가 비교하는 `tasty-attach-protocol`의 값과 같다.
#[test]
fn the_request_channel_refusal_code_is_the_published_one() {
    assert_eq!(
        REQUEST_UNSUPPORTED,
        tasty_attach_protocol::REQUEST_UNSUPPORTED
    );
}

#[test]
fn reverse_offer_requires_approval_and_uses_the_local_target_and_id() {
    for approval in [None, Some(false), Some(true)] {
        let token = ConnectionToken::issue().unwrap();
        let (port, served) = serve_with_proposal(token.clone(), approval);
        let endpoint = loopback_endpoint(port, token, TIMEOUT);
        let cancel = AttemptCancel::new();
        let channel = endpoint.connect_more(&cancel).unwrap();
        let (_dir, config) = other_dialer();
        let hub = crate::stream_hub::StreamHub::new();
        let previous = hub.alloc_id();
        let offered = ProviderLink::offer(
            Connection { channel, endpoint },
            &config,
            AttachTarget::Workspace(42),
            &cancel,
            &hub,
        );
        let accepted = served.join().unwrap();
        if approval != Some(true) {
            assert!(offered.is_err());
            assert!(accepted.is_err());
            assert_eq!(hub.alloc_id(), previous + 1);
            continue;
        }
        let Ok(Accepted::Link(mut mirror)) = accepted else {
            panic!("no mirror link")
        };
        let (mut link, target, local) = offered.unwrap().into_parts();
        assert_eq!(local, previous + 1);
        assert_ne!(local, 7);
        assert_eq!(target, AttachTarget::Workspace(42));
        assert!(!link.peer().local_holds());
        assert!(mirror.peer().local_holds());
        let (_rx, tx) = link.take_ordered().unwrap();
        let (mut rx, _tx) = mirror.take_ordered().unwrap();
        tx.write_frame(StreamTag::Control, b"provider-first")
            .unwrap();
        assert_eq!(rx.read_frame().unwrap().payload, b"provider-first");
        assert!(ProviderLink::accepted(*mirror).is_none());
    }
}

#[test]
fn the_test_key_folder_follows_the_data_home_when_one_is_given() {
    let shared = std::env::temp_dir().join_local("tasty-test-device-key");
    assert_eq!(test_key_dir(None), shared);
    assert_eq!(test_key_dir(Some("".into())), shared);
    assert_eq!(test_key_dir(Some("  ".into())), shared);
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        test_key_dir(Some(home.path().as_os_str().to_owned())),
        home.path()
    );
    // 폴더가 다르면 기기 ID가 다르다.
    let other = tempfile::tempdir().unwrap();
    assert_ne!(
        device_key_in(home.path()).unwrap().id(),
        device_key_in(other.path()).unwrap().id()
    );
}

//! 실제 SSH 포워드 뒤 격리 서버에서 연결 수명과 구판 거절을 확인한다.
mod attach_common;
mod common;

use std::io::BufRead;
use std::time::{Duration, Instant};
use tasty_ipc::{connection_record::ConnectionToken, remote_link};

#[test]
#[ignore = "requires a dedicated peer and its temporary record on stdin"]
fn authenticated_peer_round_trip() {
    let mut input = String::new();
    std::io::stdin().lock().read_line(&mut input).unwrap();
    let params: serde_json::Value = serde_json::from_str(&input).unwrap();
    let port = u16::try_from(params["port"].as_u64().unwrap()).unwrap();
    let record = match tasty_ipc::connection_record::ConnectionRecord::parse(
        params["record"].as_str().unwrap(),
    )
    .unwrap()
    {
        tasty_ipc::connection_record::ParsedRecord::Record(record) => record,
        _ => panic!("missing peer record"),
    };
    let mut endpoint =
        tasty_remote::transport::AttachEndpoint::with_token(port, record.token.clone());
    let client = endpoint.request_client(Duration::from_secs(10)).unwrap();
    let created = tasty_remote::create::create_on(&client, Some("peer-fixture"), None).unwrap();
    let id = u64::from(created.id);
    let row = || {
        tasty_remote::browse::list_on(&client)
            .unwrap()
            .into_iter()
            .find(|item| item.id == created.id)
            .unwrap()
    };
    assert!(!row().attached);
    let mut old = attach_common::raw_open_workspace_proto(port, id, 1);
    let ack = attach_common::read_refusal_line(&mut old);
    assert_eq!(ack["reason"], "legacy_protocol");
    assert_eq!(ack["error"], remote_link::LEGACY_PROTOCOL_ERROR);
    let wrong = ConnectionToken::issue().unwrap();
    let error = attach_common::try_open_workspace_attach_with_token(port, id, wrong)
        .err()
        .expect("wrong token accepted");
    assert!(matches!(
        error.handshake_error(),
        remote_link::HandshakeError::Rejected {
            reason: remote_link::RejectReason::TokenInvalid,
            ..
        }
    ));
    assert!(!row().attached);
    for _ in 0..2 {
        let link =
            attach_common::try_open_workspace_attach_with_token(port, id, record.token.clone())
                .unwrap();
        assert_eq!(row().holder, Some(link.client_id()));
        drop(link);
        let start = Instant::now();
        while row().attached {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "peer kept the workspace"
            );
            tasty_utils::time::sleep(Duration::from_millis(50));
        }
    }
}

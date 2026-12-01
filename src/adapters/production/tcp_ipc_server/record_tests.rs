//! 연결 레코드의 게시·정리 수명. 레코드는 포트 파일 경로 + `.record-v2`이며 숫자 포트 파일과
//! 함께 열리고 닫힌다.

use std::sync::Arc;

use tasty_ipc::connection_record::{self, InstanceIdentity, PublishedRecord, read_record};
use tasty_ipc::stream_hub::{StreamContext, StreamHub};
use tasty_telemetry::ConnectionStats;

use super::TcpIpcServer;

fn start(port_file: &std::path::Path) -> TcpIpcServer {
    let (inbound_tx, _inbound_rx) = std::sync::mpsc::channel();
    let ctx = StreamContext {
        hub: StreamHub::new(),
        inbound_tx,
        waker: Arc::new(|| {}),
        heartbeat_timeout: Default::default(),
    };
    TcpIpcServer::start_with_port_file(
        Some(port_file.to_string_lossy().into_owned()),
        None,
        ctx,
        Arc::new(ConnectionStats::default()),
    )
    .expect("server")
}

#[test]
fn a_started_server_publishes_both_addresses_and_retires_both_on_drop() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let dir = tempfile::tempdir().unwrap();
    let port_file = dir.path().join("tasty.port");
    let record_path = connection_record::record_path_for(&port_file);

    let mut server = start(&port_file);
    let record = read_record(&record_path).expect("record");
    assert_eq!(record.port, server.port);
    assert_eq!(
        std::fs::read_to_string(&port_file).unwrap().trim(),
        server.port.to_string(),
        "숫자 포트 파일은 그대로 숫자다"
    );

    // 포트 파일 정리는 참가자 잠금을 한 번만 잡아 본다(`PortFilePublication::cleanup_if_owned`).
    // 병렬로 도는 시험이 fork 한 자식이 exec 전까지 잠금 기술자를 물려받으면 그 한 번이 질 수 있어,
    // port_file 시험(`cleanup_after_release`)처럼 서버가 쥔 게시를 꺼내 기한 안에서 다시 정리한다.
    // 제품 Drop 은 그대로 한 번만 시도한다.
    let publication = server
        .publication
        .take()
        .expect("the server owns its port publication");
    drop(server);
    assert!(!record_path.exists(), "종료 뒤 레코드가 남았다");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    assert!(
        tasty_utils::test_wait::holds_by(deadline, || publication.cleanup_if_owned().unwrap()),
        "잠금이 풀린 뒤에도 포트 파일을 정리하지 못했다"
    );
    assert!(!port_file.exists(), "종료 뒤 포트 파일이 남았다");
}

/// 같은 경로에 새 인스턴스가 레코드를 다시 쓴 뒤 앞 서버가 끝나도 새 레코드는 남는다.
#[test]
fn a_server_ending_after_a_newer_record_keeps_that_record() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let dir = tempfile::tempdir().unwrap();
    let port_file = dir.path().join("tasty.port");
    let record_path = connection_record::record_path_for(&port_file);

    let server = start(&port_file);
    let newer = InstanceIdentity::issue().unwrap();
    let kept = PublishedRecord::publish(newer.clone(), 4343, &record_path).unwrap();
    drop(server);

    let record = read_record(&record_path).expect("newer record");
    assert_eq!(record.instance_id, newer.instance_id());
    kept.retire().unwrap();
}

/// 레코드를 쓸 수 없는 자리여도 숫자 포트로 뜬다(P1-3 정책). 레코드 자리에 폴더를 둔다.
#[test]
fn a_record_that_cannot_be_written_leaves_the_port_published() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let dir = tempfile::tempdir().unwrap();
    let port_file = dir.path().join("tasty.port");
    let record_path = connection_record::record_path_for(&port_file);
    std::fs::create_dir(&record_path).unwrap();

    let server = start(&port_file);
    assert_eq!(
        std::fs::read_to_string(&port_file).unwrap().trim(),
        server.port.to_string()
    );
    assert!(record_path.is_dir(), "레코드 자리의 폴더를 건드렸다");
    drop(server);
}

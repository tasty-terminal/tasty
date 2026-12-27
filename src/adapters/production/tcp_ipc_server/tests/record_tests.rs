//! 연결 레코드의 게시·정리 수명. 레코드는 포트 파일 경로 + `.record-v2`이며 숫자 포트 파일과
//! 함께 열리고 닫힌다.

use std::sync::Arc;
use tasty_utils::local_path::LocalPathExt as _;

use tasty_ipc::connection_record::{self, InstanceIdentity, PublishedRecord, read_record};
use tasty_ipc::stream_hub::{StreamContext, StreamHub};
use tasty_telemetry::ConnectionStats;

use super::TcpIpcServer;

fn start(port_file: &std::path::Path) -> TcpIpcServer {
    try_start(port_file).expect("server")
}

fn try_start(port_file: &std::path::Path) -> anyhow::Result<TcpIpcServer> {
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
}

/// 사용자 지정 포트 파일 폴더는 남에게 열려 있으면 레코드를 게시하지 않는다(권한을 바꾸지 않는다).
/// 임시 폴더의 기본 권한은 umask를 따르므로, 레코드 게시기까지 가게 소유자 전용 폴더를 만든다.
pub(super) fn private_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    dir
}

#[test]
fn a_started_server_publishes_both_addresses_and_retires_both_on_drop() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let dir = private_dir();
    let port_file = dir.path().join_local("tasty.port");
    let record_path = connection_record::record_path_for(&port_file);

    // 서버의 Drop은 포트 파일 정리에서 참가자 잠금을 한 번만 잡아 본다(`cleanup_if_owned`). 병렬로 도는
    // 시험이 fork 한 자식이 exec 전까지 잠금 기술자를 물려받으면 그 한 번이 질 수 있다. 그래서 기한 안에서
    // 서버를 새로 띄우고 버리는 회차를 되풀이해, 어느 한 회차의 Drop이 숫자 파일을 지운 것을 관측한다.
    // 시험은 숫자 파일을 직접 지우지 않으므로 Drop의 정리 호출이 빠지면 모든 회차가 파일을 남긴다.
    let mut rounds = 0u32;
    let mut cleaned = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let observed = tasty_utils::test_wait::holds_by_every(
        deadline,
        std::time::Duration::from_millis(20),
        |last| {
            if !last {
                rounds += 1;
                let server = start(&port_file);
                let record = read_record(&record_path).expect("record");
                assert_eq!(record.port, server.port);
                assert_eq!(
                    std::fs::read_to_string(&port_file).unwrap().trim(),
                    server.port.to_string(),
                    "숫자 포트 파일은 그대로 숫자다"
                );
                drop(server);
                assert!(!record_path.exists(), "종료 뒤 레코드가 남았다");
                cleaned = !port_file.exists();
            }
            cleaned
        },
    );
    assert!(observed, "서버 종료가 {rounds}회 모두 포트 파일을 남겼다");
}

/// 같은 경로에 새 인스턴스가 레코드를 다시 쓴 뒤 앞 서버가 끝나도 새 레코드는 남는다.
#[test]
fn a_server_ending_after_a_newer_record_keeps_that_record() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let dir = private_dir();
    let port_file = dir.path().join_local("tasty.port");
    let record_path = connection_record::record_path_for(&port_file);

    let server = start(&port_file);
    // 전제: 앞 서버가 자기 레코드를 게시했다. 그래야 그 서버의 정리가 새 레코드를 건드리는지 본다.
    assert_eq!(
        read_record(&record_path)
            .expect("the first server's record")
            .port,
        server.port
    );
    let newer = InstanceIdentity::issue().unwrap();
    let kept = PublishedRecord::publish(newer.clone(), 4343, &record_path).unwrap();
    drop(server);

    let record = read_record(&record_path).expect("newer record");
    assert_eq!(record.instance_id, newer.instance_id());
    kept.retire().unwrap();
}

/// 레코드를 쓸 수 없으면 숫자 포트도 게시하지 않는다. 레코드 자리에 폴더를 둔다.
#[test]
fn a_record_that_cannot_be_written_prevents_publication() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let dir = private_dir();
    let port_file = dir.path().join_local("tasty.port");
    let record_path = connection_record::record_path_for(&port_file);
    std::fs::create_dir(&record_path).unwrap();
    // 전제: 폴더 판정은 게시를 막지 않는다. 레코드 자리를 거절하는 것은 레코드 게시기다.
    assert_eq!(
        super::custom_parent_verdict(&record_path),
        super::CustomParent::Stays
    );

    assert!(try_start(&port_file).is_err());
    assert!(!port_file.exists());
    assert!(record_path.is_dir(), "레코드 자리의 폴더를 건드렸다");
}

/// Given 소유자 전용 폴더의 포트 파일이 쓸 수 없는 폴더의 파일을 가리키는 링크이고 이전 레코드가 있을 때,
/// When 호스트가 레코드를 게시한 뒤 숫자를 쓰지 못하면, Then 새 레코드를 지우고 이전 레코드를 되돌리는
/// 일이 숫자 게시 잠금을 쥔 채 일어나며(그 시점에 같은 잠금을 다른 게시자가 잡지 못한다), 이전 레코드는
/// 그대로 돌아오고 시작은 실패한다.
#[cfg(unix)]
#[test]
fn a_failed_host_start_undoes_its_record_under_the_port_publication_lock() {
    use std::os::unix::fs::PermissionsExt;
    let _home = crate::test_support::IsolatedHome::new();
    let dir = private_dir();
    let readonly = dir.path().join_local("readonly");
    std::fs::create_dir(&readonly).unwrap();
    let real = readonly.join_local("real.port");
    std::fs::write(&real, b"4241").unwrap();
    // 숫자 게시 잠금 파일은 링크를 따른 대상 옆에 있다. 폴더를 막기 전에 만들어 두어 잠금은 열리고
    // 숫자의 임시 파일만 만들 수 없게 한다.
    let mut lock = tasty_utils::path_resolve::canonical_native(&readonly)
        .unwrap()
        .join_local("real.port")
        .into_os_string();
    lock.push(".lock");
    std::fs::write(&lock, b"").unwrap();
    let path = dir.path().join_local("tasty.port");
    std::os::unix::fs::symlink(&real, &path).unwrap();
    let record = connection_record::record_path_for(&path);
    let previous = PublishedRecord::publish(InstanceIdentity::issue().unwrap(), 4241, &record)
        .expect("previous record");
    let previous_bytes = std::fs::read(&record).unwrap();
    let _restore = tasty_test_support::DirModeRestore::of([&readonly]);
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o500)).unwrap();

    let held = std::rc::Rc::new(std::cell::Cell::new(None));
    let seen = held.clone();
    let probe_path = path.clone();
    super::undo_probe::set(move || {
        let other = tasty_utils::file_replace::try_lock(&probe_path).expect("lock file");
        seen.set(Some(other.is_none()));
    });
    let started = TcpIpcServer::clear_notify_then_publish_port(
        None,
        4242,
        Some(&path),
        InstanceIdentity::issue().ok(),
    );
    super::undo_probe::clear();
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(started.is_err(), "the numeric write could not fail");
    assert_eq!(
        held.get(),
        Some(true),
        "the record step was undone without the port publication lock"
    );
    assert_eq!(std::fs::read(&record).unwrap(), previous_bytes);
    assert_eq!(std::fs::read(&real).unwrap(), b"4241");
    previous.retire().unwrap();
}

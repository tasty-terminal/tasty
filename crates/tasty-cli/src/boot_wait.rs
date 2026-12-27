//! 부팅 중인 Tasty가 IPC 서버를 열 때까지 기다린다. GUI는 복원 셸을 서버보다 먼저 만들므로, 그 셸의 첫
//! 명령이 읽는 포트 파일은 없거나 앞 프로세스가 남긴 것일 수 있다.
//!
//! 포트 파일 옆 인스턴스 파일이 "살아 있는 프로세스, 포트 없음"일 때만 기다린다. 상한은 그 기록을 쓴
//! 시각부터 센다. 호출 시각부터 세면 서버를 끝내 열지 못한 인스턴스가 떠 있는 동안 모든 호출이 매번
//! 상한만큼 막힌다. 반환값은 없다. 그 뒤의 판정과 오류는 포트 파일을 읽고 연결하는 쪽이 그대로 맡는다.

use std::path::Path;
use std::time::Duration;

use tasty_ipc::{instance_file, port_file};
use tasty_utils::time;

/// 부팅 기록을 쓴 때부터 IPC 서버가 열리기를 기다리는 상한.
const BOOT_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);

/// 포트 파일 옆 인스턴스가 부팅 중이면 서버가 열리거나 상한이 지날 때까지 기다린다.
pub(crate) fn wait_while_booting(port_file: Option<&str>) {
    let Ok(path) = port_file::resolve_port_file_path(port_file) else {
        return;
    };
    if let Some(dir) = path.parent() {
        wait_in(dir, BOOT_WAIT, &mut time::sleep);
    }
}

fn wait_in(dir: &Path, limit: Duration, sleep: &mut dyn FnMut(Duration)) {
    let started = time::monotonic_now();
    while let Some(since) = instance_file::booting_since(dir) {
        // 기록 시각이 미래면 경과를 잴 수 없으므로 기다리지 않는다.
        let fresh = time::elapsed(since).is_ok_and(|age| age < limit);
        if !fresh || started.elapsed() >= limit {
            return;
        }
        sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use tasty_ipc::instance_file::InstanceRecord;
    use tasty_utils::local_path::LocalPathExt as _;

    /// 앞 프로세스가 남긴 포트 파일과 이 프로세스의 부팅 기록이 있는 홈.
    struct Home {
        dir: tempfile::TempDir,
        old_port: u16,
        record: InstanceRecord,
    }

    impl Home {
        fn booting() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let old_port = TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let pid = std::process::id();
            let record = InstanceRecord {
                pid,
                start_time: instance_file::process_start_time(pid).expect("own start time"),
                port: None,
            };
            let home = Self {
                dir,
                old_port,
                record,
            };
            std::fs::write(home.port_file(), old_port.to_string()).unwrap();
            instance_file::write(home.dir.path(), &record).unwrap();
            home
        }

        fn port_file(&self) -> PathBuf {
            self.dir.path().join_local("tasty.port")
        }

        fn port_arg(&self) -> String {
            self.port_file().to_string_lossy().into_owned()
        }

        fn sleeps(&self, limit: Duration) -> usize {
            let mut count = 0;
            wait_in(self.dir.path(), limit, &mut |d| {
                count += 1;
                time::sleep(d);
            });
            count
        }
    }

    /// Given 앞 프로세스의 포트 파일이 남은 채 부팅 중일 때, When 서버가 뜨기 전에 포트를 읽으면,
    /// Then 서버가 뜬 뒤 그 포트를 돌려주고 연결된다.
    #[test]
    fn a_read_before_the_server_opens_returns_the_new_port() {
        let home = Home::booting();
        let (dir, port_file, record) = (home.dir.path().to_owned(), home.port_file(), home.record);
        let server = std::thread::spawn(move || {
            time::sleep(Duration::from_millis(200));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::fs::write(port_file, port.to_string()).unwrap();
            let opened = InstanceRecord {
                port: Some(port),
                ..record
            };
            instance_file::write(&dir, &opened).unwrap();
            (listener, port)
        });

        let read = crate::port_file::read_port(Some(&home.port_arg())).unwrap();

        let (_listener, port) = server.join().unwrap();
        assert_eq!(read, port);
        TcpStream::connect(("127.0.0.1", read)).unwrap();
    }

    /// Given 서버가 끝내 뜨지 않을 때, When 상한까지 기다리면, Then 기다리지 않던 때와 같은 오류로 끝난다.
    #[test]
    fn the_wait_ends_at_the_limit_with_the_usual_errors() {
        tasty_i18n::init("en");
        let limit = Duration::from_millis(300);
        let started = time::monotonic_now();
        let home = Home::booting();
        assert!(home.sleeps(limit) > 0);
        let waited = started.elapsed();
        // 파일 시각은 시계보다 조금 이를 수 있다.
        assert!(waited >= limit - Duration::from_millis(50), "{waited:?}");
        assert!(waited < Duration::from_secs(5), "{waited:?}");

        let port_arg = home.port_arg();
        let port = crate::port_file::read_port_now(Some(&port_arg)).unwrap();
        let source = TcpStream::connect(("127.0.0.1", port)).unwrap_err();
        let failure = crate::run::connect_ipc_from(port, Some(&port_arg))
            .expect_err("the old port is closed");
        assert_eq!(
            failure.localized(),
            tasty_i18n::t_fmt2(
                "cli.request.connect_failed",
                &port.to_string(),
                &source.to_string()
            )
        );

        std::fs::remove_file(home.port_file()).unwrap();
        let error = crate::port_file::read_port_now(Some(&port_arg)).unwrap_err();
        assert_eq!(
            error.to_string(),
            tasty_i18n::t_fmt("cli.port_file.no_instance", &port_arg)
        );
    }

    #[test]
    fn without_a_booting_instance_nothing_waits() {
        let home = Home::booting();
        let stale = InstanceRecord {
            start_time: home.record.start_time.wrapping_add(1),
            ..home.record
        };
        instance_file::write(home.dir.path(), &stale).unwrap();
        assert_eq!(home.sleeps(BOOT_WAIT), 0);
        std::fs::remove_file(instance_file::path(home.dir.path())).unwrap();
        assert_eq!(home.sleeps(BOOT_WAIT), 0);
    }

    /// 서버를 열지 못한 채 떠 있는 인스턴스는 상한이 지나면 호출을 막지 않는다.
    #[test]
    fn an_old_booting_record_is_not_waited_for() {
        let home = Home::booting();
        std::fs::OpenOptions::new()
            .write(true)
            .open(instance_file::path(home.dir.path()))
            .unwrap()
            .set_modified(time::now_system() - BOOT_WAIT * 2)
            .unwrap();
        assert_eq!(home.sleeps(BOOT_WAIT), 0);
    }

    /// `tasty port`가 쓰는 읽기는 부팅 중에도 기다리지 않는다.
    #[test]
    fn the_port_command_read_does_not_wait() {
        let home = Home::booting();
        let started = time::monotonic_now();
        let port = crate::port_file::read_port_now(Some(&home.port_arg())).unwrap();
        assert_eq!(port, home.old_port);
        assert!(started.elapsed() < BOOT_WAIT / 2);
    }
}

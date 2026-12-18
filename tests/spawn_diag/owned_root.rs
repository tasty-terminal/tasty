//! 하네스가 띄우는 인스턴스의 임시 루트. 루트는 경로를 정한 즉시 시험이 소유하고, 정적 공유 인스턴스처럼
//! drop되지 않는 경로는 자식 회수를 확인한 뒤에만 지운다.

use std::path::{Path, PathBuf};
use std::time::Duration;
use tasty_utils::local_path::LocalPathExt as _;

/// `prefix`로 시작하는 소유자 전용 임시 루트를 만든다. 반환값이 drop될 때(panic 되감기 포함) 지워진다.
pub fn owned_root(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .unwrap_or_else(|e| panic!("시험 임시 루트({prefix}*)를 만들지 못했다: {e}"))
}

/// 인스턴스가 포트 파일 옆에 연결 레코드·잠금 파일을 만들므로, 포트 파일을 둘 전용 하위 폴더를 `root` 아래에
/// 만든다. 데이터 루트(`TASTY_HOME`)와 다른 폴더여야 서버가 그 루트의 `notify/`를 지우지 않는다.
///
/// 서버는 포트 파일의 직계 부모가 소유자 전용(0700)일 때만 연결 레코드를 게시한다. 하네스가 예전처럼
/// 임시 폴더 바로 아래(`legacy_port_file`)에 포트 파일을 두었다면 게시했을지를 같은 판정으로 보고, 게시했으면
/// 0700, 아니면(판정 오류 포함) 0711로 만들어 게시 여부를 예전과 같게 둔다. 남의 접근은 0700 루트가 막는다.
/// Windows 게시는 폴더 권한을 보지 않아 `legacy_port_file`을 쓰지 않는다.
pub fn private_port_dir(
    root: &Path,
    #[cfg_attr(not(unix), allow(unused_variables))] legacy_port_file: &Path,
) -> PathBuf {
    let dir = root.join_local("port");
    std::fs::create_dir(&dir).expect("포트 파일 폴더를 만들지 못했다");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let record = tasty_ipc::connection_record::record_path_for(legacy_port_file);
        let published =
            tasty_ipc::connection_record::publish_keeps_parent_mode(&record).unwrap_or(false);
        let mode = if published { 0o700 } else { 0o711 };
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode))
            .expect("포트 파일 폴더 권한을 정하지 못했다");
    }
    dir
}

/// 강제 종료 신호 뒤 회수를 기다리는 상한.
const KILL_REAP_LIMIT: Duration = Duration::from_secs(2);

/// `Child`를 쓸 수 없는 atexit 경로에서 기록한 자식 `pid`를 회수한다. `grace` 동안 스스로 끝나기를 기다리고,
/// 끝나지 않으면 SIGKILL을 보낸 뒤 다시 상한까지 기다린다. 회수를 확인했으면 true다. 두 상한을 모두 넘기면
/// false이며, 호출자는 살아 있는 자식이 쓰는 루트를 지우지 않는다.
#[cfg(unix)]
pub fn reap_or_kill(pid: u32, grace: Duration) -> bool {
    if reaped_within(pid, grace) {
        return true;
    }
    // SAFETY: 이 프로세스가 띄운 자식 PID에 SIGKILL을 보낸다. 실패는 errno로만 보고된다.
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
    reaped_within(pid, KILL_REAP_LIMIT)
}

/// `waitpid(WNOHANG)`을 `limit`까지 되풀이한다. pid를 돌려주거나 ECHILD(이미 회수됨)면 회수로 본다.
/// 0은 아직 살아 있는 것이다.
#[cfg(unix)]
fn reaped_within(pid: u32, limit: Duration) -> bool {
    let deadline = std::time::Instant::now() + limit;
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
        let mut status = 0;
        // SAFETY: 이 프로세스가 띄운 자식을 막지 않고 회수한다. status는 이 호출 동안 살아 있는 지역 변수다.
        let rc = unsafe { libc::waitpid(pid as i32, &mut status, libc::WNOHANG) };
        rc == pid as i32
            || (rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD))
    })
}

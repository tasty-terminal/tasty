//! 보조 채널의 Unix 소켓 파일 수명. bind한 소켓 파일은 [`BoundSocket`]이 소유해 초기화 실패 반환에서도
//! 지우고, 주인 pid가 보이지 않고 듣는 쪽도 없는 소켓 파일은 [`spawn_orphan_reclaim_once`]가 별도 스레드에서
//! 지운다.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

/// 보조 채널 소켓 파일 이름의 앞뒤. 이름은 `tasty-handle-<pid>-<nanos 16진>-<seq>.sock`이다.
pub(super) const SOCKET_PREFIX: &str = "tasty-handle-";
pub(super) const SOCKET_SUFFIX: &str = ".sock";

/// bind한 소켓 파일. drop될 때 지운다. bind 직후 만들어 수락 스레드 시작 같은 뒤 단계가 실패해도 남지 않게 한다.
pub(super) struct BoundSocket {
    path: PathBuf,
}

impl BoundSocket {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for BoundSocket {
    fn drop(&mut self) {
        // listener thread는 process exit과 함께 사라진다.
        // NotFound는 race(테스트가 직접 정리한 경우 등)에서 정상.
        if let Err(e) = std::fs::remove_file(&self.path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::trace!(
                "handle socket {} drop unlink failed: {e}",
                self.path.display()
            );
        }
    }
}

/// 소켓 파일 이름에 든 pid를 이 프로세스에서 조회한 결과. 다른 PID 네임스페이스에서 만든 소켓이면 주인이 살아
/// 있어도 `Exited`가 나오므로, `Exited`만으로는 지우지 않고 [`Probe`]를 함께 본다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Liveness {
    Alive,
    /// 그 pid가 여기서 보이지 않는다.
    Exited,
    /// 판정할 수 없다. 지우지 않는다.
    Unknown,
}

/// 소켓 파일에 건 탐침 연결의 결과. `Refused`만 지운다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Probe {
    /// 듣는 쪽이 없다.
    Refused,
    /// 듣는 쪽이 있다. 연결됐거나 백로그가 가득 찼다.
    Listening,
    /// 그 사이 파일이 없어졌다.
    Gone,
    /// 판정할 수 없다. 지우지 않는다.
    Unknown,
}

/// 고아 회수 한 번의 결과.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReclaimReport {
    pub(super) removed: usize,
    pub(super) kept_alive: usize,
    pub(super) kept_unknown: usize,
    pub(super) failed: usize,
}

/// 프로세스마다 한 번, 임시 폴더의 고아 소켓 파일 회수를 별도 스레드에서 시작한다. 큰 임시 폴더가 bind를
/// 늦추지 않게 기다리지 않는다.
pub(super) fn spawn_orphan_reclaim_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("plugin-handle-reclaim".into())
            .spawn(|| {
                // 이유: 다른 프로세스와 공유하는 임시 폴더다. 주인 pid가 보이지 않고 듣는 쪽도 없는 이름만 지운다.
                let dir = std::env::temp_dir();
                let report = reclaim_in(&dir, process_liveness, probe_listener);
                if report != ReclaimReport::default() {
                    tracing::info!(?report, "plugin handle socket orphan reclaim");
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("plugin handle socket orphan reclaim not started: {e}");
        }
    });
}

/// `dir`의 보조 채널 소켓 파일 가운데 소켓 형식이고 이 사용자 소유이며, 주인 pid가 보이지 않고(`liveness`)
/// 듣는 쪽도 없는(`probe`) 것만 지운다. 이 프로세스의 것은 살아 있는 것으로 본다. `probe`는 `liveness`가
/// `Exited`인 소켓에만 부른다. 이미 listen 중인 소켓은 남지만, bind와 listen 사이에 있는 다른 PID
/// 네임스페이스의 소켓은 가려내지 못한다.
pub(super) fn reclaim_in(
    dir: &Path,
    liveness: impl Fn(u32) -> Liveness,
    probe: impl Fn(&Path) -> Probe,
) -> ReclaimReport {
    let mut report = ReclaimReport::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::debug!(
                "plugin handle socket reclaim: cannot list {}: {e}",
                dir.display()
            );
            return report;
        }
    };
    let own = std::process::id();
    // SAFETY: geteuid는 실패하지 않고 상태를 바꾸지 않는다.
    let uid = unsafe { libc::geteuid() };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(owner_pid) else {
            continue;
        };
        // 같은 이름의 일반 파일·링크·폴더는 보조 채널 소켓이 아니다. 남의 소켓도 건드리지 않는다.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.file_type().is_socket() || meta.uid() != uid {
            continue;
        }
        let state = if pid == own {
            Liveness::Alive
        } else {
            liveness(pid)
        };
        match state {
            Liveness::Alive => report.kept_alive += 1,
            Liveness::Unknown => report.kept_unknown += 1,
            Liveness::Exited => reclaim_unowned(&entry.path(), &probe, &mut report),
        }
    }
    report
}

/// 주인 pid가 보이지 않는 소켓 파일 하나를 탐침 결과에 따라 지우거나 남긴다.
fn reclaim_unowned(path: &Path, probe: impl Fn(&Path) -> Probe, report: &mut ReclaimReport) {
    match probe(path) {
        Probe::Listening => report.kept_alive += 1,
        Probe::Unknown => report.kept_unknown += 1,
        Probe::Gone => {}
        Probe::Refused => match std::fs::remove_file(path) {
            Ok(()) => report.removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                report.failed += 1;
                tracing::warn!(
                    "plugin handle socket reclaim: cannot remove {}: {e}",
                    path.display()
                );
            }
        },
    }
}

/// `tasty-handle-<pid>-<16진>-<seq>.sock`의 pid. 다른 이름은 None이다.
pub(super) fn owner_pid(name: &str) -> Option<u32> {
    let fields = name
        .strip_prefix(SOCKET_PREFIX)?
        .strip_suffix(SOCKET_SUFFIX)?;
    let mut parts = fields.split('-');
    let pid = parts.next()?;
    let nanos = parts.next()?;
    let seq = parts.next()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let hex = !nanos.is_empty() && nanos.bytes().all(|b| b.is_ascii_hexdigit());
    if parts.next().is_some() || !digits(pid) || !hex || !digits(seq) {
        return None;
    }
    pid.parse().ok()
}

/// `kill(pid, 0)`: 성공이나 EPERM은 살아 있음, ESRCH만 `Exited`, 그 밖은 판정 불명이다. ESRCH는 이 프로세스의
/// PID 네임스페이스에 그 번호가 없다는 뜻이다.
pub(super) fn process_liveness(pid: u32) -> Liveness {
    let Ok(raw) = libc::pid_t::try_from(pid) else {
        return Liveness::Unknown;
    };
    if raw <= 0 {
        return Liveness::Unknown;
    }
    // SAFETY: 신호 0은 존재와 권한만 확인하고 아무것도 보내지 않는다.
    if unsafe { libc::kill(raw, 0) } == 0 {
        return Liveness::Alive;
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => Liveness::Exited,
        Some(libc::EPERM) => Liveness::Alive,
        _ => Liveness::Unknown,
    }
}

/// 소켓 파일에 논블로킹으로 연결해 듣는 쪽이 있는지 본다. 연결되면 아무것도 쓰지 않고 바로 닫는다. 상대
/// 수락 스레드는 인증 줄을 기다리므로 연결을 쥐고 있으면 그동안 진짜 플러그인의 인증이 밀린다.
pub(super) fn probe_listener(path: &Path) -> Probe {
    let Some((addr, len)) = socket_address(path) else {
        return Probe::Unknown;
    };
    let Some(fd) = probe_socket() else {
        return Probe::Unknown;
    };
    let addr_ptr = (&raw const addr).cast::<libc::sockaddr>();
    // SAFETY: fd는 열린 소켓이고 addr_ptr은 이 호출 동안 살아 있는 sockaddr_un을, len은 그 안의 길이를 가리킨다.
    if unsafe { libc::connect(fd.as_raw_fd(), addr_ptr, len) } == 0 {
        return Probe::Listening;
    }
    classify_connect_error(std::io::Error::last_os_error().raw_os_error())
}

/// 실패한 탐침 `connect`의 errno를 판정으로 옮긴다. 듣는 쪽이 없다고 보는 것은 ECONNREFUSED 하나다.
fn classify_connect_error(errno: Option<i32>) -> Probe {
    match errno {
        Some(libc::ECONNREFUSED) => Probe::Refused,
        // 논블로킹 연결에서 백로그가 가득 찬 리스너다. EWOULDBLOCK은 EAGAIN과 같은 값일 수 있어 가드로 쓴다.
        Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => Probe::Listening,
        Some(libc::ENOENT) => Probe::Gone,
        _ => Probe::Unknown,
    }
}

/// 소켓을 만들 때 함께 걸 수 있는 플래그. 없는 OS는 [`probe_socket`]의 `fcntl`이 대신한다.
#[cfg(any(target_os = "linux", target_os = "android"))]
const PROBE_SOCKET_FLAGS: libc::c_int = libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const PROBE_SOCKET_FLAGS: libc::c_int = 0;

/// 탐침용 소켓. 논블로킹이고 close-on-exec다. 어느 하나라도 걸지 못하면 None이고 그때는 연결하지 않는다.
/// 논블로킹이 아니면 백로그가 가득 찬 리스너에서 회수 스레드가 멎고, close-on-exec가 아니면 그사이 띄운 플러그인
/// 프로세스가 fd를 물려받아 이쪽이 닫아도 상대에게는 연결이 끝나지 않는다.
fn probe_socket() -> Option<OwnedFd> {
    // SAFETY: socket은 새 fd를 만들 뿐 다른 상태를 건드리지 않는다.
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | PROBE_SOCKET_FLAGS, 0) };
    if raw < 0 {
        return None;
    }
    // SAFETY: raw는 방금 만든 열린 fd이고 다른 소유자가 없다.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    // 생성 플래그가 있는 OS에서도 같은 값을 다시 건다. 플래그가 없는 OS와 같은 경로를 쓰기 위해서다.
    let ready = add_fd_flag(&fd, libc::F_GETFD, libc::F_SETFD, libc::FD_CLOEXEC)
        && add_fd_flag(&fd, libc::F_GETFL, libc::F_SETFL, libc::O_NONBLOCK);
    ready.then_some(fd)
}

/// `fcntl`의 `get`으로 읽은 값에 `flag`를 더해 `set`으로 쓴다. 둘 중 하나라도 실패하면 false다.
fn add_fd_flag(fd: &OwnedFd, get: libc::c_int, set: libc::c_int, flag: libc::c_int) -> bool {
    // SAFETY: fd는 열려 있고 get 명령은 플래그를 읽기만 한다.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), get) };
    if flags < 0 {
        return false;
    }
    // SAFETY: fd는 열려 있고 set 명령은 정수 인자 하나를 받는다.
    unsafe { libc::fcntl(fd.as_raw_fd(), set, flags | flag) >= 0 }
}

/// `path`를 담은 `sockaddr_un`과 `connect`에 줄 길이. 경로가 비었거나 NUL을 품었거나 끝 NUL까지 `sun_path`에
/// 들어가지 않으면 None이다. BSD 계열의 `sun_len`은 0으로 두고 길이는 `connect`의 인자로 넘긴다.
fn socket_address(path: &Path) -> Option<(libc::sockaddr_un, libc::socklen_t)> {
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: sockaddr_un은 정수와 바이트 배열뿐이라 0으로 채운 값이 유효하다.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.contains(&0) || bytes.len() >= addr.sun_path.len() {
        return None;
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (dst, src) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = libc::c_char::from_ne_bytes([*src]);
    }
    let len = std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1;
    Some((addr, libc::socklen_t::try_from(len).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::os::unix::net::UnixListener;
    use tasty_utils::local_path::LocalPathExt as _;

    const DEAD: u32 = 4_000_001;
    const UNKNOWN: u32 = 4_000_002;

    fn name(pid: u32) -> String {
        format!("{SOCKET_PREFIX}{pid}-1a2b-0{SOCKET_SUFFIX}")
    }

    fn fake_liveness(pid: u32) -> Liveness {
        match pid {
            DEAD => Liveness::Exited,
            UNKNOWN => Liveness::Unknown,
            _ => Liveness::Alive,
        }
    }

    /// 죽은 프로세스가 남긴 소켓 파일을 만든다. bind만 하고 닫는다. listen까지 한 리스너를 닫아 만들면, 소켓을
    /// 만들 때 close-on-exec를 함께 걸 수 없는 OS에서 그 틈에 다른 시험이 띄운 자식 프로세스가 fd를 물려받아
    /// 그 자식이 끝날 때까지 연결이 받아들여진다. listen하지 않은 소켓은 물려받아도 연결을 거절한다.
    fn leave_socket_file(path: &Path) {
        let (addr, len) = socket_address(path).unwrap();
        let fd = probe_socket().unwrap();
        let addr_ptr = (&raw const addr).cast::<libc::sockaddr>();
        // SAFETY: fd는 열린 소켓이고 addr_ptr은 이 호출 동안 살아 있는 sockaddr_un을, len은 그 안의 길이를 가리킨다.
        let bound = unsafe { libc::bind(fd.as_raw_fd(), addr_ptr, len) };
        assert_eq!(bound, 0, "{}", std::io::Error::last_os_error());
    }

    /// 실패 메시지에 넣는 폴더 상태: 파일마다 블로킹 연결의 결과. 연결을 하나 더 만들므로 실패했을 때만 부른다.
    fn socket_states(dir: &Path) -> String {
        let mut states: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|entry| {
                let state = match std::os::unix::net::UnixStream::connect(entry.path()) {
                    Ok(_) => "연결됨".to_owned(),
                    Err(e) => format!("{e}"),
                };
                format!("{}: {state}", entry.file_name().to_string_lossy())
            })
            .collect();
        states.sort();
        states.join(", ")
    }

    #[test]
    fn only_sockets_of_exited_owners_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let bind = |file: &str| UnixListener::bind(dir.path().join_local(file)).unwrap();
        leave_socket_file(&dir.path().join_local(name(DEAD)));
        let _unknown = bind(&name(UNKNOWN));
        let _own = bind(&name(std::process::id()));
        let _other_prefix = bind(&format!("other-{DEAD}-1a2b-0{SOCKET_SUFFIX}"));
        // 이름은 같지만 소켓이 아닌 파일은 두어야 한다.
        let plain = format!("{SOCKET_PREFIX}{DEAD}-1a2b-1{SOCKET_SUFFIX}");
        std::fs::write(dir.path().join_local(&plain), "x").unwrap();

        let report = reclaim_in(dir.path(), fake_liveness, probe_listener);

        assert_eq!(
            report,
            ReclaimReport {
                removed: 1,
                kept_alive: 1,
                kept_unknown: 1,
                failed: 0
            }
        );
        assert!(!dir.path().join_local(name(DEAD)).exists());
        for kept in [
            name(UNKNOWN),
            name(std::process::id()),
            format!("other-{DEAD}-1a2b-0{SOCKET_SUFFIX}"),
            plain,
        ] {
            assert!(
                dir.path().join_local(&kept).exists(),
                "{kept}는 남아야 한다"
            );
        }
    }

    #[test]
    fn a_listening_socket_survives_even_when_its_owner_pid_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        // 다른 PID 네임스페이스의 Tasty: 이름의 pid는 여기서 보이지 않지만 듣는 쪽이 있다.
        let live = UnixListener::bind(dir.path().join_local(name(DEAD))).unwrap();
        let orphan = format!("{SOCKET_PREFIX}{DEAD}-1a2b-9{SOCKET_SUFFIX}");
        leave_socket_file(&dir.path().join_local(&orphan));

        let report = reclaim_in(dir.path(), fake_liveness, probe_listener);

        assert!(
            dir.path().join_local(name(DEAD)).exists(),
            "듣는 쪽이 있으면 남아야 한다: {report:?}, {}",
            socket_states(dir.path())
        );
        assert!(
            !dir.path().join_local(&orphan).exists(),
            "듣는 쪽이 없으면 지워야 한다: {report:?}, {}",
            socket_states(dir.path())
        );
        assert_eq!(
            report,
            ReclaimReport {
                removed: 1,
                kept_alive: 1,
                kept_unknown: 0,
                failed: 0
            }
        );
        // 탐침은 아무것도 쓰지 않고 닫는다: 받은 연결을 읽으면 바로 끝난다.
        live.set_nonblocking(true).unwrap();
        let (mut probe, _) = live.accept().expect("탐침 연결 하나가 와 있어야 한다");
        // 탐침이 fd를 닫지 않는 회귀에서 시험이 멎지 않고 실패하게 논블로킹으로 읽고 기한을 둔다. 읽기 제한은
        // 쓰지 않는다. 상대가 이미 끊은 소켓에 소켓 옵션을 걸면 거절하는 OS가 있다.
        probe.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut buf = [0u8; 1];
        let read = loop {
            match std::io::Read::read(&mut probe, &mut buf) {
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    tasty_utils::time::sleep(std::time::Duration::from_millis(10));
                }
                other => break other,
            }
        };
        assert_eq!(read.unwrap(), 0);
        // 탐침은 소켓마다 한 번이다.
        assert_eq!(
            live.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn a_socket_whose_listener_another_process_inherited_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local(name(DEAD));
        let listener = UnixListener::bind(&path).unwrap();
        // 주인은 끝났지만 그 리스너를 물려받은 프로세스가 남은 경우: 자식의 표준 입력으로 넘기고 이쪽은 닫는다.
        let inherited = std::os::fd::OwnedFd::from(listener.try_clone().unwrap());
        let mut holder = std::process::Command::new("sleep")
            .arg("30")
            .stdin(inherited)
            .spawn()
            .unwrap();
        drop(listener);

        let report = reclaim_in(dir.path(), fake_liveness, probe_listener);
        let kept = path.exists();
        let states = socket_states(dir.path());
        holder.kill().unwrap();
        holder.wait().unwrap();

        assert!(
            kept,
            "물려받은 쪽이 듣고 있으면 남아야 한다: {report:?}, {states}"
        );
        assert_eq!(
            report,
            ReclaimReport {
                removed: 0,
                kept_alive: 1,
                kept_unknown: 0,
                failed: 0
            },
            "{states}"
        );
    }

    #[test]
    fn only_a_refused_probe_removes_a_socket_whose_owner_pid_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let seq_name = |seq: u32| format!("{SOCKET_PREFIX}{DEAD}-1a2b-{seq}{SOCKET_SUFFIX}");
        // 탐침 결과는 주입한다. 파일은 모두 듣는 쪽이 없는 소켓이라 실제 탐침이면 전부 지워진다.
        let cases = [
            (Probe::Refused, false),
            (Probe::Listening, true),
            (Probe::Gone, true),
            (Probe::Unknown, true),
        ];
        for (seq, _) in (0u32..).zip(cases) {
            leave_socket_file(&dir.path().join_local(seq_name(seq)));
        }
        let probed = RefCell::new(Vec::new());

        let report = reclaim_in(dir.path(), fake_liveness, |path| {
            let file = path.file_name().unwrap().to_str().unwrap().to_owned();
            let seq = (0u32..).zip(cases).find(|(seq, _)| seq_name(*seq) == file);
            probed.borrow_mut().push(file);
            seq.expect("회수 대상이 아닌 파일에 탐침이 갔다").1.0
        });

        assert_eq!(
            report,
            ReclaimReport {
                removed: 1,
                kept_alive: 1,
                kept_unknown: 1,
                failed: 0
            }
        );
        for (seq, (probe, kept)) in (0u32..).zip(cases) {
            assert_eq!(
                dir.path().join_local(seq_name(seq)).exists(),
                kept,
                "{probe:?}"
            );
        }
        let mut probed = probed.into_inner();
        probed.sort();
        assert_eq!(
            probed,
            [0, 1, 2, 3].map(seq_name),
            "소켓마다 탐침 한 번이다"
        );
    }

    #[test]
    fn sockets_judged_alive_unknown_or_own_are_never_probed() {
        let dir = tempfile::tempdir().unwrap();
        const ALIVE: u32 = 4_000_003;
        let kept = [name(ALIVE), name(UNKNOWN), name(std::process::id())];
        // 듣는 쪽이 없는 소켓이라 탐침이 갔다면 거절로 판정돼 지워졌을 것이다.
        for file in &kept {
            leave_socket_file(&dir.path().join_local(file));
        }
        let probes = RefCell::new(0usize);

        let report = reclaim_in(dir.path(), fake_liveness, |path| {
            *probes.borrow_mut() += 1;
            probe_listener(path)
        });

        assert_eq!(probes.into_inner(), 0);
        assert_eq!(
            report,
            ReclaimReport {
                removed: 0,
                kept_alive: 2,
                kept_unknown: 1,
                failed: 0
            }
        );
        for file in &kept {
            assert!(dir.path().join_local(file).exists(), "{file}는 남아야 한다");
        }
    }

    #[test]
    fn a_refused_probe_that_cannot_remove_the_file_counts_as_failed_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join_local(name(DEAD));
        let folder = dir.path().join_local("folder");
        std::fs::create_dir(&folder).unwrap();
        let mut report = ReclaimReport::default();

        // 탐침과 지우기 사이에 없어진 파일은 세지 않고, 지우지 못한 것은 failed로 센다.
        reclaim_unowned(&gone, |_| Probe::Refused, &mut report);
        assert_eq!(report, ReclaimReport::default());
        reclaim_unowned(&folder, |_| Probe::Refused, &mut report);
        assert_eq!(
            report,
            ReclaimReport {
                failed: 1,
                ..ReclaimReport::default()
            }
        );
    }

    #[test]
    fn probe_listener_reads_the_listener_state_from_connect() {
        let dir = tempfile::tempdir().unwrap();
        let listening = dir.path().join_local("listening.sock");
        let _listener = UnixListener::bind(&listening).unwrap();
        let closed = dir.path().join_local("closed.sock");
        leave_socket_file(&closed);

        assert_eq!(probe_listener(&listening), Probe::Listening);
        assert_eq!(probe_listener(&closed), Probe::Refused);
        assert_eq!(
            probe_listener(&dir.path().join_local("missing.sock")),
            Probe::Gone
        );
        // sun_path에 들어가지 않는 경로는 연결을 시도하지 않는다.
        let long = dir.path().join_local("x".repeat(200));
        assert_eq!(probe_listener(&long), Probe::Unknown);
    }

    #[test]
    fn only_econnrefused_is_read_as_no_listener() {
        assert_eq!(
            classify_connect_error(Some(libc::ECONNREFUSED)),
            Probe::Refused
        );
        assert_eq!(classify_connect_error(Some(libc::EAGAIN)), Probe::Listening);
        assert_eq!(
            classify_connect_error(Some(libc::EWOULDBLOCK)),
            Probe::Listening
        );
        assert_eq!(classify_connect_error(Some(libc::ENOENT)), Probe::Gone);
        for unknown in [
            Some(libc::EACCES),
            Some(libc::EPERM),
            Some(libc::EINPROGRESS),
            Some(libc::ETIMEDOUT),
            Some(libc::EINTR),
            Some(libc::ENOTSOCK),
            None,
        ] {
            assert_eq!(
                classify_connect_error(unknown),
                Probe::Unknown,
                "{unknown:?}"
            );
        }
    }

    #[test]
    fn the_probe_socket_is_nonblocking_and_close_on_exec() {
        let fd = probe_socket().unwrap();
        // SAFETY: fd는 열려 있고 F_GETFD는 플래그를 읽기만 한다.
        let fd_flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
        // SAFETY: fd는 열려 있고 F_GETFL은 플래그를 읽기만 한다.
        let status = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
        assert_ne!(fd_flags & libc::FD_CLOEXEC, 0);
        assert_ne!(status & libc::O_NONBLOCK, 0);
    }

    #[test]
    fn the_socket_address_holds_the_path_and_its_terminator() {
        let (addr, len) = socket_address(Path::new("/tmp/a.sock")).unwrap();
        let base = std::mem::offset_of!(libc::sockaddr_un, sun_path);
        assert_eq!(len as usize, base + "/tmp/a.sock".len() + 1);
        assert_eq!(addr.sun_family, libc::AF_UNIX as libc::sa_family_t);
        let stored: Vec<u8> = addr.sun_path[.."/tmp/a.sock".len() + 1]
            .iter()
            .map(|c| c.to_ne_bytes()[0])
            .collect();
        assert_eq!(stored, b"/tmp/a.sock\0");
        let capacity = addr.sun_path.len();
        // 끝 NUL까지 꼭 맞는 길이는 되고 한 바이트 더 길면 안 된다.
        assert!(socket_address(Path::new(&"x".repeat(capacity - 1))).is_some());
        assert!(socket_address(Path::new(&"x".repeat(capacity))).is_none());
        assert!(socket_address(Path::new("")).is_none());
    }

    #[test]
    fn owner_pid_reads_only_the_bind_name_shape() {
        assert_eq!(owner_pid("tasty-handle-123-ab12-7.sock"), Some(123));
        for bad in [
            "tasty-handle-123-ab12.sock",
            "tasty-handle-123-ab12-7-8.sock",
            "tasty-handle-x-ab12-7.sock",
            "tasty-handle-123-zz-7.sock",
            "tasty-handle-123-ab12-7.sock.tmp",
            "tasty-handle--ab12-7.sock",
        ] {
            assert_eq!(owner_pid(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_reaped_child_is_exited_and_this_process_is_alive() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // 회수한 pid가 곧바로 재사용되면 살아 있다고 나올 수 있으나, 그때도 끝났다고 잘못 판정하지는 않는다.
        assert_ne!(process_liveness(pid), Liveness::Unknown);
        assert_eq!(process_liveness(std::process::id()), Liveness::Alive);
        assert_eq!(process_liveness(0), Liveness::Unknown);
    }

    #[test]
    fn a_bound_socket_is_removed_when_its_owner_drops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local(name(std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let owner = BoundSocket::new(path.clone());
        // bind 뒤 단계가 실패해 HandleListener를 만들기 전에 반환하는 경우와 같다.
        drop(owner);
        drop(listener);
        assert!(!path.exists());
    }
}

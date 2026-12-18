//! Ask polkit about this process. No elevated command is launched.
use super::AuthResult;
use std::process::{Command, Stdio};
#[cfg(test)]
use tasty_utils::local_path::LocalPathExt as _;

fn start_ticks(stat: &str) -> Option<u64> {
    // Field 2 (comm) may contain spaces and right parentheses. Field 22 is starttime.
    stat.rsplit_once(')')?
        .1
        .split_ascii_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

fn subject() -> Option<String> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // SAFETY: getuid reads the real UID of this process without pointers or preconditions.
    let uid = unsafe { libc::getuid() };
    Some(format!(
        "{},{},{}",
        std::process::id(),
        start_ticks(&stat)?,
        uid
    ))
}

fn outcome(code: Option<i32>) -> AuthResult {
    match code {
        Some(0) => AuthResult::Approved,
        Some(2) => AuthResult::Unavailable("polkit authentication agent unavailable".into()),
        Some(3) => AuthResult::Cancelled,
        Some(code) => AuthResult::Failed(format!("pkcheck exited with {code}")),
        None => AuthResult::Failed("pkcheck terminated".into()),
    }
}

fn reported_outcome(code: Option<i32>, stderr: &[u8]) -> AuthResult {
    // This pkcheck also uses 126 when it cannot obtain a system bus authority.
    // Keep unrelated invocation errors distinct and never expose raw diagnostics.
    if matches!(code, Some(126 | 127)) && stderr.starts_with(b"Error getting authority:") {
        return AuthResult::Unavailable("polkit service unavailable".into());
    }
    outcome(code)
}

pub(super) fn authorize() -> AuthResult {
    let Some(process) = subject() else {
        return AuthResult::Unavailable("cannot identify the process for polkit".into());
    };
    let mut command = Command::new("/usr/bin/pkcheck");
    command
        .args([
            "--action-id",
            "org.freedesktop.policykit.exec",
            "--process",
            &process,
            "--allow-user-interaction",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .env("LC_ALL", "C")
        .stderr(Stdio::piped());
    // Do not leave a pending authentication request behind if the host exits.
    let result =
        tasty_reaper::spawn_bound_to_host(command).and_then(std::process::Child::wait_with_output);
    match result {
        Ok(output) => reported_outcome(output.status.code(), &output.stderr),
        Err(error) => AuthResult::Unavailable(format!("pkcheck: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_pkcheck_disconnects_when_the_host_is_killed() {
        use std::io::Read;
        use std::os::unix::net::UnixListener;
        use std::time::{Duration, Instant};

        // Only the helper gets the private socket address. No request reaches system polkit.
        const CHILD: &str = "TASTY_TEST_PKCHECK_SOCKET";
        if let Some(socket) = std::env::var_os(CHILD) {
            assert_eq!(std::env::var_os("DBUS_SYSTEM_BUS_ADDRESS"), Some(socket));
            assert!(!matches!(authorize(), AuthResult::Approved));
            return;
        }
        if !std::path::Path::new("/usr/bin/pkcheck").exists() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join_local("bus");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = format!("unix:path={}", path.display());
        let mut host = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::pending_pkcheck_disconnects_when_the_host_is_killed"
                )
                .split_once("::")
                .unwrap()
                .1,
            ])
            .env(CHILD, &address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
            .spawn()
            .unwrap();
        let timeout = Duration::from_secs(5);
        let mut connection = None;
        tasty_utils::test_wait::holds_by(Instant::now() + timeout, || {
            connection = listener.accept().ok();
            connection.is_some() || host.try_wait().unwrap().is_some()
        });
        // The socket stays open until the actual pkcheck process exits.
        let mut handshake = [0; 256];
        let read = connection.as_mut().map(|(stream, _)| {
            stream.set_read_timeout(Some(timeout))?;
            stream.read(&mut handshake)
        });
        host.kill().unwrap();
        host.wait().unwrap();
        assert!(
            matches!(read, Some(Ok(n)) if n > 0),
            "missing D-Bus handshake: {read:?}"
        );
        let (mut stream, _) = connection.unwrap();
        let mut rest = Vec::new();
        stream
            .read_to_end(&mut rest)
            .expect("pkcheck must close the socket after host death");
    }

    #[test]
    fn uses_real_process_identity_even_with_punctuation_in_the_command_name() {
        let fields = (4..=23)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            start_ticks(&format!("123 (odd ) name) S {fields}")),
            Some(22)
        );
        assert_eq!(start_ticks("123 (bad) S 1 2"), None);
        let process = subject().unwrap();
        assert!(process.starts_with(&format!("{},", std::process::id())));
        assert_eq!(process.split(',').count(), 3);
    }
    #[test]
    fn polkit_distinguishes_denial_unavailability_and_dismissal() {
        assert!(matches!(
            reported_outcome(Some(126), b"Error getting authority: missing bus"),
            AuthResult::Unavailable(_)
        ));
        assert!(matches!(
            reported_outcome(Some(126), b"unknown flag"),
            AuthResult::Failed(_)
        ));
        assert_eq!(outcome(Some(0)), AuthResult::Approved);
        assert!(matches!(outcome(Some(2)), AuthResult::Unavailable(_)));
        assert_eq!(outcome(Some(3)), AuthResult::Cancelled);
        for code in [Some(1), Some(126), Some(127), None] {
            assert!(matches!(outcome(code), AuthResult::Failed(_)));
        }
    }
}

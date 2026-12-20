//! Write the request's anchors as root through polkit. `pkexec` runs the system shell with a
//! fixed script; no Tasty code is elevated.
use super::AuthResult;
use crate::install_approval::anchor::{Change, unix};
use std::path::Path;
use std::process::{Command, Stdio};

fn outcome(code: Option<i32>, stderr: &[u8]) -> AuthResult {
    let said = |text: &[u8]| stderr.windows(text.len()).any(|part| part == text);
    match code {
        Some(0) => AuthResult::Approved,
        // pkexec reports a dismissed dialog with 126 and every other refusal with 127.
        Some(126) => AuthResult::Cancelled,
        Some(127) if said(b"No authentication agent") => {
            AuthResult::Unavailable("polkit authentication agent unavailable".into())
        }
        Some(127) if said(b"Error getting authority") => {
            AuthResult::Unavailable("polkit service unavailable".into())
        }
        Some(127) => AuthResult::Failed("polkit did not authorize the approval".into()),
        // Never expose raw diagnostics of the privileged shell.
        Some(code) => AuthResult::Failed(format!("approval write exited with {code}")),
        None => AuthResult::Failed("approval write terminated".into()),
    }
}

pub(super) fn authorize(changes: &[Change]) -> AuthResult {
    let mut command = Command::new("/usr/bin/pkexec");
    command
        // Without this pkexec falls back to a password prompt on the terminal that
        // started Tasty, where nobody is looking.
        .arg("--disable-internal-agent")
        .arg("/bin/sh")
        .args(unix::arguments(Path::new(unix::BASE), changes))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .env("LC_ALL", "C")
        .stderr(Stdio::piped());
    match command.output() {
        Ok(output) => outcome(output.status.code(), &output.stderr),
        Err(error) => AuthResult::Unavailable(format!("pkexec: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkexec_distinguishes_dismissal_refusal_unavailability_and_a_failed_write() {
        assert_eq!(outcome(Some(0), b""), AuthResult::Approved);
        assert_eq!(
            outcome(
                Some(126),
                b"Error executing command as another user: Request dismissed"
            ),
            AuthResult::Cancelled
        );
        assert!(matches!(
            outcome(
                Some(127),
                b"Error executing command as another user: Not authorized"
            ),
            AuthResult::Failed(_)
        ));
        assert!(matches!(
            outcome(Some(127), b"Error: No authentication agent found."),
            AuthResult::Unavailable(_)
        ));
        assert!(matches!(
            outcome(Some(127), b"Error getting authority: bus"),
            AuthResult::Unavailable(_)
        ));
        let failed = outcome(Some(1), b"/bin/mkdir: secret path");
        assert_eq!(
            failed,
            AuthResult::Failed("approval write exited with 1".into())
        );
        assert!(matches!(outcome(None, b""), AuthResult::Failed(_)));
    }
}

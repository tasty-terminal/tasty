//! Write the request's anchors as root through the system's administrator prompt.
//! `osascript` runs the system shell with a fixed script; no Tasty code is elevated.
use super::{AuthResult, Request};
use crate::install_approval::anchor::{Change, unix};
use std::path::Path;
use std::process::{Command, Stdio};

/// Quote one argument for the shell that `do shell script` starts.
fn quoted(text: &str) -> Option<String> {
    (!text.contains('\'')).then(|| format!("'{text}'"))
}

/// The command line handed to `do shell script`.
fn shell_line(base: &Path, changes: &[Change]) -> Option<String> {
    let mut line = String::from("/bin/sh");
    for argument in unix::arguments(base, changes) {
        line.push(' ');
        line.push_str(&quoted(argument.to_str()?)?);
    }
    Some(line)
}

fn outcome(code: Option<i32>, stderr: &[u8]) -> AuthResult {
    let said = |text: &[u8]| stderr.windows(text.len()).any(|part| part == text);
    match code {
        Some(0) => AuthResult::Approved,
        // AppleScript reports a dismissed dialog as error -128.
        Some(_) if said(b"(-128)") => AuthResult::Cancelled,
        Some(_) if said(b"(-60007)") => {
            AuthResult::Unavailable("the administrator prompt cannot interact with the user".into())
        }
        // Never expose raw diagnostics of the privileged shell.
        Some(code) => AuthResult::Failed(format!("approval write exited with {code}")),
        None => AuthResult::Failed("approval write terminated".into()),
    }
}

pub(super) fn authorize(request: &Request, changes: &[Change]) -> AuthResult {
    let Some(line) = shell_line(Path::new(unix::BASE), changes) else {
        return AuthResult::Failed("approval arguments cannot be quoted".into());
    };
    let prompt = format!("Tasty {:?} — {}", request.operation(), request.summary(512));
    // The script reads its two texts from argv, so neither is parsed as AppleScript.
    let output = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "do shell script (item 1 of argv) with prompt (item 2 of argv) \
             with administrator privileges",
            "-e",
            "end run",
        ])
        .arg(line)
        .arg(prompt)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    match output {
        Ok(output) => outcome(output.status.code(), &output.stderr),
        Err(error) => AuthResult::Unavailable(format!("osascript: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_line_keeps_every_argument_whole() {
        let change = Change::set("a".repeat(64), "b".repeat(64));
        let line = shell_line(Path::new(unix::BASE), &[change]).unwrap();
        assert!(line.starts_with("/bin/sh '-c' '"));
        assert!(line.contains(&format!("'{}'", unix::BASE)));
        assert!(line.ends_with(&format!("'{}' '{}'", "a".repeat(64), "b".repeat(64))));
        assert!(quoted("it's").is_none());
    }

    #[test]
    fn dismissal_and_a_failed_write_are_told_apart() {
        assert_eq!(outcome(Some(0), b""), AuthResult::Approved);
        assert_eq!(
            outcome(Some(1), b"execution error: User canceled. (-128)"),
            AuthResult::Cancelled
        );
        assert!(matches!(
            outcome(Some(1), b"execution error: (-60007)"),
            AuthResult::Unavailable(_)
        ));
        assert_eq!(
            outcome(Some(1), b"mkdir: secret"),
            AuthResult::Failed("approval write exited with 1".into())
        );
    }
}

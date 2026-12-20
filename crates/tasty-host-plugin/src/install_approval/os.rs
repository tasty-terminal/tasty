//! Synchronous OS prompts. The caller presents the review and runs this off the UI thread.
//! No password, reusable token, or authorization handle leaves this module.
//!
//! Each prompt is the privileged write of the request's anchors. Success means the
//! administrator-owned store now holds them; nothing else is remembered.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
use super::{ApprovalReply, AuthResult, Request, anchor::Change};

pub fn authorize(request: Request) -> ApprovalReply {
    let result = match request.anchors() {
        _ if request.packages().is_empty() => {
            AuthResult::Failed("empty plugin approval request".into())
        }
        None | Some([]) => AuthResult::Failed("plugin approval request has no target".into()),
        Some(changes) => platform(&request, changes),
    };
    request.finish(result)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn platform(request: &Request, changes: &[Change]) -> AuthResult {
    if request.origin() == super::Origin::CliTerminal {
        return terminal(changes);
    }
    #[cfg(target_os = "linux")]
    return linux::authorize(changes);
    #[cfg(target_os = "macos")]
    return macos::authorize(request, changes);
}

#[cfg(windows)]
fn platform(_: &Request, changes: &[Change]) -> AuthResult {
    windows::authorize(changes)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn platform(_: &Request, _: &[Change]) -> AuthResult {
    AuthResult::Unavailable("no plugin authorization provider for this platform".into())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn terminal(changes: &[Change]) -> AuthResult {
    use super::anchor::unix;
    use std::io::IsTerminal;
    use std::os::unix::process::ExitStatusExt;
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return AuthResult::Unavailable("plugin approval needs an interactive terminal".into());
    }
    // With a command, -k ignores the existing timestamp without updating it.
    match std::process::Command::new("/usr/bin/sudo")
        .args(["-k", "--", "/bin/sh"])
        .args(unix::arguments(std::path::Path::new(unix::BASE), changes))
        .status()
    {
        Ok(status) if status.success() => AuthResult::Approved,
        Ok(status) if status.signal() == Some(libc::SIGINT) => AuthResult::Cancelled,
        Ok(status) => AuthResult::Failed(format!("sudo: {status}")),
        Err(error) => AuthResult::Unavailable(format!("sudo: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_empty_or_unbound_batch_never_launches_an_os_prompt() {
        use crate::install_approval::{Operation, Origin};
        let empty = Request::new(Operation::Install, Origin::Host, Default::default());
        let unbound = Request::new(
            Operation::Install,
            Origin::Host,
            [("a".into(), "1".into())].into(),
        );
        for request in [empty, unbound] {
            assert!(matches!(
                request.accept(authorize(request.clone())),
                Some(AuthResult::Failed(_))
            ));
        }
    }
}

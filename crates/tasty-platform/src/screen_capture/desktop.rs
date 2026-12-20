//! Sample the desktop before the selection stage exists. Nothing is copied to the clipboard.
use super::CaptureError;
use std::process::Command;

pub fn desktop_png() -> Result<Vec<u8>, CaptureError> {
    if !crate::macos_permissions::screen_recording_authorized() {
        return Err(CaptureError::PermissionDenied);
    }
    sample().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            CaptureError::Unavailable(error.to_string())
        } else {
            CaptureError::Tool(error.into())
        }
    })
}

fn output(cmd: &mut Command) -> std::io::Result<Vec<u8>> {
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!(
            "desktop capture {}: {}",
            out.status,
            super::stderr_tail(&out.stderr)
        )));
    }
    Ok(out.stdout)
}

#[cfg(target_os = "macos")]
fn sample() -> std::io::Result<Vec<u8>> {
    use tasty_utils::local_path::LocalPathExt as _;
    let private = tempfile::tempdir()?;
    let path = private.path().join_local("desktop.png");
    output(
        Command::new("screencapture")
            .args(["-m", "-x", "-t", "png"])
            .arg(&path),
    )?;
    std::fs::read(path)
}

#[cfg(windows)]
fn sample() -> std::io::Result<Vec<u8>> {
    let mut command = Command::new("powershell");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-STA",
        "-Command",
        include_str!("desktop.ps1"),
    ]);
    tasty_utils::process::hide_console(&mut command);
    output(&mut command)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn sample() -> std::io::Result<Vec<u8>> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return output(Command::new("grim").arg("-"));
    }
    match output(Command::new("scrot").arg("-")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            output(Command::new("import").args(["-window", "root", "png:-"]))
        }
        result => result,
    }
}

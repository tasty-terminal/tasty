//! 사용자가 지정한 프로그램으로 링크를 연다.
//! 외부 프로그램을 띄우고 기다리므로 `OsOpens`의 worker에서만 부른다.

pub(crate) fn launch(path: &str, uri: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    tasty_utils::loop_thread::assert_may_wait("link program");
    // Never interpret terminal text as a command line or an option.
    let scheme = uri.split_once(':').map_or("", |(scheme, _)| scheme);
    if !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"+.-".contains(&c))
        || uri.chars().any(char::is_control)
        || !std::path::Path::new(path).is_absolute()
    {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    #[cfg(windows)]
    if !path.to_ascii_lowercase().ends_with(".exe") {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    #[cfg(target_os = "macos")]
    if path.ends_with(".app") {
        return if Command::new("/usr/bin/open")
            .args(["-a", path, uri])
            .status()?
            .success()
        {
            Ok(())
        } else {
            Err(std::io::Error::other("open failed"))
        };
    }
    let mut child = Command::new(path)
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // The browser can stay open for the rest of the session.
    std::thread::Builder::new()
        .name("link-program".into())
        .spawn(move || {
            if let Err(error) = child.wait() {
                tracing::warn!("Could not reap link program: {error}");
            }
        })?;
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn link_action_passes_one_literal_argument_to_an_executable_with_spaces() {
    use std::{fs, os::unix::fs::PermissionsExt, time::Duration};
    use tasty_utils::local_path::LocalPathExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("test browser");
    let result = dir.path().join_local("args");
    fs::write(
        &path,
        r#"#!/bin/sh
printf '%s\n' "$#" "$1" > "$0.args"
mv "$0.args" "${0%/*}/args"
"#,
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let path = path.to_str().unwrap();
    let uri = "https://example.org/a(b)?x=1&y=$HOME";
    assert!(launch(path, "--version").is_err());
    launch(path, uri).unwrap();
    for _ in 0..200 {
        if result.exists() {
            break;
        }
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read_to_string(result).unwrap(), format!("1\n{uri}\n"));
}

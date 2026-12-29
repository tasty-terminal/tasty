//! 터미널 링크 열기. 검출은 tasty-terminal-link에서 수행하며
//! OS 브라우저 의존이 필요한 열기 동작은 gui 기능 뒤에 둔다.

pub use tasty_terminal_link::*;

use crate::app::files::os_open::{OpenTarget, PrivateUri};

/// 대상을 기본 브라우저/연결 프로그램으로 연다. 크로스 플랫폼.
/// 성공하면 true, 실패하면 `tracing::warn!`을 남기고 false.
/// 외부 프로그램을 시간 제한 없이 기다릴 수 있어 `OsOpens`의 worker만 부른다.
pub(crate) fn open_uri(target: &OpenTarget) -> bool {
    tasty_utils::loop_thread::assert_may_wait("OS open");
    match target {
        OpenTarget::Uri(uri) => open_plain(uri),
        OpenTarget::Program { path, uri } => {
            #[cfg(debug_assertions)]
            if crate::platform::debug_os_open::intercepted("open_program", uri) {
                return true;
            }
            match launch(path, uri) {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!("Could not launch {path}: {error}");
                    false
                }
            }
        }
        OpenTarget::HubSignIn(uri) => {
            #[cfg(debug_assertions)]
            if crate::platform::debug_os_open::intercepted_unnamed("hub_sign_in") {
                return true;
            }
            open_private(target, uri, browse)
        }
    }
}

fn launch(path: &str, uri: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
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

fn browse(uri: &str) -> std::io::Result<()> {
    webbrowser::open(uri)
}

fn open_plain(uri: &str) -> bool {
    #[cfg(debug_assertions)]
    if crate::platform::debug_os_open::intercepted("open_uri", uri) {
        return true;
    }
    match browse(uri) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("failed to open link {:?}: {}", uri, e);
            false
        }
    }
}

/// `browser`가 도는 동안 이 스레드의 로그를 끈다. `webbrowser`는 주소가 든 명령줄을 debug 로그에 적는다. 오류의 문구도
/// 그 크레이트가 만든 것이라 종류만 남긴다.
fn open_private(
    target: &OpenTarget,
    uri: &PrivateUri,
    browser: impl FnOnce(&str) -> std::io::Result<()>,
) -> bool {
    let silent = tracing::Dispatch::none();
    let opened = tracing::dispatcher::with_default(&silent, || browser(uri.expose()));
    if let Err(error) = &opened {
        tracing::warn!("failed to open {target}: {}", error.kind());
    }
    opened.is_ok()
}

/// 사용자 조작으로 시작한 OS 열기의 실패 안내 문구. 열기를 요청할 때 만들고 실패했을 때만 띄운다.
/// `key`는 `{}` 하나를 가진 번역 키이고, 대상은 상한에 맞게 가운데를 줄여 넣는다.
pub(crate) fn open_failure_message(key: &str, target: &str) -> String {
    crate::i18n::t_fmt_fit(key, target)
}

#[cfg(test)]
mod private_open_tests {
    use super::*;
    use crate::app::settings::settings_change::test_support::capture_logs;

    /// 브라우저를 여는 크레이트의 로그와 오류에 주소가 있어도 남지 않는다.
    #[test]
    fn a_private_address_stays_out_of_the_log_when_it_does_not_open() {
        let uri = PrivateUri::new("https://hub.example.test/authorize?state=SECRET-93");
        let target = OpenTarget::HubSignIn(uri.clone());
        let mut opened = true;
        let log = capture_logs(|| {
            opened = open_private(&target, &uri, |uri| {
                tracing::debug!("background spawn: browser {uri}");
                Err(std::io::Error::other(format!("could not run {uri}")))
            });
        });
        assert!(!opened);
        assert!(log.contains("failed to open the Tasty Hub sign-in address"));
        assert!(!log.contains("SECRET") && !log.contains("example"), "{log}");
        assert!(!format!("{target:?} {uri:?}").contains("SECRET"));
        assert!(open_private(&target, &uri, |uri| {
            assert!(uri.ends_with("SECRET-93"));
            Ok(())
        }));
    }

    /// debug 기록은 로그인이 열린 것만 적는다. 기록 경로가 비었거나 쓸 수 없어도 주소를 로그에 남기지 않는다.
    #[cfg(debug_assertions)]
    #[test]
    fn a_suppressed_private_open_records_only_its_kind() {
        use crate::test_support::{EnvVarGuard, rerun_alone};
        use tasty_utils::local_path::LocalPathExt as _;

        let name = "a_suppressed_private_open_records_only_its_kind";
        if rerun_alone(module_path!(), name) {
            return;
        }
        let dir = tempfile::tempdir().expect("a folder");
        let written = dir.path().join_local("opens.log");
        let unwritable = dir.path().join_local("missing").join_local("opens.log");
        let secret = "https://hub.example.test/authorize?state=SECRET-93";
        let target = OpenTarget::HubSignIn(PrivateUri::new(secret));
        for (path, warned) in [
            (written.as_os_str(), false),
            (std::ffi::OsStr::new(""), true),
            (unwritable.as_os_str(), true),
        ] {
            let _log = EnvVarGuard::set("TASTY_DEBUG_OS_OPEN_LOG", path);
            let log = capture_logs(|| assert!(open_uri(&target)));
            assert_eq!(log.contains("hub_sign_in"), warned, "{log}");
            assert!(!log.contains("SECRET") && !log.contains("example"), "{log}");
        }
        let record = std::fs::read_to_string(&written).expect("the record");
        assert_eq!(record, "hub_sign_in\n");
    }
}

#[cfg(test)]
mod open_failure_tests {
    use super::open_failure_message;

    #[test]
    fn the_failure_message_names_the_target() {
        let message = open_failure_message("toast.open_link_failed", "https://example.com");
        assert!(message.contains("https://example.com"), "{message}");
        assert_ne!(message, "toast.open_link_failed", "번역 키가 그대로 나왔다");
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn link_action_passes_one_literal_argument_to_an_executable_with_spaces() {
    use std::{fs, os::unix::fs::PermissionsExt, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test browser");
    let result = dir.path().join("args");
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
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read_to_string(result).unwrap(), format!("1\n{uri}\n"));
}

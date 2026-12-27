//! macOS bash 탭에 로그인 셸의 PATH 항목을 더하는 조각을 실제 bash로 실행해 확인한다.
use super::*;
use std::process::Command;

const HELPER: &str = "/usr/libexec/path_helper";

/// 가짜 helper를 bash 안에서 만들고 조각을 실행한다. 시험 프로세스가 실행 파일을 직접 쓰면
/// 다른 시험의 fork가 쓰기 fd를 물려받아 실행이 ETXTBSY로 실패할 수 있다.
/// helper 경로는 스크립트 본문에 넣지 않고 `$1`로 넘긴다. 임시 폴더 경로에 공백이 있어도 된다.
fn run_with_fake_helper(path: &str, helper_path: Option<&str>) -> String {
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join_local("path_helper");
    let fragment = BUILTIN_BASHRC_MACOS_PATH.replace(HELPER, "\"$1\"");
    assert!(!fragment.contains(HELPER));
    let script = format!(
        r#"if [ -n "${{FAKE-}}" ]; then
    printf '#!/bin/sh\nprintf "PATH=\\"%%s\\"; export PATH;" "$FAKE"\n' > "$1"
    /bin/chmod +x "$1"
fi
{fragment}
echo "$PATH|${{__tasty_head-unset}}|${{__tasty_rest-unset}}"
"#
    );
    let out = Command::new("/bin/bash")
        .args(["--norc", "--noprofile", "-c", &script, "bash"])
        .arg(&helper)
        .env_clear()
        .env("PATH", path)
        .envs(helper_path.map(|value| ("FAKE", value)))
        .output()
        .expect("bash");
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

#[test]
fn the_leading_entry_stays_first_and_unique() {
    for head in ["/tasty-self-dir", "/Tasty App", "/tasty*"] {
        for (helper_path, rest) in [
            // helper가 맨 앞 항목을 끝, 가운데, 처음에 둔 경우와 빠뜨린 경우.
            (
                format!("/usr/local/bin:/usr/bin:/bin:{head}"),
                "/usr/local/bin:/usr/bin:/bin",
            ),
            (
                format!("/usr/local/bin:{head}:/tasty-other:/bin"),
                "/usr/local/bin:/tasty-other:/bin",
            ),
            (format!("{head}:/usr/local/bin:/bin"), "/usr/local/bin:/bin"),
            ("/usr/local/bin:/bin".to_string(), "/usr/local/bin:/bin"),
        ] {
            assert_eq!(
                run_with_fake_helper(&format!("{head}:/usr/bin:/bin"), Some(&helper_path)),
                format!("{head}:{rest}|unset|unset"),
                "{helper_path}"
            );
        }
    }
    assert_eq!(
        run_with_fake_helper("/tasty-self-dir", Some("/tasty-self-dir")),
        "/tasty-self-dir|unset|unset"
    );
}

#[test]
fn a_missing_helper_leaves_path_alone() {
    let path = "/tasty-self-dir:/usr/bin:/bin";
    assert_eq!(
        run_with_fake_helper(path, None),
        format!("{path}|unset|unset")
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn only_macos_applies_the_login_path() {
    assert!(!compose_default_mode_bashrc().contains("path_helper"));
}

/// 실제 path_helper와 macOS 기본 bash로 합성 rc 전체를 읽는다.
#[cfg(target_os = "macos")]
#[test]
fn macos_bashrc_adds_login_path_entries_before_the_user_profile() {
    let home = tempfile::tempdir().unwrap();
    let rc = home.path().join_local("bashrc.default");
    std::fs::write(&rc, compose_default_mode_bashrc()).unwrap();
    let base = "/tasty-self-dir:/usr/bin:/bin:/usr/sbin:/sbin";
    let read = || {
        let out = Command::new("/bin/bash")
            .args(["--norc", "--noprofile", "-c"])
            .arg(r#"source "$1"; echo "$PATH|${__SEEN-unset}""#)
            .arg("bash")
            .arg(&rc)
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", base)
            .output()
            .expect("bash");
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
        let (path, seen) = stdout.rsplit_once('|').unwrap();
        (path.to_string(), seen.to_string())
    };

    let (path, _) = read();
    let entries: Vec<&str> = path.split(':').collect();
    assert_eq!(entries[0], "/tasty-self-dir", "{path}");
    assert!(entries.contains(&"/usr/local/bin"), "{path}");
    for entry in base.split(':') {
        assert!(entries.contains(&entry), "{entry} missing: {path}");
    }
    let unique: std::collections::HashSet<_> = entries.iter().collect();
    assert_eq!(unique.len(), entries.len(), "{path}");

    std::fs::write(
        home.path().join_local(".bash_profile"),
        "__SEEN=\"$PATH\"\n",
    )
    .unwrap();
    let (path_with_profile, seen) = read();
    assert_eq!(path_with_profile, path);
    assert_eq!(seen, path);
}
